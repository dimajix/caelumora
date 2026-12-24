//! A group as a viewer reaches it (issue 286): a team its owner keeps or
//! someone belongs to, or the participants of a session or channel they
//! read. A node decides nothing: whoever changes it asks again.

use crate::session::view::{EntityView, Views};
use async_trait::async_trait;
use caelumora_api::reader::ViewResult;
use caelumora_domain::group::{Group, GroupField, GroupId};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::Scope;
use caelumora_domain::snapshot::GroupSnapshot;
use caelumora_security::{AccessQuestions, Verb};
use caelumora_store::EntityStore;

/// The node of a group the viewer may read.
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

    /// The group as the viewer sees it; its members called by their names, as the views call
    /// every actor (`Views::name_of`) - who belongs to a group one reads is no secret.
    pub async fn snapshot(&self) -> GroupSnapshot {
        let mut members = Vec::with_capacity(self.group.members.len());
        for member in &self.group.members {
            members.push((*member, self.views.name_of(*member).await));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::session::view::testing::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::Participant;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::user::testing::make_user;
    use caelumora_security::SecurityContext;
    use caelumora_store::testing::record_users;
    use std::slice;

    /// Issue 640: a group's members are called as the views call every actor - an agent deleted
    /// meanwhile by the name it had, as where it took part.
    #[tokio::test]
    async fn a_groups_members_are_called_by_the_names_they_have_or_had() {
        let kernel = owned_kernel(Default::default());
        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let mut session = make_session("hers", alice.id);
        session.participants = record_users(stores, &[&alice]).await;
        session.participants.push(Participant::Agent(helper.id));
        let mut channel = main_channel(&session);
        let session = stored(&kernel, session, slice::from_mut(&mut channel)).await;
        let system = SecurityContext::system();
        stores.agents.delete(&system, helper.id, &Removal::now(system.caller_id)).await.unwrap();

        let views = kernel.views(as_user(alice.id));
        let group = views.entity::<GroupView>(GroupId::of_session(session.id)).await.unwrap();
        assert_eq!(
            group.snapshot().await.members,
            [
                (ActorId::User(alice.id), Some("alice".to_string())),
                (ActorId::Agent(helper.id), Some("Helper".to_string())),
            ],
            "the deleted agent by the name it had"
        );
    }
}
