//! `WorkspaceManager`: making, deleting, restoring and purging workspaces, stored first, then
//! announced, each with its place in its storage, and handing out their controllers.

use crate::controller::WorkspaceLoader;
use crate::storage::{WorkspacePlaces, WorkspaceStorage};
use crate::{require_classification, WorkspaceController, WorkspaceSpec};
use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::removal::Removal;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use caelumora_entity::compensation::all_or_nothing;
use caelumora_entity::controller::SharedControllers;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_entity::scoped::{found_or_made, ScopeHolders};
use caelumora_events::bus::EventBus;
use caelumora_factory::NamedBackends;
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::{AccessPolicy, Policies, SecurityContext};
use caelumora_store::EntityStore;
use std::fmt;
use std::sync::Arc;
use tracing::info;

/// The one owner of workspaces' lifecycle, which hands out the controller of each.
pub struct WorkspaceManager {
    /// The lifecycle of workspaces: each made, deleted, restored and purged by it, announced as
    /// each is (issue 593), put into a scope only while its holder is there (issue 458), and purged
    /// with its place. Shared with the workspaces' scopes, which go with their holders
    /// (`ScopedEntities`).
    workspaces: Arc<Lifecycle<Workspace>>,
    /// Whether a workspace's classification is one at all, may flow into the storage it is made
    /// in, and is one whom it is made for is cleared for (`require_classification`, issue 304).
    confidentiality: Arc<dyn ConfidentialityPolicy>,
    /// The storages, by name, in which it makes places and which purge them, as dependents of
    /// workspaces (`Dependent`).
    ///
    /// They are shared with the workspaces' controllers, each of which is given its own.
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    /// The workspaces' controllers, which follow the changes made of them elsewhere.
    controllers: SharedControllers<WorkspaceController>,
}

impl fmt::Debug for WorkspaceManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceManager").field("storages", &self.storages).finish_non_exhaustive()
    }
}

impl WorkspaceManager {
    /// The manager of the workspaces `workspaces` keeps, whose files lie in `storages`, by their
    /// names: the ones that remove the places as the workspaces' lifecycle purges them.
    ///
    /// Their controllers live in `controllers`, a dependent of `workspaces`, so that they take in a
    /// deletion or a restoring before it is announced. `groups` tells of the groups the access
    /// lists name. What changes is announced as `workspaces` announces, and the controllers follow
    /// `events`; what `policies` let is asked of a new one's classification, of each hand-out of a
    /// controller and of what is done through it.
    pub fn new(
        workspaces: Arc<Lifecycle<Workspace>>,
        controllers: Arc<LiveRegistry<WorkspaceId, WorkspaceController>>,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
        groups: Arc<dyn NamedGroups>,
        events: Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        let subscriptions = events.subscriptions();
        let files = Arc::clone(&storages);
        let loader = WorkspaceLoader::new(Arc::clone(&workspaces), files, policies, groups);
        Self {
            workspaces,
            confidentiality: Arc::clone(policies.confidentiality()),
            storages,
            controllers: SharedControllers::new(controllers, loader, policies, subscriptions),
        }
    }

