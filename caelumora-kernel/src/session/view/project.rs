//! A project as a viewer reached it (issue 467): one they own, work on or are shared, or the one
//! the results of a session they read go to. It is read alone: whoever changes it asks again
//! (`ProjectController`).

use super::{EntityView, SessionView, Views};
use async_trait::async_trait;
use caelumora_api::reader::ViewResult;
use caelumora_domain::actor::ActorId;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::{Holding, ScopeField};
use caelumora_domain::session::Session;
use caelumora_domain::snapshot::ProjectSnapshot;
use caelumora_store::EntityStore;

/// The node of a project the viewer may read.
#[derive(Clone)]
pub struct ProjectView {
    views: Views,
    project: Project,
}

#[async_trait]
impl EntityView for ProjectView {
    type Entity = Project;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Project>> {
        Ok(views.stores().projects.as_ref())
    }

    /// The shared ones - their own, those they work on and those shared with them; a session's own
    /// is reached through its session.
    async fn listed(_views: &Views) -> ViewResult<Query<ScopeField>> {
        Ok(Query::filtered(Filter::shared_projects()))
    }

    async fn of(views: Views, project: Project) -> Self {
        Self { views, project }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    fn entity(&self) -> &Project {
        &self.project
    }
}

impl ProjectView {
    pub fn id(&self) -> ProjectId {
        self.project.id
    }

    /// The sessions that lie in it - whose results go to it - that the viewer may read, in the
    /// order the store lists them.
    ///
    /// # Errors
    /// `Failed` if the store cannot list them.
    pub async fn sessions(&self) -> ViewResult<Vec<SessionView>> {
        self.views.sessions_where(&Query::filtered(Session::lying_in(&self.project))).await
    }

    /// The project as the viewer sees it; its members called by their names, read in the system's
    /// name - who works on a project one reads is no secret -, its access list for whoever may
    /// change it.
    pub async fn snapshot(&self) -> ProjectSnapshot {
        let mut members = Vec::with_capacity(self.project.members.len());
        for member in &self.project.members {
            members.push((*member, self.views.name_of(ActorId::User(*member)).await));
        }
        let can_change = self.may_change().await;
        let access = match can_change {
            true => self.views.access_snapshots(&self.project.security_attributes.acl).await,
            false => Vec::new(),
        };
        ProjectSnapshot {
            id: self.project.id,
            name: self.project.name.to_string(),
            scope: self.views.scope_snapshot(&self.project.name.scope).await,
            description: self.project.description.clone(),
            members,
            can_change,
            access,
        }
    }
}
