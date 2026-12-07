//! `AgentController`: the one writer of an agent's document in this instance (issue 121).

use super::document::LiveDocument;
use super::follower::SharedController;
use super::UserController;
use async_trait::async_trait;
use caelumora_domain::agent::{Agent, AgentId, PersonalityId};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::event::EventPublisher;
use caelumora_domain::role::RoleId;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use caelumora_security::{AccessPolicy, SecurityContext};
use caelumora_store::EntityStores;
use std::sync::Arc;

/// The one writer of an agent's document in this instance, shared by all
/// the agent's actors in all sessions (issue 121).
#[derive(Debug)]
pub struct AgentController {
    agent: LiveDocument<Agent>,
    /// The live user who owns the agent, whose roles it acts with (issue
    /// 304); none for an owner that is no user, or is gone.
    owner: Option<Arc<UserController>>,
}

impl AgentController {
    /// The live `agent`, owned by the user `owner` holds, if any. Made by
    /// the `ControllerManager`, which keeps one per agent.
    pub(crate) fn new(
        agent: Agent,
        owner: Option<Arc<UserController>>,
        event_publisher: Arc<dyn EventPublisher>,
        stores: &EntityStores,
        access_policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self {
            agent: LiveDocument::new(
                agent,
                Arc::clone(&stores.agents),
                Arc::clone(&stores.groups),
                access_policy,
                event_publisher,
            ),
            owner,
        }
    }

    /// The agent as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<Agent> {
        self.agent.load()
    }

    pub fn id(&self) -> AgentId {
        *self.agent.address()
    }

    pub fn name(&self) -> String {
        self.agent.load().name.to_string()
    }

    /// Its attributes as stored - who owns it, whom it is shared with -: what is asked of an
    /// agent named in an event, never as the event says, since the sender makes that itself.
    pub(crate) fn security_attributes(&self) -> SecurityAttributes {
        self.agent.load().security_attributes.clone()
    }

    /// The personality the agent is of, which it keeps for good.
    pub(crate) fn personality_id(&self) -> PersonalityId {
        self.agent.load().personality_id
    }

    /// The context the agent acts in, in `channel` of `session`: its owner's
    /// delegate (issue 255), with its owner's roles as they are now, limited
    /// to `limiting_roles` - its personality's (`Personality::limiting_roles`,
    /// issues 179, 304).
    pub fn security_context(
        &self,
        session: SessionId,
        channel: ChannelId,
        limiting_roles: Option<&[RoleId]>,
    ) -> SecurityContext {
        let roles = self.owner.as_ref().map(|owner| owner.load().roles.clone()).unwrap_or_default();
        SecurityContext::of_agent(&self.agent.load(), session, channel)
            .with_roles(roles, limiting_roles.map(<[_]>::to_vec))
    }

    /// Renames the agent on behalf of `ctx` (`UpdateAgent`, asked by the store), as every kind is
    /// renamed (`Writing::rename`, issue 638).
    ///
    /// # Errors
    /// `StoreError::Invalid` if the name is no name, `NameTaken` if another of its kind has it in
    /// its scope, otherwise whatever the store reports, `PermissionDenied` included; it is then
    /// unchanged.
    pub async fn set_name(&self, ctx: &SecurityContext, new_name: &str) -> StoreResult<()> {
        self.agent.write(ctx).await.rename(new_name).await
    }
}

#[async_trait]
impl SharedController for AgentController {
    type Document = Agent;

    fn id(&self) -> AgentId {
        AgentController::id(self)
    }

    async fn reload(&self) -> StoreResult<()> {
        self.agent.take_stored().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::Personality;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::{AllowAllPolicy, Policies};
    use caelumora_store::Persistence;

    #[tokio::test]
    async fn a_renamed_agent_is_stored_first() {
        let personality = make_personality("plain");
        let mut agent = Agent::new(
            ScopedName::new("assistant", Scope::GlobalScope).unwrap(),
            personality.id,
            ActorId::User(UserId::new()),
        );
        let store = Persistence::in_memory();
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let ctx = SecurityContext::default();
        stores.agents.create(&ctx, &mut agent).await.unwrap();
        let policy = Arc::new(AllowAllPolicy::new());
        let controller = AgentController::new(agent.clone(), None, Arc::new(()), &stores, policy);

        controller.set_name(&ctx, "new_name").await.unwrap();

        assert_eq!(controller.name(), "new_name");
        assert_eq!(stores.agents.get(&ctx, agent.id).await.unwrap().name.as_str(), "new_name");
    }

    /// Issue 304: an agent acts with its owner's roles as they are now - a role given or taken
    /// reaches it with the owner's controller - and its personality's limit beside them.
    #[tokio::test]
    async fn an_agent_acts_with_its_owners_roles_as_they_are_now_and_its_limit() {
        use caelumora_domain::role::RoleId;
        use caelumora_domain::user::{User, UserProfile};
        let (staff, hr) = (RoleId::new(), RoleId::new());
        let mut alice = User { roles: vec![staff], ..make_user("alice") };
        let store = Persistence::in_memory();
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        stores.users.create(&system, &mut alice).await.unwrap();
        let owner = Arc::new(UserController::new(
            alice.clone(),
            UserProfile::new(alice.id, None),
            Arc::new(()),
            &stores,
        ));
        let personality = Personality { roles: Some(vec![staff]), ..make_personality("plain") };
        let agent = Agent::new(
            ScopedName::new("assistant", Scope::GlobalScope).unwrap(),
            personality.id,
            ActorId::User(alice.id),
        );
        let policy = Arc::new(AllowAllPolicy::new());
        let controller =
            AgentController::new(agent, Some(Arc::clone(&owner)), Arc::new(()), &stores, policy);
        let (session, channel) = (Default::default(), Default::default());

        let context = controller.security_context(session, channel, personality.limiting_roles());
        assert_eq!(
            (context.principal_id, context.roles.clone(), context.limiting_roles.clone()),
            (ActorId::User(alice.id), vec![staff], Some(vec![staff]))
        );
        alice.roles = vec![staff, hr];
        stores.users.update(&system, &mut alice).await.unwrap();
        owner.reload().await.unwrap();
        let context = controller.security_context(session, channel, personality.limiting_roles());
        assert_eq!(context.roles, [staff, hr], "her roles as they are now");
        assert_eq!(context.limiting_roles, Some(vec![staff]), "limited by its personality still");
    }
}
