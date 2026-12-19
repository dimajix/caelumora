//! `Lifecycle`: the lifecycle of one kind of document as its manager carries it out.
//!
//! A document is made, marked deleted, its mark taken away, and purged. Each change but a purge is
//! announced as it is stored. What goes with a document goes with it: its companions, all or none;
//! what is kept behind it, removed with it; and, where the kind is guarded, the document is put
//! into a scope only while the holder of the scope is there.
//!
//! A companion is made and restored before the document, asked ahead whether the caller may,
//! deleted at once after the document's mark, and purged after what lies behind it. Each step that
//! fails takes back what was done of it (`all_or_nothing`). A companion that keeps in step with its
//! document follows every change of it as well, by the document it is handed to
//! (`Companion::follow`, `StoredDocument`), such as the group of the participants of a session.
//!
//! The guard of the holder asks before anything is written (`require_creatable`) and once it is
//! written (`keep_made`, as a document is made and as it is restored). A holder is marked deleted
//! before its scope is gone through, so that whoever asks afterwards is refused. What was written
//! meanwhile is taken back: what was made is purged with what is kept behind it, and what was
//! restored is marked deleted again with the mark it carried.

use crate::behind::KeptBehind;
use crate::compensation::all_or_nothing;
use crate::scoped::ScopeHolders;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Scope, Scoped};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext};
use caelumora_store::{Deleted, EntityStore};
use std::fmt;
use std::ops::AsyncFnOnce;
use std::sync::Arc;
use tracing::info;

/// The lifecycle of the documents of one kind, as the manager of the kind carries it out, whoever
/// owns the kind.
///
/// Each document is made, marked deleted, its mark taken away or purged in the store, which asks
/// whether the caller may. Each change but a purge is announced as it is stored, so that whoever
/// makes a change announces it, an undo as much as the change it undoes. Its companions go and come
/// back with a document. What its keepers keep behind a document goes as the document is purged or
/// discarded. Where the kind is guarded (`guarded`), a document is put into a scope only while the
/// holder of the scope is there.
pub struct Lifecycle<T: Stored> {
    store: Arc<dyn EntityStore<T>>,
    events: Arc<dyn EventPublisher>,
    /// Asked what a caller may make before anything else is read (`require_creatable`).
    policy: Arc<dyn AccessPolicy>,
    /// What is kept behind a document, removed in this order before the document is purged.
    behind: Vec<Arc<dyn KeptBehind<T>>>,
    /// The holders of scopes, and where a document of the kind lies, for a kind with a scope
    /// (`guarded`).
    guard: Option<Guard<T>>,
    /// What goes and comes back with a document, in this order (`with_companion`).
    companions: Vec<Arc<dyn Companion<T>>>,
}

/// What goes and comes back with a document of a kind, in the kernel's name, all or none.
///
/// It is implemented by the owner of what goes with the document, such as the group of the
/// participants of a session. It is made and restored before the document, so that whoever reads
/// the document by its group hears it made or restored. It is deleted at once after the document's
/// mark, and purged after what lies behind the document. One that keeps in step with its document
/// follows every change of it, by the document's `Writing` (`follow`).
#[async_trait]
pub trait Companion<T: Stored>: Send + Sync + fmt::Debug {
    /// Makes the companion of `document`, before it is stored.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn make(&self, document: &T) -> StoreResult<()>;

    /// Marks the companion of `document` deleted with `removal`, at once after it is marked.
    ///
    /// # Errors
    /// Whatever the store reports; nothing of the companion is deleted then.
    async fn delete(&self, document: &T, removal: &Removal) -> StoreResult<()>;

    /// Restores the companion of `document` that carries `removal`, before its mark is taken away.
    ///
    /// # Errors
    /// Whatever the store reports; nothing of the companion is restored then.
    async fn restore(&self, document: &T, removal: &Removal) -> StoreResult<()>;

    /// Removes the companion of `document` for good, after what lies behind it.
    ///
    /// It is called as the document is purged or discarded, or as its making is taken back. Nothing
    /// there is no error.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn purge(&self, document: &T) -> StoreResult<()>;

    /// Keeps the companion of `document` in step with a change of it, once the change is stored and
    /// before it is announced.
    ///
    /// `had` is the document as the change began. The document it is handed to has it follow every
    /// change (`StoredDocument::following`). It does nothing where the change did not touch what it
    /// follows, and nothing by default.
    ///
    /// # Errors
    /// Whatever the store reports; the change is stored by then.
    async fn follow(&self, _had: &T, _document: &T) -> StoreResult<()> {
        Ok(())
    }

