//! `Lifecycle`: the lifecycle of one kind of document as its manager carries it out.
//!
//! A document is made, marked deleted, its mark taken away, and purged. Each change but a purge is
//! announced as it is stored. What goes with a document goes with it:
//!
//! - its dependent parts, all or none (`DependentPart`);
//! - its dependents, which follow its deletion and restoring and are purged with it
//!   (`Dependent`);
//! - where the kind is guarded, the document is put into a scope only while the holder of the
//!   scope is there.
//!
//! A part is made and restored before the document, asked ahead whether the caller may, deleted at
//! once after the document's mark, and purged after the document's dependents. Each step that fails
//! takes back what was done of it (`all_or_nothing`). A part that keeps in step with its document
//! follows every change of it as well, by the documents the lifecycle makes
//! (`DependentPart::follow`, `Lifecycle::live`), such as the group of the participants of a
//! session.
//!
//! The guard of the holder asks before anything is written (`require_creatable`) and once it is
//! written (`keep_made`, as a document is made and as it is restored). A holder is marked deleted
//! before its scope is gone through, so that whoever asks afterwards is refused. What was written
//! meanwhile is taken back: what was made is purged with its dependents, and what was restored is
//! marked deleted again with the mark it carried.

use crate::compensation::all_or_nothing;
use crate::dependent::Dependent;
use crate::document::{LiveDocument, NamedGroups, StoredDocument};
use crate::scoped::ScopeHolders;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Scope, Scoped};
use caelumora_domain::security::SecuredMut;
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
/// makes a change announces it, an undo as much as the change it undoes. Its dependent parts go and
/// come back with a document. Its dependents follow each deletion and restoring before it is
/// announced, and are purged as the document is purged or discarded.
/// Where the kind is guarded (`guarded`), a document is put into a scope only while the holder of
/// the scope is there. A controller's document is made by it, live or as stored (`live`,
/// `stored`), so that its changes are stored, asked and announced as the lifecycle's are.
pub struct Lifecycle<T: Stored> {
    store: Arc<dyn EntityStore<T>>,
    events: Arc<dyn EventPublisher>,
    /// Asked what a caller may make before anything else is read (`require_creatable`), and by its
    /// controllers' documents ahead of the store (`live`, `stored`).
    policy: Arc<dyn AccessPolicy>,
    /// The dependents of each document, which follow its deletion and restoring, and are purged in
    /// this order before the document is purged.
    dependents: Vec<Arc<dyn Dependent<T>>>,
    /// The holders of scopes, and where a document of the kind lies, for a kind with a scope
    /// (`guarded`).
    guard: Option<Guard<T>>,
    /// What goes and comes back with a document, in this order (`with_part`).
    parts: Vec<Arc<dyn DependentPart<T>>>,
}

/// A part that goes and comes back with each document of a kind, in the kernel's name, all or none.
///
/// It is implemented by the owner of what goes with the document, such as the group of the
/// participants of a session. It is made and restored before the document, so that whoever reads
/// the document by its group hears it made or restored. It is deleted at once after the document's
/// mark, and purged after the document's dependents. One that keeps in step with its document
/// follows every change of it, by the `Writing` of a document its lifecycle made (`follow`).
#[async_trait]
pub trait DependentPart<T: Stored>: Send + Sync + fmt::Debug {
    /// Makes the part of `document`, before it is stored.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn make(&self, document: &T) -> StoreResult<()>;

    /// Marks the part of `document` deleted with `removal`, at once after it is marked.
    ///
    /// # Errors
    /// Whatever the store reports; nothing of the part is deleted then.
    async fn delete(&self, document: &T, removal: &Removal) -> StoreResult<()>;

    /// Restores the part of `document` that carries `removal`, before its mark is taken away.
    ///
    /// # Errors
    /// Whatever the store reports; nothing of the part is restored then.
    async fn restore(&self, document: &T, removal: &Removal) -> StoreResult<()>;

