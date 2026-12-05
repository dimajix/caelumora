//! A group as a viewer reaches it (issue 286): a team its owner keeps or
//! someone belongs to, or the participants of a session or channel they
//! read. A node decides nothing: whoever changes it asks again.

use super::{EntityView, Views};
use async_trait::async_trait;
use caelumora_api::reader::ViewResult;
use caelumora_domain::actor::ActorId;
use caelumora_domain::group::{Group, GroupField, GroupId};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::Scope;
use caelumora_domain::snapshot::GroupSnapshot;
use caelumora_domain::store::StoreResultExt;
use caelumora_security::{AccessQuestions, SecurityContext, Verb};
use caelumora_store::EntityStore;

#[derive(Clone)]
pub struct GroupView {
    views: Views,
    group: Group,
}

#[async_trait]
impl EntityView for GroupView {
    type Entity = Group;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Group>> {
        Ok(views.stores().groups.as_ref())
    }

    /// The teams the viewer owns or belongs to; the participants of a session or channel, and the
    /// members of a project, are reached through it.
    async fn listed(views: &Views) -> ViewResult<Query<GroupField>> {
        Ok(Query::filtered(Filter::teams_of(views.context().principal_id)))
    }

    async fn of(views: Views, group: Group) -> Self {
        Self { views, group }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    fn entity(&self) -> &Group {
        &self.group
    }

    /// Whether the viewer may rename it, change its members and delete it
    /// (`UpdateGroup`): the owner of a team - never a group that is no team,
    /// which changes with the session, channel or project it belongs to.
    async fn may_change(&self) -> bool {
        self.group.is_team()
            && self
                .views
                .access_policy()
                .may::<Group>(self.views.context(), Verb::Update, &self.group.security_attributes)
                .await
    }
}

impl GroupView {
    pub fn id(&self) -> GroupId {
        self.group.id
    }

    /// Where it lies: a team in the global scope or its owner's, the
    /// participants of a session or channel or the members of a project in
    /// its scope.
    pub fn scope(&self) -> &Scope {
        &self.group.name.scope
    }

    /// The group as the viewer sees it; its members called by their names, read in the kernel's
    /// name - who belongs to a group one reads is no secret.
    pub async fn snapshot(&self) -> GroupSnapshot {
        let system = SecurityContext::system();
        let mut members = Vec::with_capacity(self.group.members.len());
        for member in &self.group.members {
            let name = match member {
                ActorId::User(user) => self
                    .views
                    .stores()
                    .users
                    .get(&system, *user)
                    .await
                    .optional()
                    .ok()
                    .flatten()
                    .map(|u| u.username.to_string()),
                ActorId::Agent(agent) => self
                    .views
                    .stores()
                    .agents
                    .get(&system, *agent)
                    .await
                    .optional()
                    .ok()
                    .flatten()
                    .map(|a| a.name.to_string()),
                _ => None,
            };
            members.push((*member, name));
        }
        GroupSnapshot {
            id: self.group.id,
            name: self.group.name.name.to_string(),
            scope: self.views.scope_snapshot(&self.group.name.scope).await,
            owner: self.group.security_attributes.owner_id,
            members,
            can_change: self.may_change().await,
        }
    }
}