    /// The scopes it holds for `document`, live or deleted, whose content goes with `document`,
    /// such as a session's own project's.
    ///
    /// None by default.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn holds(&self, _document: &T) -> StoreResult<Vec<Scope>> {
        Ok(Vec::new())
    }
}

impl<T: Stored> fmt::Debug for Lifecycle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lifecycle").field("kind", &T::KIND).finish_non_exhaustive()
    }
}

impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, asked by `policy` and announced through
    /// `events`, with nothing kept behind them and no holder to guard.
    pub fn new(
        store: &Arc<dyn EntityStore<T>>,
        events: Arc<dyn EventPublisher>,
        policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self {
            store: Arc::clone(store),
            events,
            policy,
            behind: Vec::new(),
            guard: None,
            companions: Vec::new(),
        }
    }

    /// The same lifecycle, making, deleting, restoring and purging `companion` with each document,
    /// after the companions it has.
    #[must_use]
    pub fn with_companion(mut self, companion: Arc<dyn Companion<T>>) -> Self {
        self.companions.push(companion);
        self
    }

    /// The same lifecycle, removing what `behind` keep behind a document, in their order, as it is
    /// purged or discarded.
    #[must_use]
    pub fn keeping_behind(self, behind: Vec<Arc<dyn KeptBehind<T>>>) -> Self {
        Self { behind, ..self }
    }

    /// The scopes the companions of `document` hold, whose content goes with it
    /// (`Companion::holds`).
    ///
    /// The cascade of a holder goes through them beside the scope it holds itself.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub async fn companions_hold(&self, document: &T) -> StoreResult<Vec<Scope>> {
        let mut scopes = Vec::new();
        for companion in &self.companions {
            scopes.extend(companion.holds(document).await?);
        }
        Ok(scopes)
    }

    /// The store of the kind, for what is read and changed of it apart from its lifecycle.
    pub fn store(&self) -> &Arc<dyn EntityStore<T>> {
        &self.store
    }

    /// Requires that `ctx` may make `document`: `Create…` of its kind with its attributes, then the
    /// holder of its scope there and readable to them (`ScopeHolders::require`).
    ///
    /// It is asked before anything else is read; `create` and the store ask again.
    ///
    /// # Errors
    /// `StoreError::PermissionDenied` if they may not make it; `StoreError::NotFound` for a holder
    /// `ctx` may not read or that is deleted.
    pub async fn require_creatable(&self, ctx: &SecurityContext, document: &T) -> StoreResult<()> {
        let creating = ActionType::create(T::KIND, document.security_attributes());
        self.policy.require(ctx, creating, StoreError::PermissionDenied).await?;
        match &self.guard {
            Some(guard) => guard.holders.require(ctx, &(guard.scope_of)(document)).await,
            None => Ok(()),
        }
    }

    /// Stores `document` as new on behalf of `ctx` (`Create…`, asked by the store), with its
    /// companions made before it, all or none.
    ///
    /// Where it has companions, it is asked ahead (`require_creatable`) and validated ahead
    /// (`Stored::validate`, its attributes), so that nothing is made for whoever may not make it or
    /// for what may not be stored. If it cannot be stored still, as when its name was taken
    /// meanwhile, what was made of its companions is taken back: marked deleted, announced so, and
    /// purged. Then the document is announced created, and kept only while the holder of its scope
    /// is there (`keep_made`).
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` and `NameTaken` among it; as
    /// `require_creatable` where it has companions; as `keep_made`.
    pub async fn create(&self, ctx: &SecurityContext, document: &mut T) -> StoreResult<()> {
        if !self.companions.is_empty() {
            self.require_creatable(ctx, document).await?;
            // What the store would refuse as invalid makes no companion either.
            let attributes = document.security_attributes().validate();
            attributes.and_then(|()| document.validate()).map_err(StoreError::Validation)?;
        }
        all_or_nothing("making a document with its companions", async |log| {
            for companion in &self.companions {
                companion.make(document).await?;
                let (companion, made) = (Arc::clone(companion), document.clone());
                log.record("making a companion", async move {
                    companion.delete(&made, &Removal::now(ActorId::System)).await?;
                    Ok(companion.purge(&made).await?)
                });
            }
            self.store.create(ctx, document).await
        })
        .await?;
        self.events.announce(GlobalEvent::created::<T>(&document.address()), document);
        self.keep_made(document).await
    }

    /// Keeps `document`, stored a moment ago, if the holder of its scope is still there, asked in
    /// the kernel's name; takes it back otherwise.
    ///
    /// Made after the holder's deletion went through the scope, it would be left behind. It is
    /// taken back as a holder's purge takes it: marked deleted, announced so as it was announced
    /// made, then purged with what is kept behind it. If removing fails, it stays deleted and goes
    /// with the holder's purge. If it was purged meanwhile with the holder, what is kept behind it
    /// is removed alone.
    ///
    /// # Errors
    /// `StoreError::NotFound` for the holder if it went, or whatever taking back reports.
    async fn keep_made(&self, document: &T) -> StoreResult<()> {
        let Some(guard) = &self.guard else { return Ok(()) };
        let Err(gone) = guard.holders.still_there(&(guard.scope_of)(document)).await else {
            return Ok(());
        };
        info!(
            kind = %T::KIND,
            id = %document.id(),
            "Taken back: what holds its scope went while it was made"
        );
        let system = SecurityContext::system();
        self.delete(&system, document, &Removal::now(ActorId::System)).await?;
        if !self.purge(&system, document.id()).await? {
            self.remove_behind(document).await?;
        }
        Err(gone)
    }

    /// Marks `document` deleted with `removal` on behalf of `ctx` (`Delete…`, asked by the store),
    /// then announces it deleted, as it was, and marks its companions deleted with the same mark,
    /// in the kernel's name.
    ///
    /// The event carries the document as it was handed in, before its mark. It is all or none: if a
    /// companion cannot go, those that went are restored and its mark is taken away again,
    /// announced so. `false` if the store finds nothing to mark.
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` among it.
    pub async fn delete(
        &self,
        ctx: &SecurityContext,
        document: &T,
        removal: &Removal,
    ) -> StoreResult<bool> {
        if !self.store.delete(ctx, document.id(), removal).await? {
            return Ok(false);
        }
        self.events.announce(GlobalEvent::deleted::<T>(&document.address()), document);
        if self.companions.is_empty() {
            return Ok(true);
        }
        all_or_nothing("deleting a document with its companions", async |log| {
            let (store, events) = (Arc::clone(&self.store), Arc::clone(&self.events));
            let id = document.id();
            log.record("marking a document deleted", async move {
                let restored = store.restore(&SecurityContext::system(), id).await?;
                events.announce(GlobalEvent::restored::<T>(&restored.address()), &restored);
                Ok(())
            });
            for companion in &self.companions {
                companion.delete(document, removal).await?;
                let (companion, deleted) = (Arc::clone(companion), document.clone());
                let removal = removal.clone();
                log.record("deleting a companion", async move {
                    Ok(companion.restore(&deleted, &removal).await?)
                });
            }
            Ok::<_, StoreError>(())
        })
        .await?;
        Ok(true)
    }

    /// Takes the mark of the deleted document `id` away on behalf of `ctx` (`Restore`, asked by the
    /// store), then announces it restored; answers it as stored.
    ///
    /// Where it has companions, it is asked ahead whether `ctx` may see (`deleted`) and restore it,
    /// and those that carry its mark come back first, in the kernel's name, all or none. If the
    /// document cannot come back, its companions are deleted again with its mark.
    ///
    /// A document of a kind with a scope is kept only if the holder of its scope is still there.
    /// Otherwise it is marked deleted again with the mark it carried, and announced so. The mark is
    /// read in the kernel's name before, since it is the kernel's to give back.
    ///
    /// # Errors
    /// Whatever the store reports. Among it:
    ///
    /// - `StoreError::NotFound` for no such deleted document, one `ctx` may not see, or one whose
    ///   purge has begun;
    /// - `StoreError::PermissionDenied`, where it has companions, before anything is restored if
    ///   `ctx` may see but not restore it;
    /// - `StoreError::NotFound` for the document, too, if the holder of its scope went, since what
    ///   it restores is what it needs (CODING-GUIDELINES, *A module's manager*).
    pub async fn restore(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T> {
        let deleted = match (self.companions.is_empty(), &self.guard) {
            (false, _) => Some(self.deleted(ctx, id.clone()).await?),
            (true, Some(_)) => {
                Some(self.store.get_deleted(&SecurityContext::system(), id.clone()).await?)
            }
            (true, None) => None,
        };
        self.restore_as_read(ctx, id, deleted).await
    }

    /// Takes the mark of `deleted` away on behalf of `ctx`, as `restore` does, for a document read
    /// already (`deleted`) so that what concerns it was asked before.
    ///
    /// # Errors
    /// As `restore`.
    pub async fn restore_deleted(
        &self,
        ctx: &SecurityContext,
        deleted: Deleted<T>,
    ) -> StoreResult<T> {
        self.restore_as_read(ctx, deleted.entity.id(), Some(deleted)).await
    }

    /// The deleted document `id` as `ctx` sees it (`ReadDeleted`), to be restored
    /// (`restore_deleted`).
    ///
    /// Whoever may not see it learns nothing more. It is refused if its purge has begun.
    ///
    /// # Errors
    /// `StoreError::NotFound` for no such deleted document, one `ctx` may not see or whose purge
    /// has begun; whatever else the store reports.
    pub async fn deleted(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<Deleted<T>> {
        let deleted = self.store.get_deleted(ctx, id.clone()).await?;
        if deleted.entity.record().purging() {
            return Err(StoreError::NotFound { entity: T::KIND.name(), id: id.to_string() });
        }
        Ok(deleted)
    }

    /// Takes the mark of the deleted document `id` away on behalf of `ctx`, with `deleted` as read
    /// before.
    ///
    /// `deleted` is needed where it has companions or is guarded. Where it has companions, it is
    /// asked ahead whether `ctx` may restore it (`Restore`), so that its companions come back for
    /// nobody else; the store asks again.
    ///
    /// # Errors
    /// As `restore`.
    async fn restore_as_read(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        deleted: Option<Deleted<T>>,
    ) -> StoreResult<T> {
        if let (false, Some(Deleted { entity, .. })) = (self.companions.is_empty(), &deleted) {
            let restoring = ActionType::restore(T::KIND, entity.security_attributes());
            self.policy.require(ctx, restoring, StoreError::PermissionDenied).await?;
        }
        let document = all_or_nothing("restoring a document with its companions", async |log| {
            if let Some(Deleted { entity, removal }) = &deleted {
                for companion in &self.companions {
                    companion.restore(entity, removal).await?;
                    let (companion, restored) = (Arc::clone(companion), entity.clone());
                    let removal = removal.clone();
                    log.record("restoring a companion", async move {
                        Ok(companion.delete(&restored, &removal).await?)
                    });
                }
            }
            self.store.restore(ctx, id).await
        })
        .await?;
        self.events.announce(GlobalEvent::restored::<T>(&document.address()), &document);
        let (Some(guard), Some(Deleted { removal, .. })) = (&self.guard, &deleted) else {
            return Ok(document);
        };
        if guard.holders.still_there(&(guard.scope_of)(&document)).await.is_ok() {
            return Ok(document);
        }
        info!(
            kind = %T::KIND,
            id = %document.id(),
            "Stays deleted: what holds its scope went while it was restored"
        );
        // Announced deleted again, as it was announced restored.
        self.delete(&SecurityContext::system(), &document, removal).await?;
        Err(StoreError::NotFound { entity: T::KIND.name(), id: document.id().to_string() })
    }

    /// Takes `document`, made a moment ago and not to be kept, back in the kernel's name.
    ///
    /// It is marked deleted with its companions and announced so, as its making was announced, then
    /// purged for good with what is kept behind it and its companions (`purge_for_good`).
    ///
    /// # Errors
    /// Whatever a keeper or the store reports; the document stays deleted then, its purge begun.
    pub async fn discard(&self, document: &T) -> StoreResult<()> {
        let system = SecurityContext::system();
        self.delete(&system, document, &Removal::now(system.caller_id)).await?;
        self.purge_for_good(document.id()).await?;
        Ok(())
    }

    /// Removes the deleted document `id` for good on behalf of `ctx`.
    ///
    /// The order is that of every purge of what has something behind it
    /// (`EntityStore::purge_behind`): its purge begun (`Purge`, asked by the store), then what is
    /// kept behind it (`remove_behind`), then its companions, then the document. It announces
    /// nothing, as no purge does. `false` if there was nothing deleted the caller could see.
    ///
    /// # Errors
    /// What a keeper fails with, or whatever the store reports. The document stays deleted, its
    /// purge begun, for the next purge to finish.
    pub async fn purge(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<bool> {
        self.purge_with(ctx, id, async |_| Ok::<_, StoreError>(())).await
    }

    /// Removes the deleted document `id` for good on behalf of `ctx`, as `purge` does, with what
    /// `besides` removes.
    ///
    /// `besides` runs once the purge has begun, after what is kept behind the document is removed
    /// and before its companions are purged. If it fails, the purge ends there, and the document
    /// stays deleted with its purge begun. It removes what else goes with the document, such as
    /// what lies in the scopes of a holder.
    ///
    /// # Errors
    /// As `purge`, and what `besides` fails with.
    pub async fn purge_with<E: From<StoreError>>(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        besides: impl AsyncFnOnce(&T) -> Result<(), E>,
    ) -> Result<bool, E> {
        let removing = async |document: &T| {
            self.remove_behind(document).await?;
            besides(document).await?;
            for companion in &self.companions {
                companion.purge(document).await?;
            }
            Ok(())
        };
        self.store.purge_behind(ctx, id, removing).await
    }

    /// Removes `id` for good in the kernel's name, with what is kept behind it and its companions,
    /// whether it was deleted or not.
    ///
    /// It marks the document deleted first if it is not, since only what was deleted is purged; its
    /// companions are not marked. It announces nothing. `false` if there is none.
    ///
    /// # Errors
    /// What a keeper fails with, or whatever else the store reports; the document stays deleted
    /// then, its purge begun.
    pub async fn purge_for_good(&self, id: T::Id) -> StoreResult<bool> {
        let system = SecurityContext::system();
        let removal = Removal::now(system.caller_id);
        if self.store.delete(&system, id.clone(), &removal).await.optional()?.is_none() {
            return Ok(false);
        }
        self.purge(&system, id).await
    }

    /// Removes what the keepers keep behind `document`, one after the other in their order, the
    /// first that fails ending it.
    ///
    /// It runs as the document is purged, or as it is taken back after its purge went by it
    /// (`keep_made`).
    ///
    /// # Errors
    /// What the keeper that failed reports.
    async fn remove_behind(&self, document: &T) -> StoreResult<()> {
        for keeper in &self.behind {
            keeper.remove_behind(document).await?;
        }
        Ok(())
    }
}

impl<T: Stored + Scoped> Lifecycle<T> {
    /// The same lifecycle, putting a document into its scope only while the holder of the scope is
    /// there (`holders`).
    ///
    /// It asks before a document is made (`require_creatable`), and once it is made or restored.
    #[must_use]
    pub fn guarded(self, holders: &Arc<ScopeHolders>) -> Self {
        let scope_of: fn(&T) -> Scope = |document| document.scoped_name().scope;
        Self { guard: Some(Guard { holders: Arc::clone(holders), scope_of }), ..self }
    }
}

/// The guard of the holder of a scope, as the `Lifecycle` of a kind with a scope holds it.
///
/// It holds the holders of scopes, and where a document of the kind lies. That is read by a
/// function set where the kind is known to have a scope (`Lifecycle::guarded`), so that nothing
/// else of the lifecycle is bound by it.
struct Guard<T> {
    holders: Arc<ScopeHolders>,
    scope_of: fn(&T) -> Scope,
}

#[cfg(test)]
mod tests {
    use super::{Companion, Lifecycle};
    use crate::behind::KeptBehind;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::component::{ComponentBundle, ComponentBundleId};
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::store::{StoreError, StoreResult, Stored};
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::{
        AccessPolicy, ActionType, AllowAllPolicy, Policies, SecurityContext, Verb,
    };
    use caelumora_store::{EntityStore, EntityStores, Persistence};
    use std::mem;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// Records the bundles whose purge reached it; fails while `failing` is set.
    #[derive(Default)]
    struct Kept {
        removed: Mutex<Vec<ComponentBundleId>>,
        failing: AtomicBool,
    }

    #[async_trait]
    impl KeptBehind<ComponentBundle> for Kept {
        async fn remove_behind(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("not now".to_string()));
            }
            self.removed.lock().unwrap().push(bundle.id);
            Ok(())
        }
    }

    /// The lifecycle of bundles in a store of their own, with `kept` behind each, and a bundle
    /// `name` of the system's, stored.
    async fn stored(kept: &Arc<Kept>, name: &str) -> (Lifecycle<ComponentBundle>, ComponentBundle) {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let keeper: Arc<dyn KeptBehind<ComponentBundle>> = Arc::<Kept>::clone(kept);
        let lifecycle = Lifecycle::new(
            &stores.component_bundles,
            Arc::new(()),
            Arc::new(AllowAllPolicy::new()),
        )
        .keeping_behind(vec![keeper]);
        let mut bundle = ComponentBundle::new(
            ScopedName::new(name, Scope::GlobalScope).unwrap(),
            Default::default(),
            SecurityAttributes::systems(),
        );
        lifecycle.create(&SecurityContext::system(), &mut bundle).await.unwrap();
        (lifecycle, bundle)
    }

    /// What is kept behind a document goes as it is discarded, made a moment ago and not to be
    /// kept, as it goes when it is purged.
    #[tokio::test]
    async fn what_is_kept_behind_goes_as_a_document_is_discarded() {
        let kept = Arc::new(Kept::default());
        let (lifecycle, bundle) = stored(&kept, "made").await;

        lifecycle.discard(&bundle).await.expect("discarded");
        assert_eq!(*kept.removed.lock().unwrap(), [bundle.id], "what is kept behind it went");
        let system = SecurityContext::system();
        assert!(lifecycle.store().get_deleted(&system, bundle.id).await.is_err(), "it went too");
    }

    /// A purge whose keeper fails leaves the document deleted, its purge begun, and the next purge
    /// finishes it.
    #[tokio::test]
    async fn a_purge_whose_keeper_fails_stays_begun() {
        let kept = Arc::new(Kept { failing: AtomicBool::new(true), ..Default::default() });
        let (lifecycle, bundle) = stored(&kept, "kept").await;
        let system = SecurityContext::system();
        let removal = Removal::now(ActorId::System);
        assert!(lifecycle.delete(&system, &bundle, &removal).await.unwrap());

        lifecycle.purge(&system, bundle.id).await.expect_err("what is kept cannot be removed");
        let left = lifecycle.store().get_deleted(&system, bundle.id).await;
        let left = left.expect("it stays deleted");
        assert!(left.entity.record().purging(), "its purge begun");
        assert!(kept.removed.lock().unwrap().is_empty(), "nothing removed");

        kept.failing.store(false, Ordering::SeqCst);
        assert!(lifecycle.purge(&system, bundle.id).await.expect("purged the second time"));
        assert_eq!(*kept.removed.lock().unwrap(), [bundle.id]);
        assert!(lifecycle.store().get_deleted(&system, bundle.id).await.is_err(), "gone");
    }

    /// A companion and a keeper that records what it is told, and where the document stood then:
    /// not stored, live, deleted, or gone.
    ///
    /// Its deletion fails while `failing` is set.
    #[derive(Debug)]
    struct Told {
        store: Arc<dyn EntityStore<ComponentBundle>>,
        told: Mutex<Vec<String>>,
        failing: AtomicBool,
    }

    impl Told {
        async fn tell(&self, what: &str, bundle: &ComponentBundle) {
            let system = SecurityContext::system();
            let stood = if self.store.get(&system, bundle.id).await.is_ok() {
                "live"
            } else if self.store.get_deleted(&system, bundle.id).await.is_ok() {
                "deleted"
            } else {
                "gone"
            };
            self.told.lock().unwrap().push(format!("{what}, it {stood}"));
        }

        fn taken(&self) -> Vec<String> {
            mem::take(&mut *self.told.lock().unwrap())
        }
    }

    #[async_trait]
    impl Companion<ComponentBundle> for Told {
        async fn make(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            self.tell("made", bundle).await;
            Ok(())
        }
        async fn delete(&self, bundle: &ComponentBundle, _: &Removal) -> StoreResult<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("not now".to_string()));
            }
            self.tell("deleted", bundle).await;
            Ok(())
        }
        async fn restore(&self, bundle: &ComponentBundle, _: &Removal) -> StoreResult<()> {
            self.tell("restored", bundle).await;
            Ok(())
        }
        async fn purge(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            self.tell("purged", bundle).await;
            Ok(())
        }
    }

    #[async_trait]
    impl KeptBehind<ComponentBundle> for Told {
        async fn remove_behind(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            self.tell("removed behind", bundle).await;
            Ok(())
        }
    }

    /// Refuses making anything; permits everything else.
    #[derive(Debug)]
    struct RefusingToMake;

    #[async_trait]
    impl AccessPolicy for RefusingToMake {
        async fn check(&self, _: &SecurityContext, action: ActionType<'_>) -> bool {
            !matches!(action, ActionType::Entity { verb: Verb::Create, .. })
        }
    }

    /// The lifecycle of bundles in a store of their own, asked by `policy`, with a `Told` as its
    /// companion and its keeper.
    fn lifecycle(policy: Arc<dyn AccessPolicy>) -> (Lifecycle<ComponentBundle>, Arc<Told>) {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let store = Arc::clone(&stores.component_bundles);
        let told =
            Arc::new(Told { store, told: Mutex::new(Vec::new()), failing: AtomicBool::new(false) });
        let companion: Arc<dyn Companion<ComponentBundle>> = Arc::<Told>::clone(&told);
        let keeper: Arc<dyn KeptBehind<ComponentBundle>> = Arc::<Told>::clone(&told);
        let lifecycle = Lifecycle::new(&stores.component_bundles, Arc::new(()), policy)
            .keeping_behind(vec![keeper])
            .with_companion(companion);
        (lifecycle, told)
    }

    /// A bundle `name` of `owner`'s.
    fn bundle(name: &str, owner: ActorId) -> ComponentBundle {
        ComponentBundle::new(
            ScopedName::new(name, Scope::GlobalScope).unwrap(),
            Default::default(),
            SecurityAttributes::owned_by(owner),
        )
    }

    /// A companion is made and restored before the document, deleted at once after its mark, and
    /// purged after what lies behind it, before the document goes.
    #[tokio::test]
    async fn a_companion_goes_in_the_one_order() {
        let (lifecycle, told) = lifecycle(Arc::new(AllowAllPolicy::new()));
        let system = SecurityContext::system();
        let mut made = bundle("made", ActorId::System);

        lifecycle.create(&system, &mut made).await.unwrap();
        assert_eq!(told.taken(), ["made, it gone"], "made before it is stored");
        let mark = Removal::now(ActorId::System);
        assert!(lifecycle.delete(&system, &made, &mark).await.unwrap());
        assert_eq!(told.taken(), ["deleted, it deleted"], "deleted once it is marked");
        lifecycle.restore(&system, made.id).await.unwrap();
        assert_eq!(told.taken(), ["restored, it deleted"], "restored before its mark goes");
        lifecycle.delete(&system, &made, &mark).await.unwrap();
        assert!(lifecycle.purge(&system, made.id).await.unwrap());
        let purged = ["deleted, it deleted", "removed behind, it deleted", "purged, it deleted"];
        assert_eq!(told.taken(), purged, "after what lies behind it, before it goes");
    }

    /// Nothing of a companion is made for whoever may not make the document: asked ahead.
    #[tokio::test]
    async fn no_companion_is_made_for_who_may_not_make_the_document() {
        let (lifecycle, told) = lifecycle(Arc::new(RefusingToMake));
        let owner = ActorId::User(UserId::new());
        let hers = SecurityContext::new(owner);
        let mut refused = bundle("refused", owner);

        let made = lifecycle.create(&hers, &mut refused).await;
        assert!(matches!(made, Err(StoreError::PermissionDenied(_))), "{made:?}");
        assert!(told.taken().is_empty(), "nothing made of its companion");
    }

    /// A document that cannot be stored takes back what was made of its companion, marked deleted,
    /// then purged; a companion that cannot go keeps the document, its mark taken away again.
    #[tokio::test]
    async fn a_document_and_its_companion_go_all_or_none() {
        let (lifecycle, told) = lifecycle(Arc::new(AllowAllPolicy::new()));
        let system = SecurityContext::system();
        let mut first = bundle("taken", ActorId::System);
        lifecycle.create(&system, &mut first).await.unwrap();
        told.taken();

        let mut second = bundle("taken", ActorId::System);
        let made = lifecycle.create(&system, &mut second).await;
        assert!(matches!(made, Err(StoreError::NameTaken { .. })), "{made:?}");
        let taken_back = ["made, it gone", "deleted, it gone", "purged, it gone"];
        assert_eq!(told.taken(), taken_back, "its companion taken back");

        told.failing.store(true, Ordering::SeqCst);
        let deleted = lifecycle.delete(&system, &first, &Removal::now(ActorId::System)).await;
        assert!(deleted.is_err(), "its companion cannot go");
        assert!(lifecycle.store().get(&system, first.id()).await.is_ok(), "it is kept");
    }
}