    /// Removes the part of `document` for good, after the document's dependents.
    ///
    /// It is called as the document is purged or discarded, or as its making is taken back. Nothing
    /// there is no error.
    ///
    /// # Errors
    /// Whatever the store reports.
    async fn purge(&self, document: &T) -> StoreResult<()>;

    /// Keeps the part of `document` in step with a change of it, once the change is stored and
    /// before it is announced.
    ///
    /// `had` is the document as the change began. Every document its lifecycle makes has it follow
    /// every change (`Lifecycle::live`, `stored`). It does nothing where the change did not touch
    /// what it follows, and nothing by default.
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
    /// `events`, with no dependents and no holder to guard.
    pub fn new(
        store: &Arc<dyn EntityStore<T>>,
        events: Arc<dyn EventPublisher>,
        policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self {
            store: Arc::clone(store),
            events,
            policy,
            dependents: Vec::new(),
            guard: None,
            parts: Vec::new(),
        }
    }

    /// The same lifecycle, making, deleting, restoring and purging `part` with each document, after
    /// the parts it has; every document it makes (`live`, `stored`) has `part` follow each change.
    #[must_use]
    pub fn with_part(mut self, part: Arc<dyn DependentPart<T>>) -> Self {
        self.parts.push(part);
        self
    }

    /// The same lifecycle, having `dependents` follow each document's deletion and restoring, and
    /// purging them with it, in their order, as it is purged or discarded, after the dependents it
    /// has.
    #[must_use]
    pub fn with_dependents(mut self, dependents: Vec<Arc<dyn Dependent<T>>>) -> Self {
        self.dependents.extend(dependents);
        self
    }

