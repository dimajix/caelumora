//! What lies in a scope goes with what holds it.
//!
//! A holder holds scopes, and what lies in them is deleted, restored and purged with it, such as
//! what lies in a session's scope with the session. Whoever deletes, restores and purges a holder
//! does so through `ScopedEntities`. A dependent part of the holder may lie in its scope too, but
//! is not among it: it is deleted and restored with its own mark (a `DependentPart` of its kind).
//!
//! Each kind that may lie in a scope goes with its holder by its `Lifecycle`, kept by
//! `ScopedEntities` in the order the kinds were registered. What is done with what lies in a scope
//! is the same for every kind and written once (`HeldKind`):
//!
//! - what is deleted and restored is announced as its lifecycle announces it;
//! - the dependents of an entity are purged through the kind's `Lifecycle` once the entity's purge
//!   has begun, before the entity is purged, so that no restoring takes it back meanwhile.
//!
//! Nothing is put into a scope whose holder is gone. The `Lifecycle` of a kind with a scope asks
//! `ScopeHolders` first that the holder is there and not deleted, and asks again once it has
//! written (`Lifecycle::guarded`). A holder is marked deleted before its scope is gone through, so
//! that whoever asks afterwards is refused. What was put there before is deleted with it, and what
//! was put there after the scope was gone through is taken back.
//!
//! Whatever is put into a scope by its name is found there or made (`found_or_made`). It is looked
//! up once more if making it finds the name taken by one made meanwhile.
//!
//! What lies in the scope is listed in the kernel's name, so that all of it is found, whatever the
//! caller may read; nothing of the list reaches the caller. It is deleted and restored in the
//! caller's name: the store asks of each what it asks of anything deleted or restored alone, and
//! marks it with the holder's mark, the one `Removal` of the deletion, by the caller. What lies in
//! a scope need not be its holder's owner's, such as a contributor's agent in a session's. So
//! deleting deletes what the caller may and answers what is left. The holder refuses its deletion
//! if anything is left (`ScopeNotEmpty`): it is kept, and what is left is plain to see until its
//! owners delete it. Restoring restores what the caller may and leaves the rest deleted, for its
//! owners to restore; the holder comes back all the same. Purging, the system's or an
//! administrator's, is done in the kernel's name.

use crate::lifecycle::Lifecycle;
use async_trait::async_trait;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, Scope, Scoped, ScopedField};
use caelumora_domain::store::{
    EntityKind, NoEntity, StoreError, StoreResult, StoreResultExt, Stored,
};
use caelumora_security::SecurityContext;
use caelumora_store::{Deleted, EntityStore};
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use tracing::{info, warn};

/// What is left in the scope of something being deleted, which the caller may not delete.
///
/// What they may delete was deleted, and the holder is kept. `left` says how many of each kind are
/// left, not which, since they need not be the caller's to read. The message is meant for users and
/// answers for itself, alone or in the error of what holds the scope.
#[derive(Debug, thiserror::Error)]
#[
    error(
        "The {} is not deleted: {} of what lies in its scope may not be deleted by you",
        shown_holder(.holder),
        shown_left(.left),
    )
]
pub struct ScopeNotEmpty {
    /// The scope of what was to be deleted, such as a session's.
    pub holder: Scope,
    /// How many of each kind are left.
    pub left: Vec<(EntityKind, usize)>,
}

impl ScopeNotEmpty {
    /// Refuses the deletion of what holds `holder` if anything is `left`.
    pub fn require_empty(holder: &Scope, left: Vec<(EntityKind, usize)>) -> Result<(), Self> {
        if left.is_empty() {
            return Ok(());
        }
        Err(Self { holder: holder.clone(), left })
    }
}

/// What holds the scope `holder`, as an error names it.
fn shown_holder(holder: &Scope) -> String {
    match holder {
        Scope::SessionScope { session_id } => format!("session {session_id}"),
        Scope::ChannelScope { session_id, channel_id } => {
            format!("channel {channel_id} of session {session_id}")
        }
        Scope::ProjectScope { project_id } => format!("project {project_id}"),
        // Nothing else holds a scope that is deleted with it.
        _ => "holder of the scope".to_string(),
    }
}

