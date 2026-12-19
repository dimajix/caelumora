//! What lies in a scope goes with what holds it (issue 178): the personalities, session templates,
//! component bundles, agents, workspaces and skills of a session's scope - and of the scopes of its
//! channels - are deleted with the session, restored with it and purged with it, a workspace with
//! its place (issue 251); those of a channel's scope are deleted and restored with the channel; the
//! artifacts of a project's scope, with their content (issue 271), go with the project - with the
//! session whose own it is (issue 467). The procedures of sessions, channels and projects are the
//! callers, through `ScopedEntities`. The group of the participants of a session or channel
//! lies in its scope too, but is not among it: it belongs to the session or channel itself, its
//! companion, deleted and restored with its own mark (issues 348, 639, `ParticipantGroups`).
//!
//! Each kind that may lie in a scope goes with its holder by its `Lifecycle` (issues 323, 639),
//! kept by `ScopedEntities` in the order it was registered (`KernelBuilder::scoped_lifecycle`).
//! What is done with what lies in a scope is the same for every kind and written once
//! (`ScopedKind`, issue 461): what is deleted and restored is announced as its lifecycle announces
//! it - personalities, session templates and component bundles, which have no owner of their own,
//! by a lifecycle that announces nothing -, and what is kept behind an entity - an agent's state, a
//! workspace's place, an artifact's content - is removed by its keepers through the kind's
//! `Lifecycle` once the entity's purge is begun, before the entity is purged (issues 492, 639): no
//! restoring takes it back meanwhile.
//!
//! Nothing is put into a scope whose holder is gone (issue 458): the `Lifecycle` of a kind with a
//! scope asks `ScopeHolders` first that the holder is there and not deleted, and once it is
//! written, asks again (`Lifecycle::guarded`). A holder is marked deleted before its scope is gone
//! through, so that who asks afterwards is refused; what was put there before is deleted with it,
//! and what was put there meanwhile - after the scope was gone through - is taken back.
//!
//! Whatever is put into a scope by its name is found there or made (`found_or_made`, issue 250):
//! looked up once more if making it finds the name taken, by one made meanwhile.
//!
//! What lies in the scope is listed in the kernel's name, so that all of it is found, whatever the
//! caller may read; nothing of the list reaches the caller. It is deleted and restored in the
//! caller's name (issue 320): the store asks each as it asks of anything deleted or restored alone,
//! and marks it with the holder's mark - the one `Removal` of the deletion, by the caller (issue
//! 469). What may lie in a scope is not always its holder's owner's - a contributor's agent in a
//! session's, an artifact another participant published into a project's -, so deleting deletes
//! what the caller may and answers what is left; the holder refuses its deletion if anything is
//! (`ScopeNotEmpty`): it is kept, and what is left is plain to see until its owners delete it.
//! Restoring restores what the caller may and leaves the rest deleted, for its owners to restore:
//! the holder comes back all the same. Purging, the system's or an administrator's, is done in the
//! kernel's name.

use crate::lifecycle::Lifecycle;
use async_trait::async_trait;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, Scope, Scoped, ScopedField};
use caelumora_domain::store::{
    EntityKind, NoEntity, StoreError, StoreResult, StoreResultExt, Stored,
};
use caelumora_security::SecurityContext;
use caelumora_store::{Deleted, EntityStore, EntityStores};
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use tracing::{info, warn};

/// What is left in the scope of something being deleted, which the caller
/// may not delete (issue 320): what they may was deleted, the holder is
/// kept. `left` says how many of each kind are left - not which, since they
/// need not be the caller's to read. The message is meant for users, and it
/// answers for itself wherever it travels - alone or in the error of what
/// holds the scope (`error::user_message`, the REST API's `409
/// scope_not_empty`).
#[derive(Debug, thiserror::Error)]
#[
    error(
        "The {} is not deleted: {} of what lies in its scope may not be deleted by you",
        shown_holder(.holder),
        shown_left(.left),
    )
]
pub struct ScopeNotEmpty {
    /// The scope of what was to be deleted: a session's, a channel's or a project's.
    pub holder: Scope,
    /// How many of each kind are left.
    pub left: Vec<(EntityKind, usize)>,
}

