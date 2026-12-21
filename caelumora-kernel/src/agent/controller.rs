//! `AgentController`: the one writer of an agent's document in this instance (issue 121).

use crate::user::{UserController, UserManager};
use async_trait::async_trait;
use caelumora_domain::agent::{Agent, AgentId, PersonalityId};
use caelumora_domain::event::EventPublisher;
use caelumora_domain::role::RoleId;
use caelumora_domain::security::{Secured, SecurityAttributes};
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_entity::controller::{ControllerLoader, SharedController};
use caelumora_entity::document::{LiveDocument, NamedGroups};
use caelumora_security::{AccessPolicy, SecurityContext};
use caelumora_store::EntityStore;
use std::sync::Arc;

/// The one writer of an agent's document in this instance, shared by all
/// the agent's actors in all sessions (issue 121).
#[derive(Debug)]
pub struct AgentController {
    agent: LiveDocument<Agent>,
    /// The live user who owns the agent, whose roles it acts with; none for an owner that is no
    /// user, or was gone as it was loaded. An owner deleted after the agent was loaded stays held,
    /// with their roles, while this controller lives.
    owner: Option<Arc<UserController>>,
}

impl AgentController {
    /// The writer of the live `agent`, owned by the user `owner` holds, if any.
    ///
    /// The instance holds one controller per agent, kept by its kind's `SharedControllers`.
    fn new(agent: LiveDocument<Agent>, owner: Option<Arc<UserController>>) -> Self {
        Self { agent, owner }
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
    pub fn security_attributes(&self) -> SecurityAttributes {
        self.agent.load().security_attributes.clone()
    }

    /// The personality the agent is of, which it keeps for good.
    pub fn personality_id(&self) -> PersonalityId {
        self.agent.load().personality_id
    }

    /// The context the agent acts in: its owner's delegate (issue 255), with its owner's roles as
    /// they are now, limited to `limiting_roles` - its personality's
    /// (`Personality::limiting_roles`, issues 179, 304).
    pub fn security_context(&self, limiting_roles: Option<&[RoleId]>) -> SecurityContext {
        let roles = self.owner.as_ref().map(|owner| owner.load().roles.clone()).unwrap_or_default();
        SecurityContext::of_agent(&self.agent.load())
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
    type Shown = Agent;

    fn id(&self) -> AgentId {
        AgentController::id(self)
    }

    fn shown(&self) -> Arc<Agent> {
        self.load()
    }

    async fn reload(&self) -> StoreResult<()> {
        self.agent.take_stored().await
    }
}

/// What the agents' controllers are made of: their store, where their changes are announced, the
/// access policy a change asks ahead of the store, the groups their access lists name, and their
/// owners' controllers.
///
/// An agent acts with its owner's roles, and an owner who is gone leaves it none.
pub(super) struct AgentLoader {
    agents: Arc<dyn EntityStore<Agent>>,
    event_publisher: Arc<dyn EventPublisher>,
    access_policy: Arc<dyn AccessPolicy>,
    groups: Arc<dyn NamedGroups>,
    users: Arc<UserManager>,
}

impl AgentLoader {
    /// The loader of the agents in `agents`, announced through `event_publisher`, asking
    /// `access_policy` ahead of the store.
    ///
    /// `groups` tells of the groups their lists name; their owners' controllers are those of
    /// `users`.
    pub fn new(
        agents: Arc<dyn EntityStore<Agent>>,
        event_publisher: Arc<dyn EventPublisher>,
        access_policy: Arc<dyn AccessPolicy>,
        groups: Arc<dyn NamedGroups>,
        users: Arc<UserManager>,
    ) -> Self {
        Self { agents, event_publisher, access_policy, groups, users }
    }
}

#[async_trait]
impl ControllerLoader<AgentController> for AgentLoader {
    async fn load(&self, id: AgentId) -> StoreResult<AgentController> {
        let system = SecurityContext::system();
        let agent = self.agents.get(&system, id).await?;
        // Its owner's roles are what it acts with: an owner who is gone leaves it none.
        let owner = match agent.owner() {
            Some(owner) => self.users.controller(&system, owner).await.optional()?,
            None => None,
        };
        let document = LiveDocument::new(
            agent,
            Arc::clone(&self.agents),
            Arc::clone(&self.groups),
            Arc::clone(&self.access_policy),
            Arc::clone(&self.event_publisher),
        );
        Ok(AgentController::new(document, owner))
    }
}

/// What tests do with an agent past its manager: make the controller of one that may be stored
/// nowhere.
#[cfg(any(test, feature = "test-support"))]
impl AgentController {
    /// The controller of `agent`, writing it to `stores`, owned by the user `owner` holds, if any.
    ///
    /// It permits all and announces nothing.
    pub fn permitting(
        agent: Agent,
        owner: Option<Arc<UserController>>,
        stores: &caelumora_store::EntityStores,
    ) -> Self {
        use crate::group::GroupManager;
        use caelumora_security::AllowAllPolicy;
        let groups = Arc::new(GroupManager::permitting(stores, Arc::new(())));
        let policy = Arc::new(AllowAllPolicy::new());
        let store = Arc::clone(&stores.agents);
        Self::new(LiveDocument::new(agent, store, groups, policy, Arc::new(())), owner)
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
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};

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
        let controller = AgentController::permitting(agent.clone(), None, &stores);

        controller.set_name(&ctx, "new_name").await.unwrap();

        assert_eq!(controller.name(), "new_name");
        assert_eq!(stores.agents.get(&ctx, agent.id).await.unwrap().name.as_str(), "new_name");
    }

    /// Issue 304: an agent acts with its owner's roles as they are now - a role given or taken
    /// reaches it with the owner's controller - and its personality's limit beside them.
    #[tokio::test]
    async fn an_agent_acts_with_its_owners_roles_as_they_are_now_and_its_limit() {
        use caelumora_domain::role::RoleId;
        use caelumora_domain::user::User;
        let (staff, hr) = (RoleId::new(), RoleId::new());
        let mut alice = User { roles: vec![staff], ..make_user("alice") };
        let store = Persistence::in_memory();
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let system = SecurityContext::system();
        stores.users.create(&system, &mut alice).await.unwrap();
        let users = UserManager::permitting(Vec::new(), &stores, Arc::new(()));
        let owner = users.controller(&system, alice.id).await.unwrap();
        let personality = Personality { roles: Some(vec![staff]), ..make_personality("plain") };
        let agent = Agent::new(
            ScopedName::new("assistant", Scope::GlobalScope).unwrap(),
            personality.id,
            ActorId::User(alice.id),
        );
        let controller = AgentController::permitting(agent, Some(Arc::clone(&owner)), &stores);

        let context = controller.security_context(personality.limiting_roles());
        assert_eq!(
            (context.principal_id, context.roles.clone(), context.limiting_roles.clone()),
            (ActorId::User(alice.id), vec![staff], Some(vec![staff]))
        );
        alice.roles = vec![staff, hr];
        stores.users.update(&system, &mut alice).await.unwrap();
        owner.reload().await.unwrap();
        let context = controller.security_context(personality.limiting_roles());
        assert_eq!(context.roles, [staff, hr], "her roles as they are now");
        assert_eq!(context.limiting_roles, Some(vec![staff]), "limited by its personality still");
    }
}