/// How many of each kind are left, as an error says it: "1 agent, 2 workspace".
fn shown_left(left: &[(EntityKind, usize)]) -> String {
    left.iter().map(|(kind, count)| format!("{count} {kind}")).collect::<Vec<_>>().join(", ")
}

/// A kind whose documents a holder holds in its scopes: its `Lifecycle`, as `ScopedEntities` goes
/// through it, whatever the kind.
///
/// What of the kind lies in a scope is listed in the kernel's name, deleted and restored in the
/// caller's, as far as the caller may, and purged in the kernel's. This is the same for every kind:
/// each is announced as its lifecycle announces it and purged with its dependents.
#[async_trait]
pub trait HeldKind: Send + Sync {
    /// The kind it deletes, restores and purges.
    fn kind(&self) -> EntityKind;

    /// Deletes what of its kind lies in `holder` or within it on behalf of `ctx`, as far as they
    /// may, marked with `removal`, the holder's mark, and announces it.
    ///
    /// Answers how many are left.
    ///
    /// # Errors
    /// Whatever else the store reports; what was deleted before stays deleted.
    async fn delete_lying_in(
        &self,
        ctx: &SecurityContext,
        holder: &Scope,
        removal: &Removal,
    ) -> StoreResult<usize>;

    /// Restores what of its kind lies in `holder` or within it and carries `removal`, the holder's
    /// mark, on behalf of `ctx`, and announces it.
    ///
    /// What carries the mark was deleted with the holder. One whose name was taken meanwhile stays
    /// deleted, as does one `ctx` may not restore.
    ///
    /// # Errors
    /// Whatever else the store reports; what was restored before stays restored.
    async fn restore_lying_in(
        &self,
        ctx: &SecurityContext,
        holder: &Scope,
        removal: &Removal,
    ) -> StoreResult<()>;

    /// Purges what of its kind lies in `holder` or within it and is deleted, each after its
    /// dependents (`Lifecycle::purge`), in the kernel's name.
    ///
    /// # Errors
    /// Whatever a dependent and the store report; what was purged before stays purged.
    async fn purge_lying_in(&self, holder: &Scope) -> StoreResult<()>;
}

#[async_trait]
impl<T> HeldKind for Lifecycle<T>
where
    T: Stored<Parent = NoEntity, Field: ScopedField> + Scoped,
{
    fn kind(&self) -> EntityKind {
        T::KIND
    }

    async fn delete_lying_in(
        &self,
        ctx: &SecurityContext,
        holder: &Scope,
        removal: &Removal,
    ) -> StoreResult<usize> {
        let store = self.store();
        let mut left = 0;
        for entity in store
            .list(&SecurityContext::system(), &Query::filtered(Filter::lying_within(holder)))
            .await?
            .items
        {
            // Announced as it is deleted; left only if it is still there, since one deleted
            // meanwhile by another is gone.
            if !deleted_unless_refused(self.delete(ctx, &entity, removal).await)?
                && store.get(&SecurityContext::system(), entity.id()).await.optional()?.is_some()
            {
                left += 1;
            }
        }
        Ok(left)
    }

    async fn restore_lying_in(
        &self,
        ctx: &SecurityContext,
        holder: &Scope,
        removal: &Removal,
    ) -> StoreResult<()> {
        for entity in self
            .store()
            .list_deleted_with(
                &SecurityContext::system(),
                removal.id,
                &Query::filtered(Filter::lying_within(holder)),
            )
            .await?
            .items
        {
            // Announced as it is restored; one that stays deleted is not.
            restored_unless_refused(self.restore(ctx, entity.id()).await, &entity)?;
        }
        Ok(())
    }

    async fn purge_lying_in(&self, holder: &Scope) -> StoreResult<()> {
        let system = SecurityContext::system();
        for Deleted { entity, .. } in self
            .store()
            .list_deleted(&system, &Query::filtered(Filter::lying_within(holder)))
            .await?
            .items
        {
            self.purge(&system, entity.id()).await?;
        }
        Ok(())
    }
}

/// Deletes, restores and purges what lies in a scope with what holds it, each kind by its
/// `Lifecycle`, in the order they were registered.
pub struct ScopedEntities {
    kinds: Vec<Arc<dyn HeldKind>>,
}

impl fmt::Debug for ScopedEntities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopedEntities").finish_non_exhaustive()
    }
}

