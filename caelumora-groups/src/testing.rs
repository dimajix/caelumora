//! What the tests of the groups and of the controllers whose groups they keep make on their own:
//! a store of groups that fails when told to (`FailingGroups`), and the manager and the groups of
//! participants past the service (`GroupManager::permitting`, `ParticipantGroups::permitting`).

use crate::{GroupManager, ParticipantGroups};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::event::EventPublisher;
use caelumora_domain::group::{Group, GroupField, GroupId};
use caelumora_domain::query::{Page, Query};
use caelumora_domain::removal::{Removal, RemovalId};
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::value::name::ScopedName;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;
use caelumora_store::{Deleted, EntityStore, EntityStores};
use caelumora_users::UserManager;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// A store of groups whose deleting and restoring fail once, after as
/// many as `passing` let through - counted down past zero, never again -,
/// and whose writing fails while `writes_fail` is set; otherwise as `inner`.
#[derive(Debug)]
pub struct FailingGroups {
    inner: Arc<dyn EntityStore<Group>>,
    /// How many deletings and restorings pass before one fails.
    pub passing: AtomicUsize,
    /// Whether writing fails.
    pub writes_fail: AtomicBool,
}

impl FailingGroups {
    /// A store of groups failing as `inner` never does, until told to.
    pub fn on(inner: &Arc<dyn EntityStore<Group>>) -> Self {
        Self {
            inner: Arc::clone(inner),
            passing: AtomicUsize::new(usize::MAX),
            writes_fail: AtomicBool::new(false),
        }
    }

    /// Whether writing now fails.
    fn writing(&self) -> StoreResult<()> {
        if self.writes_fail.load(Ordering::SeqCst) {
            return Err(StoreError::Backend("failing".to_string()));
        }
        Ok(())
    }

    /// Whether the deleting or restoring now is the one to fail.
    fn fails(&self) -> StoreResult<()> {
        match self.passing.fetch_sub(1, Ordering::SeqCst) {
            0 => Err(StoreError::Backend("failing".to_string())),
            _ => Ok(()),
        }
    }
}

#[async_trait]
impl EntityStore<Group> for FailingGroups {
    async fn create(&self, ctx: &SecurityContext, value: &mut Group) -> StoreResult<()> {
        self.writing()?;
        self.inner.create(ctx, value).await
    }
    fn owner_of_new(&self, ctx: &SecurityContext) -> StoreResult<ActorId> {
        self.inner.owner_of_new(ctx)
    }
    async fn get(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<Group> {
        self.inner.get(ctx, id).await
    }
    async fn update(&self, ctx: &SecurityContext, value: &mut Group) -> StoreResult<()> {
        self.writing()?;
        self.inner.update(ctx, value).await
    }
    async fn delete(
        &self,
        ctx: &SecurityContext,
        id: GroupId,
        removal: &Removal,
    ) -> StoreResult<bool> {
        self.fails()?;
        self.inner.delete(ctx, id, removal).await
    }
    async fn list(
        &self,
        ctx: &SecurityContext,
        query: &Query<GroupField>,
    ) -> StoreResult<Page<Group>> {
        self.inner.list(ctx, query).await
    }
    async fn restore(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<Group> {
        self.fails()?;
        self.inner.restore(ctx, id).await
    }
    async fn begin_purge(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<Option<Group>> {
        self.inner.begin_purge(ctx, id).await
    }
    async fn purge(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<bool> {
        self.inner.purge(ctx, id).await
    }
    async fn get_deleted(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<Deleted<Group>> {
        self.inner.get_deleted(ctx, id).await
    }
    async fn list_deleted(
        &self,
        ctx: &SecurityContext,
        query: &Query<GroupField>,
    ) -> StoreResult<Page<Deleted<Group>>> {
        self.inner.list_deleted(ctx, query).await
    }
    async fn list_deleted_with(
        &self,
        ctx: &SecurityContext,
        removal_id: RemovalId,
        query: &Query<GroupField>,
    ) -> StoreResult<Page<Group>> {
        self.inner.list_deleted_with(ctx, removal_id, query).await
    }
    async fn find_by_name(&self, ctx: &SecurityContext, name: &ScopedName) -> StoreResult<Group> {
        self.inner.find_by_name(ctx, name).await
    }
}

/// What tests do with groups past the service: make a manager on its own.
impl GroupManager {
    /// The manager of the groups in `stores`, announced through `events`, by a lifecycle permitting
    /// all (`Lifecycle::permitting`).
    pub fn permitting(stores: &EntityStores, events: Arc<dyn EventPublisher>) -> Self {
        let groups = Lifecycle::permitting(&stores.groups, Arc::clone(&events));
        let users = UserManager::permitting(Vec::new(), stores, events);
        Self::new(Arc::new(groups), Arc::new(users))
    }
}

/// What tests do with the groups of participants past the service: make them on their own.
impl ParticipantGroups {
    /// The groups of participants kept in `groups`, announced through `events`, by a lifecycle
    /// permitting all (`Lifecycle::permitting`).
    pub fn permitting(
        groups: &Arc<dyn EntityStore<Group>>,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        Self::new(&Arc::new(Lifecycle::permitting(groups, events)))
    }
}