impl ScopeNotEmpty {
    /// Refuses the deletion of what holds `holder` if anything is `left`.
    pub(crate) fn require_empty(
        holder: &Scope,
        left: Vec<(EntityKind, usize)>,
    ) -> Result<(), Self> {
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

/// The `Lifecycle` of a kind that may lie in a scope, as `ScopedEntities` goes through it, whatever
/// its kind (issues 178, 323): what of the kind lies in a scope is listed in the kernel's name,
/// deleted and restored in the caller's and purged in the kernel's - the same for every kind, each
/// announced as its lifecycle announces it and purged with what is kept behind it.
#[async_trait]
pub(crate) trait ScopedKind: Send + Sync {
    /// The kind it deletes, restores and purges.
    fn kind(&self) -> EntityKind;

    /// Deletes what of its kind lies in `holder` or within it on behalf of `ctx`, as far as they
    /// may, marked with `removal`, the holder's mark (issue 469), and announces it; answers how
    /// many are left.
    ///
    /// # Errors
    /// Whatever else the store reports; what was deleted before stays
    /// deleted.
    async fn delete_lying_in(
        &self,
        ctx: &SecurityContext,
        holder: &Scope,
        removal: &Removal,
    ) -> StoreResult<usize>;

    /// Restores what of its kind lies in `holder` or within it and carries `removal`, the holder's
    /// mark - what was deleted with it (issue 469) -, on behalf of `ctx`, and announces it. One
    /// whose name was taken meanwhile stays deleted, as does one `ctx` may not restore.
    ///
    /// # Errors
    /// Whatever else the store reports; what was restored before stays
    /// restored.
    async fn restore_lying_in(
        &self,
        ctx: &SecurityContext,
        holder: &Scope,
        removal: &Removal,
    ) -> StoreResult<()>;

    /// Purges what of its kind lies in `holder` or within it and is deleted, each after what is
    /// kept behind it (`Lifecycle::purge`), in the kernel's name.
    ///
    /// # Errors
    /// Whatever a keeper and the store report; what was purged before stays purged.
    async fn purge_lying_in(&self, holder: &Scope) -> StoreResult<()>;
}

#[async_trait]
impl<T> ScopedKind for Lifecycle<T>
where
    T: Stored<Within = NoEntity, Field: ScopedField> + Scoped,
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
            // Announced as it is deleted; left only if it is still there: one deleted meanwhile
            // by another is gone.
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

/// Deletes, restores and purges what lies in a scope with what holds it
/// (issue 178), each kind by its `Lifecycle`, in the order they were
/// registered.
pub(crate) struct ScopedEntities {
    kinds: Vec<Arc<dyn ScopedKind>>,
}

impl fmt::Debug for ScopedEntities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopedEntities").finish_non_exhaustive()
    }
}

impl ScopedEntities {
    /// Goes through the lifecycles of `kinds` in their order.
    pub(crate) fn new(kinds: Vec<Arc<dyn ScopedKind>>) -> Self {
        Self { kinds }
    }