    /// The scopes the parts of `document` hold, whose content goes with it
    /// (`DependentPart::holds`).
    ///
    /// The cascade of a holder goes through them beside the scope it holds itself.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub async fn parts_hold(&self, document: &T) -> StoreResult<Vec<Scope>> {
        let mut scopes = Vec::new();
        for part in &self.parts {
            scopes.extend(part.holds(document).await?);
        }
        Ok(scopes)
    }

    /// The store of the kind, for what is read and changed of it apart from its lifecycle.
    pub fn store(&self) -> &Arc<dyn EntityStore<T>> {
        &self.store
    }

    /// `document`, live: written to the kind's store, a change asked of the lifecycle's policy
    /// ahead of the store, followed by its parts and announced through its events. `groups` tells
    /// of the groups its access lists name.
    pub fn live(&self, document: T, groups: Arc<dyn NamedGroups>) -> LiveDocument<T>
    where
        T: SecuredMut,
    {
        let store = Arc::clone(&self.store);
        let policy = Arc::clone(&self.policy);
        let events = Arc::clone(&self.events);
        LiveDocument::new(document, store, groups, policy, events, self.parts.clone())
    }

    /// `document` as stored: written to the kind's store, each change begun from it as stored,
    /// asked of the lifecycle's policy ahead of the store, followed by its parts and announced
    /// through its events. `groups` tells of the groups its access lists name.
    pub fn stored(&self, document: &T, groups: Arc<dyn NamedGroups>) -> StoredDocument<T>
    where
        T: SecuredMut,
    {
        let store = Arc::clone(&self.store);
        let policy = Arc::clone(&self.policy);
        let events = Arc::clone(&self.events);
        StoredDocument::new(document, store, groups, policy, events, self.parts.clone())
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

    /// Stores `document` as new on behalf of `ctx` (`Create…`, asked by the store), with its parts
    /// made before it, all or none.
    ///
    /// Where it has parts, it is asked ahead (`require_creatable`) and validated ahead
    /// (`Stored::validate`, its attributes), so that nothing is made for whoever may not make it or
    /// for what may not be stored. If it cannot be stored still, as when its name was taken
    /// meanwhile, what was made of its parts is taken back: marked deleted, announced so, and
    /// purged. Then the document is announced created, and kept only while the holder of its scope
    /// is there (`keep_made`).
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` and `NameTaken` among it; as
    /// `require_creatable` where it has parts; as `keep_made`.
    pub async fn create(&self, ctx: &SecurityContext, document: &mut T) -> StoreResult<()> {
        if !self.parts.is_empty() {
            self.require_creatable(ctx, document).await?;
            // What the store would refuse as invalid makes no part either.
            let attributes = document.security_attributes().validate();
            attributes.and_then(|()| document.validate()).map_err(StoreError::Validation)?;
        }
        all_or_nothing("making a document with its parts", async |log| {
            for part in &self.parts {
                part.make(document).await?;
                let (part, made) = (Arc::clone(part), document.clone());
                log.record("making a part", async move {
                    part.delete(&made, &Removal::now(ActorId::System)).await?;
                    Ok(part.purge(&made).await?)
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
    /// made, then purged with its dependents. If purging fails, it stays deleted and goes with the
    /// holder's purge. If it was purged meanwhile with the holder, its dependents are purged alone.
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
            self.purge_dependents(document).await?;
        }
        Err(gone)
    }

    /// Marks `document` deleted with `removal` on behalf of `ctx` (`Delete…`, asked by the store),
    /// then announces it deleted, as it was, and marks its parts deleted with the same mark, in the
    /// kernel's name.
    ///
    /// The event carries the document as it was handed in, before its mark. It is all or none: if a
    /// part cannot go, those that went are restored and its mark is taken away again, announced so.
    /// `false` if the store finds nothing to mark.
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
        Self::follow_removal(&self.dependents, &document.id()).await;
        self.events.announce(GlobalEvent::deleted::<T>(&document.address()), document);
        if self.parts.is_empty() {
            return Ok(true);
        }
        all_or_nothing("deleting a document with its parts", async |log| {
            let (store, events) = (Arc::clone(&self.store), Arc::clone(&self.events));
            let dependents = self.dependents.clone();
            let id = document.id();
            log.record("marking a document deleted", async move {
                let restored = store.restore(&SecurityContext::system(), id).await?;
                Self::follow_removal(&dependents, &restored.id()).await;
                events.announce(GlobalEvent::restored::<T>(&restored.address()), &restored);
                Ok(())
            });
            for part in &self.parts {
                part.delete(document, removal).await?;
                let (part, deleted) = (Arc::clone(part), document.clone());
                let removal = removal.clone();
                log.record("deleting a part", async move {
                    Ok(part.restore(&deleted, &removal).await?)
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
    /// Where it has parts, it is asked ahead whether `ctx` may see (`deleted`) and restore it,
    /// and those that carry its mark come back first, in the kernel's name, all or none. If the
    /// document cannot come back, its parts are deleted again with its mark.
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
    /// - `StoreError::PermissionDenied`, where it has parts, before anything is restored if
    ///   `ctx` may see but not restore it;
    /// - `StoreError::NotFound` for the document, too, if the holder of its scope went, since what
    ///   it restores is what it needs (CODING-GUIDELINES, *A module's manager*).
    pub async fn restore(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T> {
        let deleted = match (self.parts.is_empty(), &self.guard) {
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
    /// `deleted` is needed where it has parts or is guarded. Where it has parts, it is asked ahead
    /// whether `ctx` may restore it (`Restore`), so that its parts come back for nobody else; the
    /// store asks again.
    ///
    /// # Errors
    /// As `restore`.
    async fn restore_as_read(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        deleted: Option<Deleted<T>>,
    ) -> StoreResult<T> {
        if let (false, Some(Deleted { entity, .. })) = (self.parts.is_empty(), &deleted) {
            let restoring = ActionType::restore(T::KIND, entity.security_attributes());
            self.policy.require(ctx, restoring, StoreError::PermissionDenied).await?;
        }
        let document = all_or_nothing("restoring a document with its parts", async |log| {
            if let Some(Deleted { entity, removal }) = &deleted {
                for part in &self.parts {
                    part.restore(entity, removal).await?;
                    let (part, restored) = (Arc::clone(part), entity.clone());
                    let removal = removal.clone();
                    log.record("restoring a part", async move {
                        Ok(part.delete(&restored, &removal).await?)
                    });
                }
            }
            self.store.restore(ctx, id).await
        })
        .await?;
        Self::follow_removal(&self.dependents, &document.id()).await;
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
        let refused =
            StoreError::NotFound { entity: T::KIND.name(), id: document.id().to_string() };
        // Announced deleted again, as it was announced restored.
        self.delete(&SecurityContext::system(), &document, removal).await?;
        Err(refused)
    }

    /// Takes `document`, made a moment ago and not to be kept, back in the kernel's name.
    ///
    /// It is marked deleted with its parts and announced so, as its making was announced, then
    /// purged for good with its dependents and its parts (`purge_for_good`).
    ///
    /// # Errors
    /// Whatever a dependent or the store reports; the document stays deleted then, its purge begun.
    pub async fn discard(&self, document: &T) -> StoreResult<()> {
        let system = SecurityContext::system();
        self.delete(&system, document, &Removal::now(system.caller_id)).await?;
        self.purge_for_good(document.id()).await?;
        Ok(())
    }

    /// Removes the deleted document `id` for good on behalf of `ctx`.
    ///
    /// The order is that of every purge of an entity with dependents (`EntityStore::purge_with`):
    ///
    /// 1. its purge begun (`Purge`, asked by the store);
    /// 2. its dependents (`purge_dependents`);
    /// 3. its parts;
    /// 4. the document.
    ///
    /// It announces nothing, as no purge does. `false` if there was nothing deleted the caller
    /// could see.
    ///
    /// # Errors
    /// What a dependent fails with, or whatever the store reports. The document stays deleted, its
    /// purge begun, for the next purge to finish.
    pub async fn purge(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<bool> {
        self.purge_with(ctx, id, async |_| Ok::<_, StoreError>(())).await
    }

    /// Removes the deleted document `id` for good on behalf of `ctx`, as `purge` does, with what
    /// `besides` removes.
    ///
    /// `besides` runs once the purge has begun, after the document's dependents are purged and
    /// before its parts are. If it fails, the purge ends there, and the document stays deleted with
    /// its purge begun. It removes what else goes with the document, such as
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
            self.purge_dependents(document).await?;
            besides(document).await?;
            for part in &self.parts {
                part.purge(document).await?;
            }
            Ok(())
        };
        self.store.purge_with(ctx, id, removing).await
    }

    /// Removes `id` for good in the kernel's name, with its dependents and its parts, whether it
    /// was deleted or not.
    ///
    /// It marks the document deleted first if it is not, since only what was deleted is purged,
    /// followed by its dependents; its parts are not marked. It announces nothing. `false` if there
    /// is none.
    ///
    /// # Errors
    /// What a dependent fails with, or whatever else the store reports; the document stays deleted
    /// then, its purge begun.
    pub async fn purge_for_good(&self, id: T::Id) -> StoreResult<bool> {
        let system = SecurityContext::system();
        let removal = Removal::now(system.caller_id);
        if self.store.delete(&system, id.clone(), &removal).await.optional()?.is_none() {
            return Ok(false);
        }
        Self::follow_removal(&self.dependents, &id).await;
        self.purge(&system, id).await
    }

    /// Purges the dependents of `document`, one after the other in their order, the first that
    /// fails ending it.
    ///
    /// It runs as the document is purged, or as it is taken back after its purge went by it
    /// (`keep_made`).
    ///
    /// # Errors
    /// What the dependent that failed reports.
    async fn purge_dependents(&self, document: &T) -> StoreResult<()> {
        for dependent in &self.dependents {
            dependent.purge(document).await?;
        }
        Ok(())
    }

    /// Has each of `dependents` follow that document `id` was marked deleted or its mark taken
    /// away, as stored, before it is announced (`Dependent::follow_removal`).
    async fn follow_removal(dependents: &[Arc<dyn Dependent<T>>], id: &T::Id) {
        for dependent in dependents {
            dependent.follow_removal(id).await;
        }
    }
}

impl<T: Stored + Scoped> Lifecycle<T> {
    /// The same lifecycle, putting a document into its scope only while the holder of the scope is
    /// there (`holders`).
    ///
    /// It asks before a document is made (`require_creatable`), and once it is made or restored.
    #[must_use]
    pub fn guarded(self, holders: &Arc<dyn ScopeHolders>) -> Self {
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
    holders: Arc<dyn ScopeHolders>,
    scope_of: fn(&T) -> Scope,
}

#[cfg(test)]
mod tests {
    use super::{DependentPart, Lifecycle};
    use crate::dependent::Dependent;
    use crate::testing::Announced;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::component::testing::make_bundle;
    use caelumora_domain::component::{ComponentBundle, ComponentBundleId};
    use caelumora_domain::event::EventPublisher;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::store::{StoreError, StoreResult, Stored};
    use caelumora_domain::user::UserId;
    use caelumora_security::{
        AccessPolicy, ActionType, AllowAllPolicy, Policies, SecurityContext, Verb,
    };
    use caelumora_store::{EntityStore, EntityStores, Persistence};
    use std::mem;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// Records the bundles whose purge reached it; fails while `failing` is set.
    #[derive(Default)]
    struct Recorder {
        purged: Mutex<Vec<ComponentBundleId>>,
        failing: AtomicBool,
    }

    #[async_trait]
    impl Dependent<ComponentBundle> for Recorder {
        async fn purge(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("not now".to_string()));
            }
            self.purged.lock().unwrap().push(bundle.id);
            Ok(())
        }
    }

    /// A dependent that records, as it follows a deletion or a restoring, whether the document is
    /// there as stored and how many announcements were made by then.
    struct Following {
        store: Arc<dyn EntityStore<ComponentBundle>>,
        announced: Arc<Announced>,
        seen: Mutex<Vec<(bool, usize)>>,
    }

    #[async_trait]
    impl Dependent<ComponentBundle> for Following {
        async fn purge(&self, _bundle: &ComponentBundle) -> StoreResult<()> {
            Ok(())
        }

        async fn follow_removal(&self, bundle: &ComponentBundleId) {
            let there = self.store.get(&SecurityContext::system(), *bundle).await.is_ok();
            self.seen.lock().unwrap().push((there, self.announced.taken().len()));
        }
    }

    /// Each deletion and restoring is followed by the dependents once it is stored, and before it
    /// is announced.
    #[tokio::test]
    async fn dependents_follow_a_deletion_and_a_restoring_before_it_is_announced() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let announced = Arc::new(Announced::default());
        let following = Arc::new(Following {
            store: Arc::clone(&stores.component_bundles),
            announced: Arc::clone(&announced),
            seen: Mutex::default(),
        });
        let dependent: Arc<dyn Dependent<ComponentBundle>> = Arc::<Following>::clone(&following);
        let publisher: Arc<dyn EventPublisher> = Arc::<Announced>::clone(&announced);
        let lifecycle = Lifecycle::permitting(&stores.component_bundles, publisher)
            .with_dependents(vec![dependent]);
        let system = SecurityContext::system();
        let mut bundle = make_bundle("tools", &Scope::GlobalScope);
        lifecycle.create(&system, &mut bundle).await.unwrap();
        announced.taken();

        let removal = Removal::now(ActorId::System);
        assert!(lifecycle.delete(&system, &bundle, &removal).await.unwrap(), "deleted");
        let deleted = announced.taken();
        lifecycle.restore(&system, bundle.id).await.unwrap();
        let restored = announced.taken();

        let seen = following.seen.lock().unwrap().clone();
        assert_eq!(seen, [(false, 0), (true, 0)], "as stored, with nothing announced yet");
        assert_eq!((deleted.len(), restored.len()), (1, 1), "each announced after");
    }

    /// The lifecycle of bundles in a store of their own, with `recorder` as the dependent of each,
    /// and a bundle `name` of the system's, stored.
    async fn stored(
        recorder: &Arc<Recorder>,
        name: &str,
    ) -> (Lifecycle<ComponentBundle>, ComponentBundle) {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let dependent: Arc<dyn Dependent<ComponentBundle>> = Arc::<Recorder>::clone(recorder);
        let lifecycle = Lifecycle::permitting(&stores.component_bundles, Arc::new(()))
            .with_dependents(vec![dependent]);
        let mut bundle = make_bundle(name, &Scope::GlobalScope);
        lifecycle.create(&SecurityContext::system(), &mut bundle).await.unwrap();
        (lifecycle, bundle)
    }

    /// The dependents of a document go as it is discarded, made a moment ago and not to be kept, as
    /// they go when it is purged.
    #[tokio::test]
    async fn its_dependents_go_as_a_document_is_discarded() {
        let recorder = Arc::new(Recorder::default());
        let (lifecycle, bundle) = stored(&recorder, "made").await;

        lifecycle.discard(&bundle).await.expect("discarded");
        assert_eq!(*recorder.purged.lock().unwrap(), [bundle.id], "its dependents went");
        let system = SecurityContext::system();
        assert!(lifecycle.store().get_deleted(&system, bundle.id).await.is_err(), "it went too");
    }

    /// A purge whose dependent fails leaves the document deleted, its purge begun, and the next
    /// purge finishes it.
    #[tokio::test]
    async fn a_purge_whose_dependent_fails_stays_begun() {
        let recorder = Arc::new(Recorder { failing: AtomicBool::new(true), ..Default::default() });
        let (lifecycle, bundle) = stored(&recorder, "kept").await;
        let system = SecurityContext::system();
        let removal = Removal::now(ActorId::System);
        assert!(lifecycle.delete(&system, &bundle, &removal).await.unwrap());

        lifecycle.purge(&system, bundle.id).await.expect_err("its dependent cannot be purged");
        let left = lifecycle.store().get_deleted(&system, bundle.id).await;
        let left = left.expect("it stays deleted");
        assert!(left.entity.record().purging(), "its purge begun");
        assert!(recorder.purged.lock().unwrap().is_empty(), "nothing purged");

        recorder.failing.store(false, Ordering::SeqCst);
        assert!(lifecycle.purge(&system, bundle.id).await.expect("purged the second time"));
        assert_eq!(*recorder.purged.lock().unwrap(), [bundle.id]);
        assert!(lifecycle.store().get_deleted(&system, bundle.id).await.is_err(), "gone");
    }

    /// A part and a dependent that records what it is told, and where the document stood then:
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
        async fn tell(&self, what: &str, bundle: ComponentBundleId) {
            let system = SecurityContext::system();
            let stood = if self.store.get(&system, bundle).await.is_ok() {
                "live"
            } else if self.store.get_deleted(&system, bundle).await.is_ok() {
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
    impl DependentPart<ComponentBundle> for Told {
        async fn make(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            self.tell("made", bundle.id).await;
            Ok(())
        }
        async fn delete(&self, bundle: &ComponentBundle, _: &Removal) -> StoreResult<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("not now".to_string()));
            }
            self.tell("deleted", bundle.id).await;
            Ok(())
        }
        async fn restore(&self, bundle: &ComponentBundle, _: &Removal) -> StoreResult<()> {
            self.tell("restored", bundle.id).await;
            Ok(())
        }
        async fn purge(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            self.tell("purged", bundle.id).await;
            Ok(())
        }
    }

    #[async_trait]
    impl Dependent<ComponentBundle> for Told {
        async fn purge(&self, bundle: &ComponentBundle) -> StoreResult<()> {
            self.tell("dependent purged", bundle.id).await;
            Ok(())
        }

        async fn follow_removal(&self, bundle: &ComponentBundleId) {
            self.tell("followed", *bundle).await;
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
    /// part and its dependent.
    fn lifecycle(policy: Arc<dyn AccessPolicy>) -> (Lifecycle<ComponentBundle>, Arc<Told>) {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let store = Arc::clone(&stores.component_bundles);
        let told =
            Arc::new(Told { store, told: Mutex::new(Vec::new()), failing: AtomicBool::new(false) });
        let part: Arc<dyn DependentPart<ComponentBundle>> = Arc::<Told>::clone(&told);
        let dependent: Arc<dyn Dependent<ComponentBundle>> = Arc::<Told>::clone(&told);
        let lifecycle = Lifecycle::new(&stores.component_bundles, Arc::new(()), policy)
            .with_dependents(vec![dependent])
            .with_part(part);
        (lifecycle, told)
    }

    /// A part is made and restored before the document, deleted once its mark is followed by the
    /// dependents, and purged after its dependents, before the document goes.
    #[tokio::test]
    async fn a_part_goes_in_the_one_order() {
        let (lifecycle, told) = lifecycle(Arc::new(AllowAllPolicy::new()));
        let system = SecurityContext::system();
        let mut made = make_bundle("made", &Scope::GlobalScope);

        lifecycle.create(&system, &mut made).await.unwrap();
        assert_eq!(told.taken(), ["made, it gone"], "made before it is stored");
        let mark = Removal::now(ActorId::System);
        assert!(lifecycle.delete(&system, &made, &mark).await.unwrap());
        let deleted = ["followed, it deleted", "deleted, it deleted"];
        assert_eq!(told.taken(), deleted, "deleted once it is marked and followed");
        lifecycle.restore(&system, made.id).await.unwrap();
        let restored = ["restored, it deleted", "followed, it live"];
        assert_eq!(told.taken(), restored, "restored before its mark goes");
        lifecycle.delete(&system, &made, &mark).await.unwrap();
        told.taken();
        assert!(lifecycle.purge(&system, made.id).await.unwrap());
        let purged = ["dependent purged, it deleted", "purged, it deleted"];
        assert_eq!(told.taken(), purged, "after its dependents, before it goes");
    }

    /// Nothing of a part is made for whoever may not make the document: asked ahead.
    #[tokio::test]
    async fn no_part_is_made_for_who_may_not_make_the_document() {
        let (lifecycle, told) = lifecycle(Arc::new(RefusingToMake));
        let owner = ActorId::User(UserId::new());
        let hers = SecurityContext::new(owner);
        let mut refused = ComponentBundle {
            security_attributes: SecurityAttributes::owned_by(owner),
            ..make_bundle("refused", &Scope::GlobalScope)
        };

        let made = lifecycle.create(&hers, &mut refused).await;
        assert!(matches!(made, Err(StoreError::PermissionDenied(_))), "{made:?}");
        assert!(told.taken().is_empty(), "nothing made of its part");
    }

    /// A document that cannot be stored takes back what was made of its part, marked deleted,
    /// then purged; a part that cannot go keeps the document, its mark taken away again, which
    /// the dependents follow.
    #[tokio::test]
    async fn a_document_and_its_part_go_all_or_none() {
        let (lifecycle, told) = lifecycle(Arc::new(AllowAllPolicy::new()));
        let system = SecurityContext::system();
        let mut first = make_bundle("taken", &Scope::GlobalScope);
        lifecycle.create(&system, &mut first).await.unwrap();
        told.taken();

        let mut second = make_bundle("taken", &Scope::GlobalScope);
        let made = lifecycle.create(&system, &mut second).await;
        assert!(matches!(made, Err(StoreError::NameTaken { .. })), "{made:?}");
        let taken_back = ["made, it gone", "deleted, it gone", "purged, it gone"];
        assert_eq!(told.taken(), taken_back, "its part taken back");

        told.failing.store(true, Ordering::SeqCst);
        let deleted = lifecycle.delete(&system, &first, &Removal::now(ActorId::System)).await;
        assert!(deleted.is_err(), "its part cannot go");
        assert!(lifecycle.store().get(&system, first.id()).await.is_ok(), "it is kept");
        let followed = ["followed, it deleted", "followed, it live"];
        assert_eq!(told.taken(), followed, "its dependents follow its mark and its mark gone");
    }
}