    /// The controller of workspace `id` in this instance, shared by all that use it, with its
    /// storage if that is still configured.
    ///
    /// It is handed out to `ctx` only if it may read the workspace, as its store asks it
    /// (`SharedControllers::controller`); whoever changes or uses the workspace through it is asked
    /// as they do.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the workspace does not exist, and equally if `ctx` may not read
    /// it; whatever else the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        id: WorkspaceId,
    ) -> StoreResult<Arc<WorkspaceController>> {
        self.controllers.controller(ctx, id).await
    }

    /// The configured storages, by name, each with whether its workspaces
    /// have a shell - the kind of workspace it makes (issue 266).
    pub fn storages(&self) -> impl Iterator<Item = (&str, bool)> {
        self.storages.iter().map(|(name, storage)| (name, storage.has_shell()))
    }

    /// Makes the workspace `spec` asks for, of the user `ctx` acts for: its place in its storage,
    /// then the document. A place that cannot be made leaves no document, and a document that
    /// cannot be made - or is taken back, its holder gone meanwhile - no place. What was asked for
    /// is validated, then its flow asked, then creating it (`CreateWorkspace`, asked by its
    /// lifecycle before anything of others, and by the store again - issue 312).
    ///
    /// A workspace of a session's scope goes with the session: what lies
    /// there and cannot be deleted by who deletes the session keeps the
    /// session from being deleted (`ScopeNotEmpty`). So only who may read
    /// the session (`GetSession`) puts a workspace there, as an agent is put
    /// there (issue 344) - asked after making it was (`require_creatable`).
    ///
    /// # Errors
    /// `UnknownStorage`, `Invalid` for a name or description that does not fit,
    /// `ClassificationRefused`, `NotCleared`, a `StoreError` - `PermissionDenied` if they may make
    /// none (`owner_of_new`, issue 641) or not this one, `NotFound` if there is no such session,
    /// channel or project they may read, `NameTaken`, and `Validation` for a scope a workspace does
    /// not lie in - a channel's or a project's they may read - or a `StorageError` of making the
    /// place.
    pub async fn create(
        &self,
        ctx: &SecurityContext,
        spec: WorkspaceSpec,
    ) -> WorkspaceResult<Workspace> {
        let WorkspaceSpec { name, scope, storage: storage_name, description, classification } =
            spec;
        let owner = self.workspaces.store().owner_of_new(ctx)?;
        let storage = self
            .storages
            .get(&storage_name)
            .ok_or_else(|| WorkspaceError::UnknownStorage(storage_name.clone()))?;
        let mut workspace =
            Workspace::new(ScopedName::new(&name, scope)?, &storage_name, classification, owner);
        workspace.description = Description::optional(description.as_deref())?;
        require_classification(
            self.confidentiality.as_ref(),
            ctx,
            &storage_name,
            storage.as_ref(),
            &workspace.classification,
        )?;
        self.workspaces.require_creatable(ctx, &workspace).await?;
        // The place before the document, so that whatever takes the document back - its own
        // taking back, made after its holder went, or its holder's purge - finds the place to
        // remove with it; both, or neither.
        all_or_nothing("making a workspace", async |log| -> WorkspaceResult<()> {
            storage.create(workspace.id).await?;
            let (storage, id) = (Arc::clone(storage), workspace.id);
            log.record("making a workspace's place", async move { Ok(storage.remove(id).await?) });
            Ok(self.workspaces.create(ctx, &mut workspace).await?)
        })
        .await?;
        info!(
            workspace = %workspace.id,
            storage = storage_name,
            by = %ctx.caller_id,
            "Workspace created"
        );
        Ok(workspace)
    }

    /// The workspace of the name `spec` asks for in exactly its scope, among those `ctx` may read
    /// and is cleared for, if it lies in the storage `spec` names; else a new one, made as `create`
    /// makes it - with whether it was made. One made by another meanwhile is looked up once more
    /// (`found_or_made`, issue 250).
    ///
    /// # Errors
    /// `InAnotherStorage` if the one of its name lies in another storage, `Invalid` for a name
    /// that does not fit; what `create` reports - `NameTaken` if the one of its name lies where
    /// `ctx` may not read it -; whatever else the store reports.
    pub async fn find_or_create(
        &self,
        ctx: &SecurityContext,
        spec: &WorkspaceSpec,
    ) -> WorkspaceResult<(Workspace, bool)> {
        let name = ScopedName::new(&spec.name, spec.scope.clone())?;
        found_or_made(
            || async {
                match self.workspaces.store().find_by_name(ctx, &name).await.optional()? {
                    Some(found) if found.storage == spec.storage => Ok(Some(found)),
                    Some(_) => Err(WorkspaceError::InAnotherStorage(name.name.clone())),
                    None => Ok(None),
                }
            },
            || self.create(ctx, spec.clone()),
            |e| matches!(e, WorkspaceError::Store(StoreError::NameTaken { .. })),
        )
        .await
    }

    /// Deletes workspace `id` (`DeleteWorkspace`): marked, its files kept.
    /// A session it is attached to reads it as absent. `false` if there was
    /// none the caller could reach, as the views reach it.
    ///
    /// # Errors
    /// Whatever the store reports, `PermissionDenied` included.
    pub async fn delete(&self, ctx: &SecurityContext, id: WorkspaceId) -> WorkspaceResult<bool> {
        let Some(workspace) = self.workspaces.store().get(ctx, id).await.optional()? else {
            return Ok(false);
        };
        if !self.workspaces.delete(ctx, &workspace, &Removal::now(ctx.caller_id)).await? {
            return Ok(false);
        }
        info!(workspace = %id, by = %ctx.caller_id, "Workspace deleted");
        Ok(true)
    }

    /// Takes the deletion of workspace `id` back (`Restore`), with its
    /// files, if what holds its scope is still there (issue 458). Returns
    /// the workspace as it is restored.
    ///
    /// # Errors
    /// `NotFound` if it is not deleted, not the caller's to restore or its
    /// purge is begun (issue 492), or if what holds its scope is gone, or
    /// whatever else the store reports - `NameTaken` among it.
    pub async fn restore(
        &self,
        ctx: &SecurityContext,
        id: WorkspaceId,
    ) -> WorkspaceResult<Workspace> {
        let workspace = self.workspaces.restore(ctx, id).await?;
        info!(workspace = %id, by = %ctx.caller_id, "Workspace restored");
        Ok(workspace)
    }

    /// Removes the deleted workspace `id` for good, its place first, by the storage it lies in, in
    /// the order of every purge of an entity with dependents (`Lifecycle::purge`).
    ///
    /// `Purge` is asked before anything is removed. A place that cannot be removed leaves the
    /// workspace deleted, its purge begun, so that the next purge tries again. Announces nothing,
    /// as no purge does. `false` if there was nothing deleted the caller could see.
    ///
    /// # Errors
    /// `PermissionDenied`; `StoreError::Backend` if its storage is no longer configured or cannot
    /// remove the place (issue 639); or whatever else the store reports.
    pub async fn purge(&self, ctx: &SecurityContext, id: WorkspaceId) -> WorkspaceResult<bool> {
        let purged = self.workspaces.purge(ctx, id).await?;
        if purged {
            info!(workspace = %id, by = %ctx.caller_id, "Workspace purged");
        }
        Ok(purged)
    }
}