    /// Deletes what lies in `holders` or within them - the scopes of what is deleted: a session's
    /// and its own project's (issue 467), or a channel's - on behalf of `ctx`, as far as they may
    /// delete it, marked with `removal`, the mark of what holds them (issue 469), and announces it
    /// as its owner announces a deletion. Answers what is left, by kind, counted over all of them -
    /// empty if nothing is -, which the holder refuses its deletion for (`ScopeNotEmpty`).
    ///
    /// Called once the holder is marked deleted, so that nothing goes unless the holder's deletion
    /// was granted, and nothing reaches the holder while its scope goes; what goes carries its mark
    /// and comes back with it (`restore_lying_in`). If something is left, the caller takes the mark
    /// away again.
    ///
    /// # Errors
    /// Whatever the store reports; what was deleted before stays deleted.
    pub(crate) async fn delete_lying_in(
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

    /// Restores what lies in `holders` or within them and was deleted with them - what carries
    /// `removal`, the mark of what holds them (issue 469) - on behalf of `ctx`, and announces it as
    /// its owner announces a restoring. What was deleted on its own stays deleted, as a channel
    /// deleted before its session does; so does one whose name was taken meanwhile (issue 250) and
    /// one `ctx` may not restore (issue 320), and the others are restored all the same.
    ///
    /// # Errors
    /// Whatever else the store reports; what was restored before stays restored.
    pub(crate) async fn restore_lying_in(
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

    /// Purges what lies in `holders` or within them and is deleted, with what its owner purges with
    /// it: the agents' state, the workspaces' places, the artifacts' content.
    ///
    /// # Errors
    /// Whatever the store reports, a place or a content that cannot be removed among it
    /// (`KeptBehind`); what was purged before stays purged.
    pub(crate) async fn purge_lying_in(&self, holders: &[Scope]) -> StoreResult<()> {
        for kind in &self.kinds {
            for holder in holders {
                kind.purge_lying_in(holder).await?;
            }
        }
        Ok(())
    }
}

/// A kind that holds scopes - the sessions, the channels, the projects -: whether its holder of a
/// scope is there for whoever puts something into it (issue 458), as `ScopedKind` is what one kind
/// does for the scopes it lies in.
#[async_trait]
pub(crate) trait HolderKind: Send + Sync {
    /// Whether `scope` is one a holder of this kind holds.
    fn holds_scope(&self, scope: &Scope) -> bool;

    /// Requires that `ctx` may put something into `scope`, one this kind holds: they read its
    /// holder, it is not deleted, and it holds that very scope.
    ///
    /// # Errors
    /// `StoreError::NotFound` for a holder `ctx` may not read, one that is deleted, or one that
    /// holds another scope than `scope` names - a channel of another session -; whatever else the
    /// store reports.
    async fn require(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()>;
}

/// The holders of one kind, as its store keeps them: the one `HolderKind` of every kind that holds
/// scopes, by what the domain tells of the kind - which one holds a scope (`Holder::holder_id`) and
/// which scope one holds (`Holder::holds`).
pub(crate) struct StoredHolders<H: Holder> {
    store: Arc<dyn EntityStore<H>>,
}

impl<H: Holder> StoredHolders<H> {
    /// The holders kept in `store`.
    pub(crate) fn new(store: Arc<dyn EntityStore<H>>) -> Self {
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
            return Err(no_holder(scope));
        };
        if self.store.get(ctx, id.clone()).await?.holds() != *scope {
            return Err(StoreError::NotFound { entity: H::KIND.name(), id: id.to_string() });
        }
        Ok(())
    }
}

/// That no holder of `scope` is found: none of the kinds asked holds it.
fn no_holder(scope: &Scope) -> StoreError {
    StoreError::NotFound { entity: "holder of a scope", id: format!("{scope:?}") }
}

/// The holders of scopes, one kind each - sessions, channels, projects -: whether one is there for
/// whoever puts something into its scope (issue 458), as the `Lifecycle` of a kind with a scope
/// asks it (`Lifecycle::guarded`): before anything is written (`require`) and once it is
/// (`still_there`). A holder is marked deleted before its scope is gone through
/// (`ScopedEntities::delete_lying_in`), so that who asks afterwards is refused, and what was
/// written meanwhile is taken back.
pub(crate) struct ScopeHolders {
    kinds: Vec<Arc<dyn HolderKind>>,
}

impl ScopeHolders {
    /// The kinds `kinds`, each asked for the scopes it holds.
    pub(crate) fn new(kinds: Vec<Arc<dyn HolderKind>>) -> Self {
        Self { kinds }
    }

    /// Requires that `ctx` may put something into `scope`: they read its holder, of the kind that
    /// holds it, and it is not deleted. The holder of the scope around it - a channel's session -
    /// is asked after it, in the kernel's name, since a channel is not marked with its session -
    /// after, so that who may not read the channel learns nothing of the session. A scope without
    /// a holder - a user's, a group's, the global one - asks nothing; one with a holder that no
    /// kind registered holds is refused, so that a kind left out refuses rather than admits.
    /// Asked whatever the kind, also of a scope the kind cannot lie in, which the store then
    /// refuses (`Stored::validate`).
    ///
    /// # Errors
    /// `StoreError::NotFound` for a holder `ctx` may not read, that is deleted or that no kind
    /// holds, or a channel of another session than the scope names.
    pub(crate) async fn require(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        self.require_held(ctx, scope).await?;
        if let Some(around) = scope.around() {
            self.require_held(&SecurityContext::system(), &around).await?;
        }
        Ok(())
    }

    /// Requires of the kind that holds `scope` that `ctx` may put something into it, as `require`
    /// asks it of one scope.
    async fn require_held(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        match scope {
            Scope::SessionScope { .. }
            | Scope::ChannelScope { .. }
            | Scope::ProjectScope { .. } => {
                let kind = self.kinds.iter().find(|kind| kind.holds_scope(scope));
                kind.ok_or_else(|| no_holder(scope))?.require(ctx, scope).await
            }
            Scope::UserScope { .. } | Scope::GroupScope { .. } | Scope::GlobalScope => Ok(()),
        }
    }

    /// Whether the holder of `scope` is still there, asked in the kernel's name, once something was
    /// put there (`Lifecycle::keep_made`, `Lifecycle::restore`): `Err(NotFound)` if it went. Any
    /// other failure is the store's and says nothing of the holder: logged, and what was put there
    /// kept.
    pub(crate) async fn still_there(&self, scope: &Scope) -> StoreResult<()> {
        match self.require(&SecurityContext::system(), scope).await {
            Err(gone @ StoreError::NotFound { .. }) => Err(gone),
            Err(e) => {
                warn!("Whether what holds a scope is still there could not be asked: {e}");
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }
}

/// The holders of the scopes of the kernel's kinds - the sessions, the channels and the projects -,
/// as `stores` keep them: the one place they are listed, for the kernel's builder and the kernel's
/// tests alike.
pub(crate) fn scope_holders(stores: &EntityStores) -> Arc<ScopeHolders> {
    Arc::new(ScopeHolders::new(vec![
        Arc::new(StoredHolders::new(Arc::clone(&stores.sessions))),
        Arc::new(StoredHolders::new(Arc::clone(&stores.channels))),
        Arc::new(StoredHolders::new(Arc::clone(&stores.projects))),
    ]))
}

/// Whether `deleted` says it was deleted; `false` also if it was not the
/// caller's to delete (issue 320), which leaves it.
fn deleted_unless_refused(deleted: StoreResult<bool>) -> StoreResult<bool> {
    match deleted {
        Err(StoreError::PermissionDenied(_)) => Ok(false),
        deleted => deleted,
    }
}

/// Nothing if `restored` says `deleted` was restored, or that it stays deleted - logged: its name
/// was taken meanwhile, it is not the caller's to restore (issue 320), its purge is begun (issue
/// 492), or what holds its scope went meanwhile (issue 458).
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

/// What `find` finds, or else what `make` makes - with whether it was made (issue 250). If another
/// made one of its name meanwhile, the store refused the second - `taken` says whether `make`
/// failed so - and what `find` finds then is the one. Only "there is none" means "make one": a
/// lookup that failed is an error, not a reason for a second of that name (issue 77).
///
/// # Errors
/// Whatever `find` reports, and whatever `make` reports - a name taken too, if `find` finds nothing
/// afterwards: the one of that name lies where the caller may not read it.
pub(crate) async fn found_or_made<T, E, Found, Made>(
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
    use crate::event::EventBus;
    use crate::lifecycle::Lifecycle;
    use crate::testing::{Announced, World};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::channel::Channel;
    use caelumora_domain::component::{ComponentBundle, ComponentBundleId};
    use caelumora_domain::event::EventPublisher;
    use caelumora_domain::event::{EntityChange, GlobalEvent};
    use caelumora_domain::project::Project;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::{AllowAllPolicy, OwnershipPolicy, Policies, SecurityContext};
    use caelumora_store::{EntityStores, Persistence};
    use std::slice;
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

    /// Issue 250: one made by another meanwhile is found by a second look; a name taken that a
    /// second look does not find is the caller's to learn; another failure is no reason to look.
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

    /// The holders of scopes that `stores` keep, of the three kinds that hold them: the sessions,
    /// the channels and the projects.
    fn holders_in(stores: &EntityStores) -> ScopeHolders {
        let kinds: Vec<Arc<dyn HolderKind>> = vec![
            Arc::new(StoredHolders::new(Arc::clone(&stores.sessions))),
            Arc::new(StoredHolders::new(Arc::clone(&stores.channels))),
            Arc::new(StoredHolders::new(Arc::clone(&stores.projects))),
        ];
        ScopeHolders::new(kinds)
    }

    /// The holders of sessions alone that `stores` keep, for the tests of what is put into a
    /// session's scope.
    fn sessions_in(stores: &EntityStores) -> Arc<ScopeHolders> {
        let sessions: Arc<dyn HolderKind> =
            Arc::new(StoredHolders::new(Arc::clone(&stores.sessions)));
        Arc::new(ScopeHolders::new(vec![sessions]))
    }

    /// Issue 458: something is put into a scope only while its holder is there - a channel's
    /// session among it, which is not marked with the session.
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

    /// Issue 458: a holder `ctx` may not read holds nothing they put into its scope, but a
    /// channel's session is asked in the kernel's name, after the channel, so that who reads the
    /// channel puts into its scope what they may; a scope whose holder no kind registered holds
    /// is refused, so that a kind left out refuses rather than admits.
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
        assert!(refused(&without_channels, &in_channel).await, "no kind holds a channel's");
        without_channels.require(&system, &in_session).await.expect("a session's is held");
        let none = ScopeHolders::new(Vec::new());
        assert!(refused(&none, &in_session).await, "nor anything held, by none");
        let user = Scope::UserScope { user_id: UserId::new() };
        for scope in [&user, &Scope::GlobalScope] {
            none.require(&system, scope).await.expect("no holder to ask");
        }
    }

    /// A bundle `name` in `scope`, the system's.
    fn bundle(name: &str, scope: &Scope) -> ComponentBundle {
        ComponentBundle::new(
            ScopedName::new(name, scope.clone()).unwrap(),
            Default::default(),
            SecurityAttributes::systems(),
        )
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

    /// Issue 458: what was put into a scope after its holder's deletion went through it is taken
    /// back - made, purged; restored, marked deleted again with the mark it carried.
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

        let mut kept = bundle("kept", &in_session);
        bundles.create(&system, &mut kept).await.expect("its session is there");
        let alone = Removal::now(ActorId::System);
        stores.component_bundles.delete(&system, kept.id, &alone).await.unwrap();
        bundles.restore(&system, kept.id).await.expect("still there");

        // The session goes, and its scope was gone through: `kept` went with it.
        let mark = Removal::now(ActorId::System);
        stores.sessions.delete(&system, session.id, &mark).await.unwrap();
        stores.component_bundles.delete(&system, kept.id, &mark).await.unwrap();
        let mut late = bundle("late", &in_session);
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

    /// The changes of `bundle` among `announced`, in order.
    fn changes_of(announced: &[GlobalEvent], bundle: ComponentBundleId) -> Vec<EntityChange> {
        let about = |event: &GlobalEvent| match event.about::<ComponentBundle>() {
            Some((id, change)) if id == bundle => Some(change.clone()),
            _ => None,
        };
        announced.iter().filter_map(about).collect()
    }

    /// Issue 593: what is taken back as the holder of its scope went meanwhile is announced as it
    /// is undone - made, then deleted; restored, then deleted again -, as its making or restoring
    /// was announced: what was announced is what happened.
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
        let mut kept = bundle("kept", &in_session);
        bundles.create(&system, &mut kept).await.unwrap();
        let mark = Removal::now(ActorId::System);
        bundles.delete(&system, &kept, &mark).await.unwrap();
        stores.sessions.delete(&system, session.id, &mark).await.unwrap();
        announced.taken();

        let mut late = bundle("late", &in_session);
        bundles.create(&system, &mut late).await.expect_err("made too late");
        let made = [EntityChange::Created, EntityChange::Deleted];
        assert_eq!(changes_of(&announced.taken(), late.id), made, "made, then taken back");

        bundles.restore(&system, kept.id).await.expect_err("restored too late");
        let restored = [EntityChange::Restored, EntityChange::Deleted];
        assert_eq!(changes_of(&announced.taken(), kept.id), restored, "restored, then taken back");
    }

    /// Issue 593: what lies in a scope and announces nothing of its own - here a
    /// component bundle - is deleted and restored with its holder without a word, though the
    /// kernel's bus carries what other writers announce of the same kind.
    #[tokio::test]
    async fn what_announces_nothing_goes_with_its_holder_without_a_word() {
        let world = World::new().await;
        let session = world.session_of(&[], &[], &[]).await;
        let in_session = Scope::SessionScope { session_id: session.id() };
        let stores = world.kernel.entity_stores();
        let system = SecurityContext::system();
        let mut subscription = world.kernel.event_bus().subscribe_all();
        let mut bundle = bundle("quiet", &in_session);
        let announcing = Lifecycle::new(
            &stores.component_bundles,
            Arc::<EventBus>::clone(world.kernel.event_bus()),
            Arc::new(AllowAllPolicy::new()),
        );
        announcing.create(&system, &mut bundle).await.unwrap();
        let heard = changes_of(&subscription.drain().await, bundle.id);
        assert_eq!(heard, [EntityChange::Created], "the bus carries it");

        let scoped = world.kernel.scoped_entities();
        let mark = Removal::now(ActorId::System);
        let holders = slice::from_ref(&in_session);
        scoped.delete_lying_in(&system, holders, &mark).await.unwrap();
        assert!(stores.component_bundles.get(&system, bundle.id).await.is_err(), "gone with it");
        scoped.restore_lying_in(&system, holders, &mark).await.unwrap();
        stores.component_bundles.get(&system, bundle.id).await.expect("back with it");
        let heard = changes_of(&subscription.drain().await, bundle.id);
        assert!(heard.is_empty(), "neither announced: {heard:?}");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}