impl ScopedEntities {
    /// Goes through the lifecycles of `kinds` in their order.
    pub fn new(kinds: Vec<Arc<dyn HeldKind>>) -> Self {
        Self { kinds }
    }

    /// Deletes what lies in `holders` or within them on behalf of `ctx`, as far as they may, marked
    /// with `removal`, and announces it as its owner announces a deletion.
    ///
    /// `holders` are the scopes of what is deleted, such as a session's and its own project's.
    /// `removal` is the mark of what holds them. Answers what is left, by kind, counted
    /// over all of them, and empty if nothing is; the holder refuses its deletion for it
    /// (`ScopeNotEmpty`).
    ///
    /// It is called once the holder is marked deleted, so that nothing goes unless the holder's
    /// deletion was granted, and nothing reaches the holder while its scope goes. What goes carries
    /// the holder's mark and comes back with it (`restore_lying_in`). If something is left, the
    /// caller takes the mark away again.
    ///
    /// # Errors
    /// Whatever the store reports; what was deleted before stays deleted.
    pub async fn delete_lying_in(
        &self,
        ctx: &SecurityContext,
        holders: &[Scope],
        removal: &Removal,
    ) -> StoreResult<Vec<(EntityKind, usize)>> {
        let mut left = Vec::new();
        for kind in &self.kinds {
            let mut count = 0;
            for holder in holders {
                count += kind.delete_lying_in(ctx, holder, removal).await?;
            }
            if count > 0 {
                left.push((kind.kind(), count));
            }
        }
        Ok(left)
    }

    /// Restores what lies in `holders` or within them and was deleted with them on behalf of `ctx`,
    /// and announces it as its owner announces a restoring.
    ///
    /// What was deleted with them carries `removal`, the mark of what holds them. What was deleted
    /// on its own stays deleted, such as a channel deleted before its session. So does one whose
    /// name was taken meanwhile and one `ctx` may not restore; the others are restored all the
    /// same.
    ///
    /// # Errors
    /// Whatever else the store reports; what was restored before stays restored.
    pub async fn restore_lying_in(
        &self,
        ctx: &SecurityContext,
        holders: &[Scope],
        removal: &Removal,
    ) -> StoreResult<()> {
        for kind in &self.kinds {
            for holder in holders {
                kind.restore_lying_in(ctx, holder, removal).await?;
            }
        }
        Ok(())
    }

    /// Purges what lies in `holders` or within them and is deleted, with its dependents, such as an
    /// agent's states.
    ///
    /// # Errors
    /// Whatever the store reports, and what a dependent fails with (`Dependent`); what was purged
    /// before stays purged.
    pub async fn purge_lying_in(&self, holders: &[Scope]) -> StoreResult<()> {
        for kind in &self.kinds {
            for holder in holders {
                kind.purge_lying_in(holder).await?;
            }
        }
        Ok(())
    }
}

/// A kind that holds scopes: whether its holder of a scope is there for whoever puts something into
/// it.
///
/// It is to the scopes a kind holds what `HeldKind` is to the scopes a kind lies in.
#[async_trait]
pub trait HolderKind: Send + Sync {
    /// Whether `scope` is one a holder of this kind holds.
    fn holds_scope(&self, scope: &Scope) -> bool;

