//! `Lifecycle`: the documents of one kind made, marked deleted, their mark taken away and purged -
//! the lifecycle of a kind as its manager carries it out, each change but a purge announced as it
//! is stored (issue 593), and what is kept behind a document removed with it (issue 639).

use crate::behind::KeptBehind;
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::removal::Removal;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::fmt;
use std::ops::AsyncFnOnce;
use std::sync::Arc;

/// The lifecycle of the documents of one kind, as its manager carries it out - a manager of the
/// kernel's or of a plugin's: each made, marked deleted, its mark taken away or purged in the
/// store, which asks whether the caller may, and each but a purge announced as it is stored, so
/// that whoever makes a change announces it, an undo as much as the change it undoes (issue 593).
/// What its keepers keep behind a document goes as the document is purged or discarded (issue 639).
pub struct Lifecycle<T: Stored> {
    store: Arc<dyn EntityStore<T>>,
    events: Arc<dyn EventPublisher>,
    /// What is kept behind a document, removed in this order before the document is purged.
    behind: Vec<Arc<dyn KeptBehind<T>>>,
}

impl<T: Stored> fmt::Debug for Lifecycle<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lifecycle").field("kind", &T::KIND).finish_non_exhaustive()
    }
}

impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in `store`, announced through `events`, with nothing kept
    /// behind them.
    pub fn new(store: &Arc<dyn EntityStore<T>>, events: Arc<dyn EventPublisher>) -> Self {
        Self { store: Arc::clone(store), events, behind: Vec::new() }
    }

    /// The same lifecycle, removing what `behind` keep behind a document - in their order - as it
    /// is purged or discarded.
    #[must_use]
    pub fn keeping_behind(self, behind: Vec<Arc<dyn KeptBehind<T>>>) -> Self {
        Self { behind, ..self }
    }

    /// The store of the kind, for what is read and changed of it apart from its lifecycle.
    pub fn store(&self) -> &dyn EntityStore<T> {
        self.store.as_ref()
    }

    /// Stores `document` as new on behalf of `ctx` (`Create…`, asked by the store), then announces
    /// it created.
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` and `NameTaken` among it.
    pub async fn create(&self, ctx: &SecurityContext, document: &mut T) -> StoreResult<()> {
        self.store.create(ctx, document).await?;
        self.events.announce(GlobalEvent::created::<T>(&document.address()), document);
        Ok(())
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
    /// the store), then announces it restored; answers it as stored.
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::NotFound` for no such deleted document among it.
    pub(crate) async fn restore(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T> {
        let document = self.store.restore(ctx, id).await?;
        self.events.announce(GlobalEvent::restored::<T>(&document.address()), &document);
        Ok(document)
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
    /// by it (`ScopeHolders::keep_made`).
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
    use caelumora_security::{Policies, SecurityContext};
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
        let lifecycle =
            Lifecycle::new(&stores.component_bundles, Arc::new(())).keeping_behind(vec![keeper]);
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
