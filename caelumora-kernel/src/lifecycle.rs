//! `Lifecycle`: the documents of one kind made, marked deleted, their mark taken away and purged -
//! the lifecycle of a kind as its manager carries it out, each change but a purge announced as it
//! is stored (issue 593), what is kept behind a document removed with it, and, where it is guarded,
//! a document put into a scope only while the holder of the scope is there (issue 639).
//!
//! The guard of the holder (issue 458) asks before anything is written (`require_creatable`,
//! `require_holder`) and once it is (`keep_made`, and as a document is restored): a holder is
//! marked deleted before its scope is gone through, so that who asks afterwards is refused, and
//! what was written meanwhile is taken back - made, purged with what is kept behind it; restored,
//! marked deleted again with the mark it carried.

use crate::behind::KeptBehind;
use crate::scoped::ScopeHolders;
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

/// The lifecycle of the documents of one kind, as its manager carries it out - a manager of the
/// kernel's or of a plugin's: each made, marked deleted, its mark taken away or purged in the
/// store, which asks whether the caller may, and each but a purge announced as it is stored, so
/// that whoever makes a change announces it, an undo as much as the change it undoes (issue 593).
/// What its keepers keep behind a document goes as the document is purged or discarded, and, where
/// it is guarded (`guarded`), a document is put into a scope only while the holder of the scope is
/// there (issue 639).
pub struct Lifecycle<T: Stored> {
    store: Arc<dyn EntityStore<T>>,
    events: Arc<dyn EventPublisher>,
    /// Asked what a caller may make before anything else is read (`require_creatable`).
    policy: Arc<dyn AccessPolicy>,
    /// What is kept behind a document, removed in this order before the document is purged.
    behind: Vec<Arc<dyn KeptBehind<T>>>,
    /// The holders of scopes, and where a document of the kind lies: for a kind with a scope
    /// (`guarded`).
    guard: Option<Guard<T>>,
}

impl<T: Stored> fmt::Debug for Lifecycle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lifecycle").field("kind", &T::KIND).finish_non_exhaustive()
    }
}

impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, asked by `policy` and announced through
    /// `events`, with nothing kept behind them and no holder to guard.
    pub(crate) fn new(
        store: &Arc<dyn EntityStore<T>>,
        events: Arc<dyn EventPublisher>,
        policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self { store: Arc::clone(store), events, policy, behind: Vec::new(), guard: None }
    }

    /// The same lifecycle, removing what `behind` keep behind a document - in their order - as it
    /// is purged or discarded.
    #[must_use]
    pub(crate) fn keeping_behind(self, behind: Vec<Arc<dyn KeptBehind<T>>>) -> Self {
        Self { behind, ..self }
    }

    /// The store of the kind, for what is read and changed of it apart from its lifecycle.
    pub fn store(&self) -> &dyn EntityStore<T> {
        self.store.as_ref()
    }

    /// Requires that `ctx` may make `document`: `Create…` of its kind with its attributes, then
    /// the holder of its scope there and readable to them (`require_holder`) - for a manager that
    /// asks it before anything else is read (issue 312); `create` and the store ask again.
    ///
    /// # Errors
    /// `StoreError::PermissionDenied` if they may not make it; as `require_holder`.
    pub async fn require_creatable(&self, ctx: &SecurityContext, document: &T) -> StoreResult<()> {
        let creating = ActionType::create(T::KIND, document.security_attributes());
        self.policy.require(ctx, creating, StoreError::PermissionDenied).await?;
        match &self.guard {
            Some(guard) => guard.holders.require(ctx, &(guard.scope_of)(document)).await,
            None => Ok(()),
        }
    }

    /// Requires that the holder of `scope` - a session, a channel, a project - is there and `ctx`
    /// may read it, as something is put there (`ScopeHolders::require`): for a document of the kind
    /// to be made, or a part of one added; nothing for a kind without a scope.
    ///
    /// # Errors
    /// `StoreError::NotFound` for a holder `ctx` may not read or that is deleted.
    pub async fn require_holder(&self, ctx: &SecurityContext, scope: &Scope) -> StoreResult<()> {
        match &self.guard {
            Some(guard) => guard.holders.require(ctx, scope).await,
            None => Ok(()),
        }
    }

    /// Stores `document` as new on behalf of `ctx` (`Create…`, asked by the store), then announces
    /// it created, and keeps it only while the holder of its scope is there (`keep_made`).
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` and `NameTaken` among it; as
    /// `keep_made`.
    pub async fn create(&self, ctx: &SecurityContext, document: &mut T) -> StoreResult<()> {
        self.store.create(ctx, document).await?;
        self.events.announce(GlobalEvent::created::<T>(&document.address()), document);
        self.keep_made(document).await
    }

    /// Keeps `document`, stored a moment ago, if the holder of its scope is still there - asked in
    /// the kernel's name -; takes it back otherwise: made after the holder's deletion went through
    /// the scope, it would be left behind. Taken back as a holder's purge takes it: marked deleted,
    /// announced so as it was announced made, then purged with what is kept behind it, so that if
    /// removing fails, it stays deleted and goes with the holder's purge; purged meanwhile
    /// with the holder, what is kept behind it is removed alone. For `create`, and for a maker
    /// that stores and announces a new document itself (the artifacts', whose making is announced
    /// to the readers of its first version).
    ///
    /// # Errors
    /// `StoreError::NotFound` for the holder if it went, or whatever taking back reports.
    pub async fn keep_made(&self, document: &T) -> StoreResult<()> {
        let Some(guard) = &self.guard else { return Ok(()) };
        let Err(gone) = guard.holders.still_there(&(guard.scope_of)(document)).await else {
            return Ok(());
        };
        info!(kind = %T::KIND, id = %document.id(), "Taken back: what holds its scope went while it was made");
        let system = SecurityContext::system();
        self.delete(&system, document, &Removal::now(ActorId::System)).await?;
        if !self.purge(&system, document.id()).await? {
            self.remove_behind(document).await?;
        }
        Err(gone)
    }

    /// Marks `document` deleted with `removal` on behalf of `ctx` (`Delete…`, asked by the store),
    /// then announces it deleted, as it was; `false` if the store finds nothing to mark.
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
        Ok(true)
    }

    /// Takes the mark of the deleted document `id` away on behalf of `ctx` (`Restore`, asked by
    /// the store), then announces it restored; answers it as stored. A document of a kind with a
    /// scope is kept only if the holder of its scope is still there: otherwise it is marked deleted
    /// again with the mark it carried, announced so - read in the kernel's name before, since the
    /// mark is the kernel's to give back.
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::NotFound` for no such deleted document - or one
    /// `ctx` may not see, or whose purge is begun (issue 492) - among it; `StoreError::NotFound`
    /// for it, too, if the holder of its scope went - what it restores is what it needs
    /// (CODING-GUIDELINES, *A module's manager*).
    pub async fn restore(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T> {
        let Some(guard) = &self.guard else {
            let document = self.store.restore(ctx, id).await?;
            self.events.announce(GlobalEvent::restored::<T>(&document.address()), &document);
            return Ok(document);
        };
        let system = SecurityContext::system();
        let Deleted { removal, .. } = self.store.get_deleted(&system, id.clone()).await?;
        let document = self.store.restore(ctx, id).await?;
        self.events.announce(GlobalEvent::restored::<T>(&document.address()), &document);
        if guard.holders.still_there(&(guard.scope_of)(&document)).await.is_ok() {
            return Ok(document);
        }
        info!(kind = %T::KIND, id = %document.id(), "Stays deleted: what holds its scope went while it was restored");
        // Announced deleted again, as it was announced restored.
        self.delete(&system, &document, &removal).await?;
        Err(StoreError::NotFound { entity: T::KIND.name(), id: document.id().to_string() })
    }

    /// Takes `document`, made a moment ago and not to be kept, back in the kernel's name: marked
    /// deleted and announced so, as its making was announced, then purged for good with what is
    /// kept behind it (`purge_for_good`) - as what made it fails afterwards.
    ///
    /// # Errors
    /// Whatever a keeper or the store reports; the document stays deleted then, its purge begun.
    pub(crate) async fn discard(&self, document: &T) -> StoreResult<()> {
        let system = SecurityContext::system();
        self.delete(&system, document, &Removal::now(system.caller_id)).await?;
        self.purge_for_good(document.id()).await?;
        Ok(())
    }

    /// Removes the deleted document `id` for good on behalf of `ctx`, in the order of every purge
    /// of what has something behind it (`EntityStore::purge_behind`): its purge begun (`Purge`,
    /// asked by the store), then what is kept behind it (`remove_behind`), then the document.
    /// Announces nothing, as no purge does. `false` if there was nothing deleted the caller could
    /// see.
    ///
    /// # Errors
    /// What a keeper fails with, or whatever the store reports; the document stays deleted, its
    /// purge begun, for the next purge to finish (issue 496).
    pub async fn purge(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<bool> {
        self.store.purge_behind(ctx, id, async |document| self.remove_behind(document).await).await
    }

    /// Removes the deleted document `id` for good on behalf of `ctx`, as `purge` does, with what
    /// `besides` removes after what is kept behind it: for a procedure whose kind has more behind
    /// a document than its keepers - a session's channels and its scope, a project's sessions.
    ///
    /// # Errors
    /// As `purge`, and what `besides` fails with.
    pub(crate) async fn purge_with<E: From<StoreError>>(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        besides: impl AsyncFnOnce(&T) -> Result<(), E>,
    ) -> Result<bool, E> {
        let removing = async |document: &T| {
            self.remove_behind(document).await?;
            besides(document).await
        };
        self.store.purge_behind(ctx, id, removing).await
    }

    /// Removes `id` for good in the kernel's name, with what is kept behind it, marked deleted
    /// first if it is not, since only what was deleted is purged (issue 164): for what goes with
    /// something purged - a plugin's document with what it belongs to, a session's channel -, or
    /// was made for something whose making failed. Announces nothing. `false` if there is none.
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
    /// first that fails ending it: as it is purged, or as it was taken back after its purge went
    /// by it (`keep_made`).
    ///
    /// # Errors
    /// What the keeper that failed reports.
    pub(crate) async fn remove_behind(&self, document: &T) -> StoreResult<()> {
        for keeper in &self.behind {
            keeper.remove_behind(document).await?;
        }
        Ok(())
    }
}

impl<T: Stored + Scoped> Lifecycle<T> {
    /// The same lifecycle, putting a document into its scope only while the holder of the scope
    /// is there (`holders`, issue 458): asked before it is made (`require_creatable`), and once it
    /// is made or restored.
    #[must_use]
    pub(crate) fn guarded(self, holders: &Arc<ScopeHolders>) -> Self {
        let scope_of: fn(&T) -> Scope = |document| document.scoped_name().scope;
        Self { guard: Some(Guard { holders: Arc::clone(holders), scope_of }), ..self }
    }
}

/// The guard of the holder of a scope, as the `Lifecycle` of a kind with a scope holds it: the
/// holders of scopes, and where a document of the kind lies - read by a function set where the
/// kind is known to have a scope (`Lifecycle::guarded`), so that nothing else of the lifecycle is
/// bound by it.
struct Guard<T> {
    holders: Arc<ScopeHolders>,
    scope_of: fn(&T) -> Scope,
}

#[cfg(test)]
mod tests {
    use super::Lifecycle;
    use crate::behind::KeptBehind;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::component::{ComponentBundle, ComponentBundleId};
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::store::{StoreError, StoreResult, Stored};
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::{AllowAllPolicy, Policies, SecurityContext};
    use caelumora_store::{EntityStores, Persistence};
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

    /// Issue 639: what is kept behind a document goes as it is discarded, made a moment ago and
    /// not to be kept, as it goes when it is purged.
    #[tokio::test]
    async fn what_is_kept_behind_goes_as_a_document_is_discarded() {
        let kept = Arc::new(Kept::default());
        let (lifecycle, bundle) = stored(&kept, "made").await;

        lifecycle.discard(&bundle).await.expect("discarded");
        assert_eq!(*kept.removed.lock().unwrap(), [bundle.id], "what is kept behind it went");
        let system = SecurityContext::system();
        assert!(lifecycle.store().get_deleted(&system, bundle.id).await.is_err(), "it went too");
    }

    /// Issues 496, 639: a purge whose keeper fails leaves the document deleted, its purge begun,
    /// and the next purge finishes it.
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
}