    /// Requires that `ctx` may put something into `scope`, one this kind holds: they read its
    /// holder, it is not deleted, and it holds that very scope.
    ///
    /// # Errors
    /// `StoreError::NotFound` for a holder `ctx` may not read, one that is deleted, or one that
    /// holds another scope than `scope` names, such as a channel of another session;
    /// `StoreError::Backend` for a scope this kind does not hold; whatever else the store reports.
    async fn require(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()>;
}

/// The holders of one kind, as its store keeps them: the one `HolderKind` of every kind that holds
/// scopes.
///
/// It goes by what the domain tells of the kind: which one holds a scope (`Holder::holder_id`) and
/// which scope one holds (`Holder::holds`).
pub struct StoredHolders<H: Holder> {
    store: Arc<dyn EntityStore<H>>,
}

impl<H: Holder> StoredHolders<H> {
    /// The holders kept in `store`.
    pub fn new(store: Arc<dyn EntityStore<H>>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl<H: Holder> HolderKind for StoredHolders<H> {
    fn holds_scope(&self, scope: &Scope) -> bool {
        H::holder_id(scope).is_some()
    }

    async fn require(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        let Some(id) = H::holder_id(scope) else {
            return Err(unlisted(scope));
        };
        if self.store.get(ctx, id.clone()).await?.holds() != *scope {
            return Err(StoreError::NotFound { entity: H::KIND.name(), id: id.to_string() });
        }
        Ok(())
    }
}

/// That no kind listed holds `scope`: a fault of the composition, which lists every kind that
/// holds scopes, not a holder that is missing.
fn unlisted(scope: &Scope) -> StoreError {
    StoreError::Backend(format!("No listed kind holds the scope {scope:?}"))
}

/// The holders of scopes, one kind each: whether one is there for whoever puts something into its
/// scope.
///
/// The `Lifecycle` of a kind with a scope asks it (`Lifecycle::guarded`) before anything is
/// written, where `Lifecycle::require_creatable` is asked (`require`), and once it is written
/// (`still_there`). A holder is marked deleted before its scope is gone
/// through (`ScopedEntities::delete_lying_in`), so that whoever asks afterwards is refused, and
/// what was written meanwhile is taken back.
pub struct ScopeHolders {
    kinds: Vec<Arc<dyn HolderKind>>,
}

impl ScopeHolders {
    /// The kinds `kinds`, each asked for the scopes it holds.
    pub fn new(kinds: Vec<Arc<dyn HolderKind>>) -> Self {
        Self { kinds }
    }

    /// Requires that `ctx` may put something into `scope`: they read its holder, of the kind that
    /// holds it, and it is not deleted.
    ///
    /// The holder of the scope around it, such as a channel's session, is asked after it in the
    /// kernel's name, since a channel is not marked with its session. So whoever reads the channel
    /// puts into its scope what they may, whether they read the session or not. It is asked after
    /// the channel so that whoever may not read the channel learns nothing of the session. A scope
    /// without a holder, such as a user's or the global one, asks nothing. A scope whose kinds are
    /// not listed is refused before any holder is read (`require_listed`). It is asked whatever the
    /// kind, also of a scope the kind cannot lie in, which the store then refuses
    /// (`Stored::validate`).
    ///
    /// # Errors
    /// `StoreError::NotFound` for a holder `ctx` may not read or that is deleted, or a channel of
    /// another session than the scope names; as `require_listed`.
    pub(crate) async fn require(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        self.require_listed(scope)?;
        self.require_there(ctx, scope).await
    }

    /// Requires of the holders of `scope` and of the scope around it that they are there for `ctx`,
    /// as `require` asks it once their kinds are listed.
    async fn require_there(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        self.require_held(ctx, scope).await?;
        if let Some(around) = scope.around() {
            self.require_held(&SecurityContext::system(), &around).await?;
        }
        Ok(())
    }

    /// Requires of the kind that holds `scope` that `ctx` may put something into it, as `require`
    /// asks it of one scope.
    async fn require_held(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        match self.kind_of(scope)? {
            Some(kind) => kind.require(ctx, scope).await,
            None => Ok(()),
        }
    }

    /// Requires that the kind of the holder of `scope`, and the kind of the holder of the scope
    /// around it, are among these.
    ///
    /// Every kind that holds scopes is listed by the composition, so a scope with a holder that no
    /// kind holds is a fault of it, not a holder that is missing. It is refused, so that a kind
    /// left out refuses rather than admits.
    ///
    /// # Errors
    /// `StoreError::Backend` for such a scope (`unlisted`).
    fn require_listed(&self, scope: &Scope) -> StoreResult<()> {
        self.kind_of(scope)?;
        match scope.around() {
            Some(around) => self.kind_of(&around).map(|_| ()),
            None => Ok(()),
        }
    }

    /// The kind that holds `scope`; `None` for a scope without a holder, such as a user's.
    ///
    /// # Errors
    /// `StoreError::Backend` for a scope with a holder that no kind holds (`unlisted`).
    fn kind_of(&self, scope: &Scope) -> StoreResult<Option<&dyn HolderKind>> {
        match scope {
            Scope::SessionScope { .. }
            | Scope::ChannelScope { .. }
            | Scope::ProjectScope { .. } => {
                let kind = self.kinds.iter().find(|kind| kind.holds_scope(scope));
                Ok(Some(kind.ok_or_else(|| unlisted(scope))?.as_ref()))
            }
            Scope::UserScope { .. } | Scope::GroupScope { .. } | Scope::GlobalScope => Ok(None),
        }
    }

    /// Whether the holder of `scope` is still there, asked in the kernel's name once something was
    /// put there: `Err(NotFound)` if it went.
    ///
    /// A scope whose kinds are not listed is refused as `require` refuses it (`require_listed`).
    /// Any failure of the store says nothing of the holder: it is logged, and what was put there
    /// is kept.
    pub(crate) async fn still_there(&self, scope: &Scope) -> StoreResult<()> {
        self.require_listed(scope)?;
        match self.require_there(&SecurityContext::system(), scope).await {
            Err(gone @ StoreError::NotFound { .. }) => Err(gone),
            Err(e) => {
                warn!("Whether what holds a scope is still there could not be asked: {e}");
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }
}

/// Whether `deleted` says it was deleted; `false` also if it was not the caller's to delete, which
/// leaves it.
fn deleted_unless_refused(deleted: StoreResult<bool>) -> StoreResult<bool> {
    match deleted {
        Err(StoreError::PermissionDenied(_)) => Ok(false),
        deleted => deleted,
    }
}

/// Nothing if `restored` says `deleted` was restored, or that it stays deleted.
///
/// It stays deleted, logged, where its name was taken meanwhile, it is not the caller's to restore,
/// its purge has begun, or what holds its scope went meanwhile.
///
/// # Errors
/// Whatever else the store reported.
fn restored_unless_refused<D: Stored, T>(restored: StoreResult<T>, deleted: &D) -> StoreResult<()> {
    match restored {
        Ok(_) => Ok(()),
        Err(StoreError::NameTaken { .. }) => {
            warn!(
                kind = %D::KIND,
                id = %deleted.id(),
                "Stays deleted: its name was taken while what holds its scope was deleted"
            );
            Ok(())
        }
        Err(e) if e.is_absent_or_refused() => {
            info!(kind = %D::KIND, id = %deleted.id(), "Stays deleted: it is not the caller's to restore, its purge is begun, or what holds its scope went");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// What `find` finds, or else what `make` makes, with whether it was made.
///
/// If another made one of its name meanwhile, the store refused the second. `taken` says whether
/// `make` failed so, and what `find` finds then is the one. Only "there is none" means "make one":
/// a lookup that failed is an error, not a reason for a second of that name.
///
/// # Errors
/// Whatever `find` reports, and whatever `make` reports. This includes `NameTaken` if `find` finds
/// nothing afterwards: the one of that name lies where the caller may not read it.
pub async fn found_or_made<T, E, Found, Made>(
    find: impl Fn() -> Found,
    make: impl FnOnce() -> Made,
    taken: impl Fn(&E) -> bool,
) -> Result<(T, bool), E>
where
    Found: Future<Output = Result<Option<T>, E>>,
    Made: Future<Output = Result<T, E>>,
{
    if let Some(found) = find().await? {
        return Ok((found, false));
    }
    match make().await {
        Ok(made) => Ok((made, true)),
        Err(refused) if taken(&refused) => match find().await? {
            Some(found) => Ok((found, false)),
            None => Err(refused),
        },
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::{found_or_made, HolderKind, ScopeHolders, StoredHolders};
    use crate::lifecycle::Lifecycle;
    use crate::testing::{changes_of, Announced};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::{Channel, ChannelId};
    use caelumora_domain::component::testing::make_bundle;
    use caelumora_domain::component::ComponentBundle;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::event::EventPublisher;
    use caelumora_domain::project::Project;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_security::{AllowAllPolicy, OwnershipPolicy, Policies, SecurityContext};
    use caelumora_store::{EntityStores, Persistence};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// What `found_or_made` answers when nothing is found at first and making fails with `made`,
    /// while the second lookup finds `then`; and how often it looked.
    async fn found_or_made_with(
        then: Option<&'static str>,
        made: StoreError,
    ) -> (Result<(&'static str, bool), StoreError>, usize) {
        let looked = AtomicUsize::new(0);
        let answer = found_or_made(
            || async {
                let first = looked.fetch_add(1, Ordering::SeqCst) == 0;
                Ok(if first { None } else { then })
            },
            || async { Err(made) },
            |e| matches!(e, StoreError::NameTaken { .. }),
        )
        .await;
        (answer, looked.load(Ordering::SeqCst))
    }

    /// One made by another meanwhile is found by a second look; a name taken that a second look
    /// does not find is the caller's to learn; another failure is no reason to look.
    #[tokio::test]
    async fn found_or_made_looks_again_only_for_a_name_taken_meanwhile() {
        let taken = || StoreError::NameTaken { entity: "project" };
        let (answer, looked) = found_or_made_with(Some("theirs"), taken()).await;
        assert!(matches!(answer, Ok(("theirs", false))), "made meanwhile, not here: {answer:?}");
        assert_eq!(looked, 2);
        let (answer, looked) = found_or_made_with(None, taken()).await;
        assert!(matches!(answer, Err(StoreError::NameTaken { .. })), "{answer:?}");
        assert_eq!(looked, 2, "looked again, found none it may read");
        let (answer, looked) =
            found_or_made_with(Some("theirs"), StoreError::Validation("no".into())).await;
        assert!(matches!(answer, Err(StoreError::Validation(_))), "{answer:?}");
        assert_eq!(looked, 1, "not looked again");
    }

    /// Whether `holders` refuse `scope` for want of its holder.
    async fn refused(holders: &ScopeHolders, scope: &Scope) -> bool {
        let asked = holders.require(&SecurityContext::system(), scope).await;
        matches!(asked, Err(StoreError::NotFound { .. }))
    }

    /// Whether `holders` refuse `scope`, asked by `ctx`, as one whose holder no kind of theirs
    /// holds.
    async fn refused_as_unlisted(
        holders: &ScopeHolders,
        ctx: &SecurityContext,
        scope: &Scope,
    ) -> bool {
        matches!(holders.require(ctx, scope).await, Err(StoreError::Backend(_)))
    }

    /// The holders of scopes that `stores` keep: the test's own example, of the three kinds the
    /// domain makes holders, the sessions, the channels and the projects.
    ///
    /// Which kinds hold scopes is the kernel's to list; the machinery is tested with these.
    fn holders_in(stores: &EntityStores) -> ScopeHolders {
        let kinds: Vec<Arc<dyn HolderKind>> = vec![
            Arc::new(StoredHolders::new(Arc::clone(&stores.sessions))),
            Arc::new(StoredHolders::new(Arc::clone(&stores.channels))),
            Arc::new(StoredHolders::new(Arc::clone(&stores.projects))),
        ];
        ScopeHolders::new(kinds)
    }

    /// The holders of sessions alone that `stores` keep.
    fn sessions_in(stores: &EntityStores) -> Arc<ScopeHolders> {
        let sessions: Arc<dyn HolderKind> =
            Arc::new(StoredHolders::new(Arc::clone(&stores.sessions)));
        Arc::new(ScopeHolders::new(vec![sessions]))
    }

    /// Something is put into a scope only while its holder is there, a channel's session among it,
    /// which is not marked with the session.
    #[tokio::test]
    async fn a_scope_is_entered_only_while_its_holder_is_there() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let holders = holders_in(&stores);
        let system = SecurityContext::system();
        let mut session = bare_session(SessionId::new());
        let mut channel = make_channel(session.id, "main");
        let mut project = Project::own_of(session.id, ActorId::User(UserId::new()));
        stores.sessions.create(&system, &mut session).await.unwrap();
        stores.channels.create(&system, &mut channel).await.unwrap();
        stores.projects.create(&system, &mut project).await.unwrap();
        let in_session = Scope::SessionScope { session_id: session.id };
        let in_channel = Scope::ChannelScope { session_id: session.id, channel_id: channel.id };
        let in_project = Scope::ProjectScope { project_id: project.id };
        let elsewhere =
            Scope::ChannelScope { session_id: SessionId::new(), channel_id: channel.id };

        for scope in [&in_session, &in_channel, &in_project, &Scope::GlobalScope] {
            holders.require(&system, scope).await.expect("its holder is there");
        }
        assert!(refused(&holders, &elsewhere).await, "a channel of another session is none");

        let mark = Removal::now(ActorId::System);
        stores.projects.delete(&system, project.id, &mark).await.unwrap();
        assert!(refused(&holders, &in_project).await, "a deleted project holds nothing new");
        stores.sessions.delete(&system, session.id, &mark).await.unwrap();
        assert!(refused(&holders, &in_session).await, "nor a deleted session");
        assert!(refused(&holders, &in_channel).await, "nor a channel of a deleted session");
        holders
            .require(&system, &Scope::GlobalScope)
            .await
            .expect("the global scope has no holder");
    }

    /// A holder `ctx` may not read holds nothing they put into its scope, but a channel's session
    /// is asked in the kernel's name; a scope whose holder no listed kind holds is refused, before
    /// any holder is read.
    #[tokio::test]
    async fn a_holder_is_asked_by_its_kind_and_a_channels_session_in_the_kernels_name() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let holders = holders_in(&stores);
        let system = SecurityContext::system();
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let hers = SecurityContext::new(alice);
        let mut session = Session {
            security_attributes: SecurityAttributes::owned_by(bob),
            ..bare_session(SessionId::new())
        };
        let mut channel = Channel {
            security_attributes: SecurityAttributes::owned_by(alice),
            ..make_channel(session.id, "hers")
        };
        stores.sessions.create(&system, &mut session).await.unwrap();
        stores.channels.create(&system, &mut channel).await.unwrap();
        let in_session = Scope::SessionScope { session_id: session.id };
        let in_channel = Scope::ChannelScope { session_id: session.id, channel_id: channel.id };

        let asked = holders.require(&hers, &in_session).await;
        assert!(matches!(asked, Err(StoreError::NotFound { .. })), "not hers: {asked:?}");
        holders.require(&hers, &in_channel).await.expect("her channel, its session the kernel's");

        let without_channels = sessions_in(&stores);
        let unlisted = refused_as_unlisted(&without_channels, &system, &in_channel).await;
        assert!(unlisted, "no kind holds a channel's");
        without_channels.require(&system, &in_session).await.expect("a session's is held");
        let none = ScopeHolders::new(Vec::new());
        assert!(
            refused_as_unlisted(&none, &system, &in_session).await,
            "nor anything held, by none"
        );
        let channels: Arc<dyn HolderKind> =
            Arc::new(StoredHolders::new(Arc::clone(&stores.channels)));
        let without_sessions = ScopeHolders::new(vec![channels]);
        let his = SecurityContext::new(bob);
        let unlisted = refused_as_unlisted(&without_sessions, &his, &in_channel).await;
        assert!(unlisted, "its session's kind is unlisted, though he may not read the channel");
        let user = Scope::UserScope { user_id: UserId::new() };
        for scope in [&user, &Scope::GlobalScope] {
            none.require(&system, scope).await.expect("no holder to ask");
        }
    }

    /// The lifecycle of bundles in `stores`, announced on `events` and guarded by `holders`.
    fn guarded(
        stores: &EntityStores,
        events: Arc<dyn EventPublisher>,
        holders: &Arc<ScopeHolders>,
    ) -> Lifecycle<ComponentBundle> {
        let policy = Arc::new(AllowAllPolicy::new());
        Lifecycle::new(&stores.component_bundles, events, policy).guarded(holders)
    }

    /// What is put into a scope whose holder no kind holds is refused and not kept, though no store
    /// failed: a kind left out refuses rather than admits.
    ///
    /// It holds of the scope itself, a channel's where only sessions are listed, and of the scope
    /// around it, a channel's session where only channels are.
    #[tokio::test]
    async fn what_is_put_into_a_scope_no_kind_holds_is_not_kept() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let mut channel = make_channel(session.id, "side");
        stores.channels.create(&system, &mut channel).await.unwrap();
        let in_channel = Scope::ChannelScope { session_id: session.id, channel_id: channel.id };
        let channels: Arc<dyn HolderKind> =
            Arc::new(StoredHolders::new(Arc::clone(&stores.channels)));
        let channels_alone = Arc::new(ScopeHolders::new(vec![channels]));

        for (holders, unlisted) in
            [(sessions_in(&stores), "channels"), (channels_alone, "sessions")]
        {
            let bundles = guarded(&stores, Arc::new(()), &holders);
            let mut bundle = make_bundle(unlisted, &in_channel);
            let made = bundles.create(&system, &mut bundle).await;

            assert!(matches!(made, Err(StoreError::Backend(_))), "{unlisted} unlisted: {made:?}");
            let left = stores.component_bundles.get(&system, bundle.id).await;
            assert!(matches!(left, Err(StoreError::NotFound { .. })), "not kept: {left:?}");
        }
    }

    /// What is restored into a scope whose holder no kind holds stays deleted, and the fault of the
    /// composition is answered, not that the document is not found.
    #[tokio::test]
    async fn what_is_restored_into_a_scope_no_kind_holds_stays_deleted() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let bundles = guarded(&stores, Arc::new(()), &sessions_in(&stores));
        let system = SecurityContext::system();
        let in_channel =
            Scope::ChannelScope { session_id: SessionId::new(), channel_id: ChannelId::new() };
        let mut bundle = make_bundle("unlisted", &in_channel);
        stores.component_bundles.create(&system, &mut bundle).await.unwrap();
        let mark = Removal::now(ActorId::System);
        stores.component_bundles.delete(&system, bundle.id, &mark).await.unwrap();

        let restored = bundles.restore(&system, bundle.id).await;

        assert!(matches!(restored, Err(StoreError::Backend(_))), "refused: {restored:?}");
        stores.component_bundles.get_deleted(&system, bundle.id).await.expect("still deleted");
    }

    /// What was put into a scope after its holder's deletion went through it is taken back: what
    /// was made is purged, and what was restored is marked deleted again with the mark it carried.
    #[tokio::test]
    async fn what_is_put_into_a_scope_whose_holder_went_is_taken_back() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let holders = sessions_in(&stores);
        let bundles = guarded(&stores, Arc::new(()), &holders);
        let system = SecurityContext::system();
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let in_session = Scope::SessionScope { session_id: session.id };

        let mut kept = make_bundle("kept", &in_session);
        bundles.create(&system, &mut kept).await.expect("its session is there");
        let alone = Removal::now(ActorId::System);
        stores.component_bundles.delete(&system, kept.id, &alone).await.unwrap();
        bundles.restore(&system, kept.id).await.expect("still there");

        // The session goes, and its scope was gone through: `kept` went with it.
        let mark = Removal::now(ActorId::System);
        stores.sessions.delete(&system, session.id, &mark).await.unwrap();
        stores.component_bundles.delete(&system, kept.id, &mark).await.unwrap();
        let mut late = make_bundle("late", &in_session);
        let refused = bundles.create(&system, &mut late).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "made too late: {refused:?}");
        assert!(
            stores.component_bundles.get_deleted(&system, late.id).await.is_err(),
            "taken back for good"
        );
        let refused = bundles.restore(&system, kept.id).await;
        let gone = refused.as_ref().err().and_then(StoreError::not_found::<ComponentBundle>);
        assert_eq!(gone, Some(kept.id), "restored too late, it is not found: {refused:?}");
        assert_eq!(
            stores.component_bundles.get_deleted(&system, kept.id).await.unwrap().removal,
            mark,
            "stays deleted with the session, as it was"
        );
    }

    /// What is taken back as the holder of its scope went meanwhile is announced as it is undone,
    /// as its making or restoring was announced: made, then deleted; restored, then deleted again.
    #[tokio::test]
    async fn what_is_taken_back_is_announced_as_the_counterpart_of_what_was() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let holders = sessions_in(&stores);
        let announced = Arc::new(Announced::default());
        let bundles = guarded(&stores, Arc::<Announced>::clone(&announced), &holders);
        let system = SecurityContext::system();
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let in_session = Scope::SessionScope { session_id: session.id };
        let mut kept = make_bundle("kept", &in_session);
        bundles.create(&system, &mut kept).await.unwrap();
        let mark = Removal::now(ActorId::System);
        bundles.delete(&system, &kept, &mark).await.unwrap();
        stores.sessions.delete(&system, session.id, &mark).await.unwrap();
        announced.taken();

        let mut late = make_bundle("late", &in_session);
        bundles.create(&system, &mut late).await.expect_err("made too late");
        let made = [EntityChange::Created, EntityChange::Deleted];
        assert_eq!(
            changes_of::<ComponentBundle>(&announced.taken(), &late.id),
            made,
            "made, then taken back"
        );

        bundles.restore(&system, kept.id).await.expect_err("restored too late");
        let restored = [EntityChange::Restored, EntityChange::Deleted];
        assert_eq!(
            changes_of::<ComponentBundle>(&announced.taken(), &kept.id),
            restored,
            "restored, then taken back"
        );
    }
}
