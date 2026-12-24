//! A workspace as a viewer reached it (`WorkspaceView`): directly, as its access list lets them, or
//! by an agent in a channel in which the session's workspace may be used.
//!
//! It is read alone: what is done with its files, such as reading them, changing them, running
//! commands or publishing one, its controller does, asking afresh (`WorkspaceController`).

use super::{EntityView, Views};
use async_trait::async_trait;
use caelumora_api::reader::ViewResult;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::snapshot::WorkspaceSnapshot;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::text::Description;
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use caelumora_security::{AccessQuestions, Verb, WRITE};
use caelumora_store::EntityStore;

/// The node of a workspace the viewer may read.
#[derive(Clone)]
pub struct WorkspaceView {
    views: Views,
    workspace: Workspace,
}

#[async_trait]
impl EntityView for WorkspaceView {
    type Entity = Workspace;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Workspace>> {
        Ok(views.stores().workspaces.as_ref())
    }

    async fn of(views: Views, workspace: Workspace) -> Self {
        Self { views, workspace }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    fn entity(&self) -> &Workspace {
        &self.workspace
    }
}

impl WorkspaceView {
    /// Its id.
    pub fn id(&self) -> WorkspaceId {
        self.workspace.id
    }

    /// Its name, without the scope it lies in.
    pub fn name(&self) -> &Name {
        &self.workspace.name.name
    }

    /// The storage its files lie in, by its configured name.
    pub fn storage(&self) -> &str {
        &self.workspace.storage
    }

    /// What it holds, as its owner describes it.
    pub fn description(&self) -> Option<&Description> {
        self.workspace.description.as_ref()
    }

    /// How it is classified.
    pub fn classification(&self) -> &Classification {
        &self.workspace.classification
    }

    /// Whether its storage gives it a shell: what agents can do with it;
    /// `false` for a storage no longer configured.
    pub fn has_shell(&self) -> bool {
        self.views
            .workspace_manager()
            .storages()
            .any(|(name, has_shell)| name == self.workspace.storage && has_shell)
    }

    /// Whether the viewer may change its files (`WriteWorkspace`, issue
    /// 23) - in a channel, besides, only as far as the channel lets them use
    /// it at all, which reaching it there asked.
    pub async fn may_write(&self) -> bool {
        self.views
            .access_policy()
            .may::<Workspace>(
                self.views.context(),
                Verb::Custom(&WRITE),
                &self.workspace.security_attributes,
            )
            .await
    }

    /// What it is, as the viewer reads it.
    pub async fn snapshot(&self) -> WorkspaceSnapshot {
        let can_change = self.may_change().await;
        let access = match can_change {
            true => self.views.access_snapshots(&self.workspace.security_attributes.acl).await,
            false => Vec::new(),
        };
        WorkspaceSnapshot {
            id: self.workspace.id,
            name: self.workspace.name.to_string(),
            scope: self.views.scope_snapshot(&self.workspace.name.scope).await,
            storage: self.workspace.storage.clone(),
            description: self.workspace.description.clone(),
            classification: self.workspace.classification.clone(),
            has_shell: self.has_shell(),
            can_change,
            can_write: self.may_write().await,
            access,
        }
    }
}
