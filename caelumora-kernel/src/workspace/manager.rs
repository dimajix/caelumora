//! `WorkspaceManager`: making, deleting, restoring and purging workspaces (issues 251, 253) -
//! stored first, then announced -, each with its place in its storage, and reaching them for the
//! kernel's other operations.

use super::{require_classification, WorkspaceSpec};
use crate::backend::NamedBackends;
use crate::behind::KeptBehind;
use crate::event::EventBus;
use crate::lifecycle::Lifecycle;
use crate::scoped::{found_or_made, ScopeHolders, ScopeMember};
use crate::workspace::storage::WorkspaceStorage;
use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::store::{StoreError, StoreResultExt, Stored};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use caelumora_security::{ActionType, Enforcement, Policies, SecurityContext};
use caelumora_store::EntityStores;
use std::fmt;
use std::sync::Arc;
use tracing::{info, warn};

pub struct WorkspaceManager {
    /// The lifecycle of workspaces: each made, deleted, restored and purged by it, announced as
    /// each is (issue 593).
    workspaces: Lifecycle<Workspace>,
    /// Asked whether a workspace may be put into a scope.
    holders: Arc<ScopeHolders>,
    /// Who may make and change a workspace in a scope, and what may flow where and who is cleared
    /// for what (issue 304).
    policies: Policies,
    /// The storages, by name, in which it makes places - and which remove them, as what is kept
    /// behind a workspace (`KeptBehind`) -; shared with the `ControllerManager`, which gives a
    /// workspace's controller its own, and the `ProcessReaper`.
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
}

impl fmt::Debug for WorkspaceManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceManager").field("storages", &self.storages).finish_non_exhaustive()
    }
}

impl WorkspaceManager {
    /// The manager of the workspaces of `stores`, whose files lie in
    /// `storages`, by their names - the storages its configuration names,
    /// made as backends (issue 324).
    pub(crate) fn new(
        stores: &EntityStores,
        holders: Arc<ScopeHolders>,
        events: Arc<EventBus>,
        policies: &Policies,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    ) -> Self {
        let places: Arc<dyn KeptBehind<Workspace>> =
            Arc::<NamedBackends<dyn WorkspaceStorage>>::clone(&storages);
        Self {
            workspaces: Lifecycle::new(&stores.workspaces, events).keeping_behind(vec![places]),
            holders,
            policies: policies.clone(),
            storages,
        }
    }

    /// The configured storages, by name, each with whether its workspaces
    /// have a shell - the kind of workspace it makes (issue 266).
    pub fn storages(&self) -> impl Iterator<Item = (&str, bool)> {
        self.storages.iter().map(|(name, storage)| (name, storage.has_shell()))
    }