/// The lifecycle of the workspaces in `store`, announced on `events` and asking `policy`.
///
/// It purges a workspace with its place in `storages` first, then with its controller in
/// `controllers`, which takes in a deletion or a restoring before anyone else learns of it; it puts
/// a workspace into a scope only while `holders` hold it.
pub(crate) fn lifecycle_of_workspaces(
    store: &Arc<dyn EntityStore<Workspace>>,
    events: &Arc<EventBus>,
    policy: Arc<dyn AccessPolicy>,
    controllers: &Arc<LiveRegistry<WorkspaceId, WorkspaceController>>,
    storages: &Arc<NamedBackends<dyn WorkspaceStorage>>,
    holders: &Arc<dyn ScopeHolders>,
) -> Lifecycle<Workspace> {
    let live: Arc<dyn Dependent<Workspace>> =
        Arc::<LiveRegistry<WorkspaceId, WorkspaceController>>::clone(controllers);
    let places: Arc<dyn Dependent<Workspace>> =
        Arc::new(WorkspacePlaces::new(Arc::clone(storages)));
    let announcing = Arc::<EventBus>::clone(events);
    Lifecycle::new(store, announcing, policy).with_dependents(vec![places, live]).guarded(holders)
}

/// The manager its tests make on their own.
#[cfg(test)]
impl WorkspaceManager {
    /// The manager of the workspaces in `stores`, in `storages`, each put into a scope only while
    /// `holders` hold it, following `events` and asking `policies`. Of the groups the access lists
    /// name, everything is permitted.
    pub fn in_stores(
        stores: &caelumora_store::EntityStores,
        events: &Arc<EventBus>,
        policies: &Policies,
        storages: &Arc<NamedBackends<dyn WorkspaceStorage>>,
        holders: &Arc<dyn ScopeHolders>,
    ) -> Self {
        use caelumora_groups::GroupManager;
        let policy = Arc::clone(policies.access_policy());
        let controllers = Arc::new(LiveRegistry::default());
        let workspaces = lifecycle_of_workspaces(
            &stores.workspaces,
            events,
            policy,
            &controllers,
            storages,
            holders,
        );
        let announcing = Arc::<EventBus>::clone(events);
        let groups = Arc::new(GroupManager::permitting(stores, announcing));
        let storages = Arc::clone(storages);
        Self::new(Arc::new(workspaces), controllers, storages, groups, Arc::clone(events), policies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::register_backends;
    use caelumora_api::error::StorageGone;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::config::BackendConfig;
    use caelumora_domain::event::{EventPublisher, GlobalEvent};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{AclEntry, Grant, SecurityAttributes, Subject};
    use caelumora_domain::store::Stored;
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_entity::testing::UniversalHolders;
    use caelumora_factory::type_map::TypeMap;
    use caelumora_factory::Backends;
    use caelumora_factory::Registrar;
    use caelumora_store::{EntityStores, Persistence};
    use serde_json::json;
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;
    use std::time::Duration;

    /// A manager of workspaces in memory, permitting all, with its stores and the bus it follows;
    /// its one storage, "main", keeps the places of its workspaces in `root`.
    fn manager(root: &Path) -> (EntityStores, Arc<EventBus>, WorkspaceManager) {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let bus = Arc::new(EventBus::new(&policies));
        let mut backends = Backends::new(Registrar::Platform("workspaces"));
        register_backends(&mut backends).unwrap();
        let main = BackendConfig::new("local", json!({ "root": root }));
        let configs = BTreeMap::from([("main".to_string(), main)]);
        let storages = backends.make_named("storage of workspaces", &configs, &TypeMap::empty());
        let storages = Arc::new(storages.unwrap());
        let holders: Arc<dyn ScopeHolders> = Arc::new(UniversalHolders);
        let manager = WorkspaceManager::in_stores(&stores, &bus, &policies, &storages, &holders);
        (stores, bus, manager)
    }

    /// A workspace of the name "docs" in the storage named `storage`, stored past the manager.
    async fn stored_in(stores: &EntityStores, storage: &str) -> Workspace {
        let owner = ActorId::User(UserId::new());
        let name = ScopedName::new("docs", Scope::GlobalScope).unwrap();
        let mut workspace = Workspace::new(name, storage, Default::default(), owner);
        stores.workspaces.create(&SecurityContext::system(), &mut workspace).await.unwrap();
        workspace
    }

    /// A workspace whose storage is no longer configured is not purged, alone as with what holds
    /// its scope, since its place cannot be removed (`StoreError::Backend`), and stays deleted, its
    /// purge begun, for a purge once the storage is back.
    #[tokio::test]
    async fn a_workspace_whose_storage_went_stays_deleted_as_it_is_purged() {
        let root = tempfile::tempdir().unwrap();
        let (stores, _, workspaces) = manager(root.path());
        let workspace = stored_in(&stores, "gone").await;
        let system = SecurityContext::system();
        assert!(workspaces.delete(&system, workspace.id).await.unwrap(), "deleted");

        let refused = workspaces.purge(&system, workspace.id).await;
        assert!(
            matches!(refused, Err(WorkspaceError::Store(StoreError::Backend(_)))),
            "its place cannot be removed: {refused:?}"
        );
        let left = stores.workspaces.get_deleted(&system, workspace.id).await;
        assert!(left.expect("it stays deleted").entity.record().purging(), "its purge begun");
    }

    /// A workspace whose document cannot be stored, its name taken, leaves no place behind: the
    /// place made before it is removed again (`all_or_nothing`).
    #[tokio::test]
    async fn a_workspace_not_stored_leaves_no_place() {
        let root = tempfile::tempdir().unwrap();
        let (_, _, workspaces) = manager(root.path());
        let owner = UserId::new();
        let hers = SecurityContext::new(ActorId::User(owner));
        let spec = WorkspaceSpec::new("docs", Scope::UserScope { user_id: owner }, "main");
        workspaces.create(&hers, spec.clone()).await.expect("the first of its name");
        let places = || {
            let entries = fs::read_dir(root.path()).unwrap();
            entries.map(|entry| entry.unwrap().path()).collect::<BTreeSet<_>>()
        };
        let before = places();
        assert_eq!(before.len(), 1, "the place of the first: {before:?}");

        let refused = workspaces.create(&hers, spec).await;
        assert!(
            matches!(refused, Err(WorkspaceError::Store(StoreError::NameTaken { .. }))),
            "its name is taken: {refused:?}"
        );
        assert_eq!(places(), before, "no place left of it");
    }

    /// A workspace has one controller in the instance, however many use it; a change made elsewhere
    /// reaches it as stored, an access list too, which its announcement does not carry.
    #[tokio::test]
    async fn a_workspace_has_one_controller_which_takes_over_what_was_changed_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let (stores, bus, workspaces) = manager(root.path());
        let system = SecurityContext::system();
        let workspace = stored_in(&stores, "main").await;
        let controller = workspaces.controller(&system, workspace.id).await.unwrap();
        let again = workspaces.controller(&system, workspace.id).await.unwrap();
        assert!(Arc::ptr_eq(&controller, &again), "every session gets the same one");

        // As another instance would change it: stored, then announced.
        let mut changed = workspace.clone();
        changed.name.name = Name::new("notes").unwrap();
        let reader = Subject::Actor(ActorId::User(UserId::new()));
        changed.security_attributes.acl = vec![AclEntry { subject: reader, grant: Grant::Read }];
        stores.workspaces.update(&system, &mut changed).await.unwrap();
        let announced = GlobalEvent::access_changed::<Workspace>(&workspace.id);
        bus.publish(announced, SecurityAttributes::systems());

        let taken_over = async || {
            let live = controller.load();
            let taken = live.name.name == changed.name.name
                && live.security_attributes.acl == changed.security_attributes.acl;
            taken.then_some(())
        };
        eventually(Duration::from_secs(2), "what was changed is taken over", taken_over).await;
        let gone = workspaces.controller(&system, WorkspaceId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "a workspace that does not exist has none, got {gone:?}"
        );
    }

    /// A deleted workspace's controller is handed out to nobody as soon as it is deleted, though it
    /// is held; restored, it is handed out again, the same one.
    #[tokio::test]
    async fn a_deleted_workspaces_controller_is_handed_out_to_nobody_at_once() {
        let root = tempfile::tempdir().unwrap();
        let (stores, _, workspaces) = manager(root.path());
        let system = SecurityContext::system();
        let workspace = stored_in(&stores, "main").await;
        let held = workspaces.controller(&system, workspace.id).await.unwrap();

        assert!(workspaces.delete(&system, workspace.id).await.unwrap(), "deleted");
        let refused = workspaces.controller(&system, workspace.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though {held:?} is held");

        workspaces.restore(&system, workspace.id).await.unwrap();
        let again = workspaces.controller(&system, workspace.id).await.unwrap();
        assert!(Arc::ptr_eq(&again, &held), "the one that lives");
    }

    /// A workspace whose storage was removed from the configuration has its controller, but no
    /// files: its storage is gone, which is the server's, not that the caller named a storage
    /// unknown.
    #[tokio::test]
    async fn a_workspace_whose_storage_is_gone_has_no_files() {
        let root = tempfile::tempdir().unwrap();
        let (stores, _, workspaces) = manager(root.path());
        let system = SecurityContext::system();
        let workspace = stored_in(&stores, "removed").await;
        let controller = workspaces.controller(&system, workspace.id).await;

        let files = controller.unwrap().reader(&system).await;
        assert!(
            matches!(
                &files,
                Err(WorkspaceError::StorageGone(StorageGone(name))) if name == "removed"
            ),
            "{:?}",
            files.err()
        );
    }
}