    /// Makes the workspace `spec` asks for, of the user `ctx` acts for: the document, then its
    /// place in its storage. A place that cannot be made leaves no document - or, if what was made
    /// of it cannot be removed either, a deleted one, its purge begun. What was asked for is
    /// validated, then its flow asked; creating it (`CreateWorkspace`) is the store's to ask, since
    /// nothing is changed and nothing of others asked before (issue 312).
    ///
    /// A workspace of a session's scope goes with the session: what lies
    /// there and cannot be deleted by who deletes the session keeps the
    /// session from being deleted (`ScopeNotEmpty`). So only who may read
    /// the session (`GetSession`) puts a workspace there, as an agent is put
    /// there (issue 344) - asked after making it was, which is then asked
    /// before anything of others.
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
            self.policies.confidentiality().as_ref(),
            ctx,
            &storage_name,
            storage.as_ref(),
            &workspace.classification,
        )?;
        if let Scope::SessionScope { .. } = workspace.name.scope {
            self.policies
                .access_policy()
                .require(
                    ctx,
                    ActionType::create(Workspace::KIND, &workspace.security_attributes),
                    StoreError::PermissionDenied,
                )
                .await?;
        }
        self.holders.require(ctx, &workspace.name.scope).await?;

        self.workspaces.create(ctx, &mut workspace).await?;
        if let Err(e) = storage.create(workspace.id).await {
            warn!(workspace = %workspace.id, "The place of a new workspace could not be made: {e}");
            // Announced deleted, as it was announced made.
            if let Err(cleanup) = self.workspaces.discard(&workspace).await {
                warn!(workspace = %workspace.id, "A workspace whose place could not be made is left deleted: {cleanup}");
            }
            return Err(e.into());
        }
        self.holders.keep_made(self, &workspace).await?;
        info!(workspace = %workspace.id, storage = storage_name, by = %ctx.caller_id, "Workspace created");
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
        let workspace = match self.reached(ctx, id).await {
            Ok(workspace) => workspace,
            Err(WorkspaceError::NotFound(_)) => return Ok(false),
            Err(e) => return Err(e),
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
        let workspace = self.holders.restore(self, ctx, id).await?;
        info!(workspace = %id, by = %ctx.caller_id, "Workspace restored");
        Ok(workspace)
    }

    /// Removes the deleted workspace `id` for good, its place first, by the storage it lies in, in
    /// the order of every purge of what has something behind it (`Lifecycle::purge`); `Purge` is
    /// asked before anything is removed. A place that cannot be removed leaves the workspace
    /// deleted, its purge begun, so that the next purge tries again. Announces nothing, as no purge
    /// does. `false` if there was nothing deleted the caller could see.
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

    /// Workspace `id` as `ctx` reaches it, as the views reach it: by the
    /// store - its access list lets them read it (`GetWorkspace`) and they
    /// are cleared for its classification (issues 304, 322).
    ///
    /// # Errors
    /// `NotFound` if there is none they may read or are cleared for, so
    /// that nothing can be probed; or whatever else the store reports.
    async fn reached(&self, ctx: &SecurityContext, id: WorkspaceId) -> WorkspaceResult<Workspace> {
        self.workspaces.store().get(ctx, id).await.map_err(WorkspaceError::from)
    }

    /// Workspace `id` as `ctx` reaches it to attach it to a session (issue 253): reached as
    /// [`Self::reached`] reaches it, and theirs to attach (`UpdateWorkspace` - its owner, issue
    /// 251, decision 12).
    ///
    /// # Errors
    /// As [`Self::reached`]; `StoreError::PermissionDenied` if they may not change it.
    pub(crate) async fn reached_to_attach(
        &self,
        ctx: &SecurityContext,
        id: WorkspaceId,
    ) -> WorkspaceResult<Workspace> {
        let workspace = self.reached(ctx, id).await?;
        self.policies
            .access_policy()
            .require(
                ctx,
                ActionType::update(Workspace::KIND, &workspace.security_attributes),
                StoreError::PermissionDenied,
            )
            .await?;
        Ok(workspace)
    }
}

/// Workspaces go with what holds the scope they lie in, their places kept while they are deleted,
/// announced as `delete` and `restore` announce them, and purged with their places (`scoped`).
impl ScopeMember for WorkspaceManager {
    type Entity = Workspace;

    fn lifecycle(&self) -> &Lifecycle<Workspace> {
        &self.workspaces
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::TestKernel;
    use caelumora_api::workspace::WorkspaceError;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_domain::workspace::Workspace;
    use caelumora_security::SecurityContext;

    /// Issue 639: a workspace whose storage is no longer configured is not purged, alone as with
    /// what holds its scope - its place cannot be removed (`StoreError::Backend`) -, and stays
    /// deleted, its purge begun, for a purge once the storage is back.
    #[tokio::test]
    async fn a_workspace_whose_storage_went_stays_deleted_as_it_is_purged() {
        let kernel = TestKernel::default().build();
        let owner = ActorId::User(UserId::new());
        let name = ScopedName::new("docs", Scope::GlobalScope).unwrap();
        let mut workspace = Workspace::new(name, "gone", Default::default(), owner);
        let system = SecurityContext::system();
        let stores = kernel.entity_stores();
        stores.workspaces.create(&system, &mut workspace).await.unwrap();
        let workspaces = kernel.workspace_manager();
        assert!(workspaces.delete(&system, workspace.id).await.unwrap());

        let refused = workspaces.purge(&system, workspace.id).await;
        assert!(
            matches!(refused, Err(WorkspaceError::Store(StoreError::Backend(_)))),
            "its place cannot be removed: {refused:?}"
        );
        let left = stores.workspaces.get_deleted(&system, workspace.id).await;
        assert!(left.expect("it stays deleted").entity.record().purging(), "its purge begun");
    }
}
