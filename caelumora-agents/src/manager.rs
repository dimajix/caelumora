//! `AgentManager`: making, deleting, restoring and purging agents, their lifecycle, and handing out
//! what this instance holds of each.
//!
//! What an agent is, its name, is changed by its `AgentController`, of which there is one per agent
//! in this instance while it is used (`controller`).
//!
//! The `AgentManager` is the owner of the agents on their own, of a user's or a group's scope or
//! the global one, which outlive every session they take part in. It owns those that lie in a
//! session's or a channel's scope too, which go with it (`caelumora_entity::scoped`) by its
//! `Lifecycle`: announced as it announces them, put into a scope only while its holder is there,
//! and purged with their dependents. They leave no channel as they go: they take part only within
//! the scope they lie in (`Scope::admits`).
//!
//! A deleted agent rests in the channels it takes part in: their documents keep it, and they follow
//! its mark instead.

use super::controller::AgentLoader;
use super::{AgentController, AgentError, AgentResult, AgentSpec, LivePersonality};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId, Personality, PersonalityId};
use caelumora_domain::removal::Removal;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_domain::value::name::ScopedName;
use caelumora_entity::controller::SharedControllers;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_entity::scoped::found_or_made;
use caelumora_entity::scoped::ScopeHolders;
use caelumora_events::bus::EventBus;
use caelumora_security::{AccessPolicy, ActionType, Enforcement, Policies, SecurityContext};
use caelumora_store::{EntityStore, StateStore};
use caelumora_users::UserManager;
use std::fmt;
use std::sync::Arc;
use tracing::info;

/// The one owner of agents' lifecycle, from which this instance gets the agents it holds.
pub struct AgentManager {
    /// The lifecycle of agents: each made, deleted, restored and purged by it.
    ///
    /// Each is announced as it is, put into a scope only while its holder is there, and purged with
    /// its dependents. It is shared with the agents' scopes, which go with their holders
    /// (`ScopedEntities`).
    agents: Arc<Lifecycle<Agent>>,
    personalities: Arc<dyn EntityStore<Personality>>,
    access_policy: Arc<dyn AccessPolicy>,
    /// The agents' controllers, which follow the changes made of them elsewhere.
    controllers: SharedControllers<AgentController>,
    /// The personalities of the agents this instance holds.
    live_personalities: LiveRegistry<PersonalityId, LivePersonality>,
}

impl fmt::Debug for AgentManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentManager").finish_non_exhaustive()
    }
}

impl AgentManager {
    /// The manager of the agents `agents` keeps, whose personalities lie in `personalities`.
    ///
    /// Their controllers live in `controllers`, a dependent of `agents`, so that they take in a
    /// deletion or a restoring before it is announced. An agent acts with the roles its owner has
    /// in `users`, and `groups` tells of the groups the access lists name. What changes is
    /// announced as `agents` announces, and the controllers follow `events`; each is handed out as
    /// `policies` let read its agent.
    pub fn new(
        agents: Arc<Lifecycle<Agent>>,
        controllers: Arc<LiveRegistry<AgentId, AgentController>>,
        personalities: Arc<dyn EntityStore<Personality>>,
        users: Arc<UserManager>,
        groups: Arc<dyn NamedGroups>,
        events: Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        let access_policy = Arc::clone(policies.access_policy());
        let subscriptions = events.subscriptions();
        let loader = AgentLoader::new(Arc::clone(&agents), groups, users);
        Self {
            agents,
            personalities,
            access_policy,
            controllers: SharedControllers::new(controllers, loader, policies, subscriptions),
            live_personalities: LiveRegistry::default(),
        }
    }

    /// Whether agent `id` exists, neither deleted nor purged, as stored.
    ///
    /// Asked of the store, not of the controllers: a controller that lives here learns of a
    /// deletion made in this instance before it is announced, but of one another process sharing
    /// the store made from nobody.
    ///
    /// # Errors
    /// Whatever the store reports but that there is none.
    pub async fn exists(&self, id: AgentId) -> StoreResult<bool> {
        let found = self.agents.store().get(&SecurityContext::system(), id).await;
        Ok(found.optional()?.is_some())
    }

    /// The controller of agent `id` in this instance, handed out to `ctx` only if it may read the
    /// agent, as its store asks it (`SharedControllers::controller`).
    ///
    /// The controller is the one its actors hold, or loaded from the store once if none does,
    /// however many ask at the same time. Whoever holds a controller may read through it, and
    /// changes through it what its setters let them.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the agent does not exist, a deleted one included once this
    /// instance took its deletion in (`exists` asks the store), and equally if `ctx` may not read
    /// it; whatever else the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        id: AgentId,
    ) -> StoreResult<Arc<AgentController>> {
        self.controllers.controller(ctx, id).await
    }

    /// Personality `id` as this instance holds it live, one copy while it is used, as a controller
    /// is: what the actors of its agents are built from and answer by.
    ///
    /// Personalities are changed in the store, and no change of one is announced. The personality
    /// is read as stored every time it is asked for, and taken over into the copy that lives, for
    /// every running agent of it. It is read in the system's name, whoever asks.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the personality does not exist, in which case the copy that lives,
    /// if one does, keeps it as it was for the agents that run; or whatever else the store reports.
    pub async fn live_personality(&self, id: PersonalityId) -> StoreResult<Arc<LivePersonality>> {
        let system = SecurityContext::system();
        let read = self.personalities.get(&system, id);
        LivePersonality::shared_in(&self.live_personalities, id, read).await
    }

    /// Makes the agent `spec` asks for on behalf of `context`, whose principal owns it
    /// (`CreateAgent`), and announces it. Making it is asked before anything is read, in
    /// `context`'s name: who may not make the agent learns nothing of the session or the
    /// personality.
    ///
    /// An agent of a session's or a channel's scope goes with it: what lies
    /// there and cannot be deleted by who deletes the session keeps the
    /// session from being deleted (`ScopeNotEmpty`). So only who may read
    /// the session (`GetSession`) - or the channel (`GetChannel`) - puts an
    /// agent there, as only who takes part puts anything else there. Then
    /// the personality is read (`GetPersonality`, issue 221).
    ///
    /// # Errors
    /// `Invalid` for a name that does not fit, `PersonalityOutOfScope` if
    /// the personality lies in a session's or a channel's scope the agent
    /// would not; a `StoreError` - `PermissionDenied` if they may not make
    /// it or not read the personality, `NotFound` if there is no such
    /// session, channel, project or personality they may read, `NameTaken`
    /// if an agent of its name lies in its scope already (issue 250),
    /// `PermissionDenied` also for who may make none - the system among them
    /// (`owner_of_new`, issues 477, 641) -, `Validation` for a scope no agent lies in - a
    /// project's they may read.
    pub async fn create(&self, context: &SecurityContext, spec: AgentSpec) -> AgentResult<Agent> {
        let AgentSpec { name, scope, personality_id } = spec;
        let owner = self.agents.store().owner_of_new(context)?;
        let mut agent = Agent::new(ScopedName::new(&name, scope)?, personality_id, owner);
        self.agents.require_creatable(context, &agent).await?;
        let personality = self.personalities.get(context, personality_id).await?;
        if !personality.name.scope.admits(&agent.name.scope) {
            return Err(AgentError::PersonalityOutOfScope(personality.name.name));
        }
        self.agents.create(context, &mut agent).await?;
        info!(agent = %agent.id, by = %context.caller_id, "Agent created");
        Ok(agent)
    }

    /// The agent of the name `spec` asks for in exactly its scope (issue 178), among those
    /// `context` may read, if it has the personality `spec` names; else a new one, made as `create`
    /// makes it - with whether it was made. One of that name in another scope is not it: from where
    /// it is asked for, the new one shadows it. One made by another meanwhile is looked up once
    /// more (`found_or_made`, issue 250).
    ///
    /// # Errors
    /// `OfAnotherPersonality` if the one of its name has another personality, `Invalid` for a name
    /// that does not fit; what `create` reports - `NameTaken` if the one of its name lies where
    /// `context` may not read it -; whatever else the store reports.
    pub async fn find_or_create(
        &self,
        context: &SecurityContext,
        spec: &AgentSpec,
    ) -> AgentResult<(Agent, bool)> {
        let name = ScopedName::new(&spec.name, spec.scope.clone())?;
        found_or_made(
            || async {
                match self.agents.store().find_by_name(context, &name).await.optional()? {
                    Some(found) if found.personality_id == spec.personality_id => Ok(Some(found)),
                    Some(_) => Err(AgentError::OfAnotherPersonality(name.name.clone())),
                    None => Ok(None),
                }
            },
            || self.create(context, spec.clone()),
            |e| matches!(e, AgentError::Store(StoreError::NameTaken { .. })),
        )
        .await
    }

    /// Deletes agent `id` on behalf of `context` (issues 164, 314): marked
    /// deleted, with its state kept until it is purged. Asked about before
    /// anything happens (`DeleteAgent`). `false` if there was none the
    /// caller could see.
    ///
    /// The channels it takes part in keep it: it rests in them, without an actor, and is shown as a
    /// former participant until it is restored; what it said stays in the histories.
    ///
    /// # Errors
    /// `StoreError::PermissionDenied` if they may read it but not delete
    /// it, or whatever else the store reports.
    pub async fn delete(&self, context: &SecurityContext, id: AgentId) -> AgentResult<bool> {
        let Some(agent) = self.agents.store().get(context, id).await.optional()? else {
            return Ok(false);
        };
        self.access_policy
            .require(
                context,
                ActionType::delete(Agent::KIND, &agent.security_attributes),
                StoreError::PermissionDenied,
            )
            .await?;
        if !self.agents.delete(context, &agent, &Removal::now(context.caller_id)).await? {
            return Ok(false);
        }
        info!(agent = %id, by = %context.caller_id, "Agent deleted");
        Ok(true)
    }

    /// Restores the deleted agent `id` on behalf of `context` (issues 164,
    /// 314): its mark taken away, with its state, if what holds its scope is
    /// still there (issue 458). It takes part again in every channel it
    /// rested in. Returns the agent as it is restored.
    ///
    /// # Errors
    /// `NotFound` if there is no such deleted agent, `context` may not see
    /// it or its purge is begun (issue 492), or if what holds its scope is
    /// gone, `StoreError::PermissionDenied`
    /// if they may but not restore it, `StoreError::NameTaken` if another
    /// agent took its name in its scope meanwhile (issue 250).
    pub async fn restore(&self, context: &SecurityContext, id: AgentId) -> AgentResult<Agent> {
        let agent = self.agents.restore(context, id).await?;
        info!(agent = %id, by = %context.caller_id, "Agent restored");
        Ok(agent)
    }

    /// Removes the deleted agent `id` for good on behalf of `context`, its dependents first, in the
    /// order of every purge of an entity with dependents (`Lifecycle::purge`).
    ///
    /// Only what was deleted is purged;
    /// the store asks `Purge`. A dependent that cannot be purged leaves the agent deleted, its
    /// purge begun, so that the next purge tries again. Announces nothing, as no purge does. What
    /// it said stays in the channels' histories, by an agent that no longer exists; the channels it
    /// rested in show it as a former participant, without when it left. `false` if there was
    /// nothing deleted the caller could see.
    ///
    /// # Errors
    /// `StoreError::PermissionDenied` if they may see it but not purge it, or whatever else the
    /// stores report.
    pub async fn purge(&self, context: &SecurityContext, id: AgentId) -> AgentResult<bool> {
        let purged = self.agents.purge(context, id).await?;
        if purged {
            info!(agent = %id, by = %context.caller_id, "Agent purged");
        }
        Ok(purged)
    }
}

/// The lifecycle of the agents in `store`, announced on `events` and asking `policy`.
///
/// It purges an agent with its controller in `controllers` first, which takes in a deletion or a
/// restoring before anyone else learns of it, then with its states in `states`, then with
/// `dependents`, in their order; it puts an agent into a scope only while `holders` hold it.
pub(crate) fn lifecycle_of_agents(
    store: &Arc<dyn EntityStore<Agent>>,
    events: &Arc<EventBus>,
    policy: Arc<dyn AccessPolicy>,
    controllers: &Arc<LiveRegistry<AgentId, AgentController>>,
    states: Arc<dyn StateStore>,
    dependents: Vec<Arc<dyn Dependent<Agent>>>,
    holders: &Arc<dyn ScopeHolders>,
) -> Lifecycle<Agent> {
    let live: Arc<dyn Dependent<Agent>> =
        Arc::<LiveRegistry<AgentId, AgentController>>::clone(controllers);
    let states: Arc<dyn Dependent<Agent>> = Arc::new(States(states));
    let announcing = Arc::<EventBus>::clone(events);
    let dependents = [live, states].into_iter().chain(dependents).collect();
    Lifecycle::new(store, announcing, policy).with_dependents(dependents).guarded(holders)
}

/// The state store, as a dependent of agents: it keeps an agent's states in every channel.
struct States(Arc<dyn StateStore>);

#[async_trait]
impl Dependent<Agent> for States {
    async fn purge(&self, agent: &Agent) -> StoreResult<()> {
        self.0.delete_held_by(ActorId::Agent(agent.id)).await
    }
}

/// The manager tests make on its own.
#[cfg(any(test, feature = "test-support"))]
impl AgentManager {
    /// The manager of the agents in `stores`, their states in `states`, each put into a scope only
    /// while `holders` hold it, following `events` and asking `policies`, as the manager of their
    /// owners does. Of the groups the access lists name, everything is permitted.
    pub fn in_stores(
        stores: &caelumora_store::EntityStores,
        states: Arc<dyn StateStore>,
        events: &Arc<EventBus>,
        policies: &Policies,
        holders: &Arc<dyn ScopeHolders>,
    ) -> Self {
        use caelumora_groups::GroupManager;
        let policy = Arc::clone(policies.access_policy());
        let controllers = Arc::new(LiveRegistry::default());
        let agents = &stores.agents;
        let agents =
            lifecycle_of_agents(agents, events, policy, &controllers, states, Vec::new(), holders);
        let agents = Arc::new(agents);
        let users = Arc::new(UserManager::in_stores(stores, events, policies));
        let announcing = Arc::<EventBus>::clone(events);
        let groups = Arc::new(GroupManager::permitting(stores, announcing));
        let personalities = Arc::clone(&stores.personalities);
        Self::new(agents, controllers, personalities, users, groups, Arc::clone(events), policies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::event::{EventPublisher, GlobalEvent};
    use caelumora_domain::role::RoleId;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::{User, UserId, UserUpdateEvent};
    use caelumora_domain::value::name::Name;
    use caelumora_entity::controller::SharedController;
    use caelumora_entity::testing::UniversalHolders;
    use caelumora_security::OwnershipPolicy;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStores, Persistence};
    use std::time::Duration;
    use tokio::time;

    /// A manager of agents in the stores of `policies`, with those stores and the bus it follows.
    fn manager_checked_by(policies: &Policies) -> (EntityStores, Arc<EventBus>, AgentManager) {
        let persistence = Persistence::in_memory(policies.clone());
        let stores = EntityStores::open(&persistence).unwrap();
        let bus = Arc::new(EventBus::new(policies));
        let holders: Arc<dyn ScopeHolders> = Arc::new(UniversalHolders);
        let states = persistence.state_store();
        let manager = AgentManager::in_stores(&stores, states, &bus, policies, &holders);
        (stores, bus, manager)
    }

    /// A manager of agents in memory, permitting all, with its stores and the bus it follows.
    fn manager() -> (EntityStores, Arc<EventBus>, AgentManager) {
        manager_checked_by(&Policies::permitting_all())
    }

    /// An agent of a user of its own, stored in `stores`.
    async fn agent_in(stores: &EntityStores) -> Agent {
        let owner = ActorId::User(UserId::new());
        stored_agent(stores, "helper", make_personality("plain"), owner).await
    }

    /// A controller is handed out only to whom may read its agent, as its store asks it: at every
    /// hand-out, also of one that lives already.
    #[tokio::test]
    async fn a_controller_is_handed_out_to_whom_may_read_its_agent() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let (stores, _, manager) = manager_checked_by(&policies);
        let agent = agent_in(&stores).await;
        let owner = SecurityContext::new(agent.security_attributes.owner_id);
        let stranger = SecurityContext::new(ActorId::User(UserId::new()));

        let hers = manager.controller(&owner, agent.id).await;
        assert!(hers.is_ok(), "its owner reads it");
        let refused = manager.controller(&stranger, agent.id).await;
        assert!(
            matches!(refused, Err(StoreError::NotFound { .. })),
            "a stranger finds none, though it lives"
        );
    }

    /// An agent exists until it is deleted, as stored, also while this instance holds its
    /// controller.
    #[tokio::test]
    async fn an_agent_exists_until_it_is_deleted() {
        let (stores, _, manager) = manager();
        let agent = agent_in(&stores).await;
        let system = SecurityContext::system();
        let held = manager.controller(&system, agent.id).await.unwrap();

        assert!(manager.exists(agent.id).await.unwrap(), "there");
        assert!(manager.delete(&system, agent.id).await.unwrap());
        assert!(!manager.exists(agent.id).await.unwrap(), "deleted, though {held:?} is held");
        assert!(!manager.exists(AgentId::new()).await.unwrap(), "never made");
    }

    /// A deleted agent's controller is handed out to nobody as soon as it is deleted, though it is
    /// held, and knows it is deleted; restored, it is handed out again, the same one.
    #[tokio::test]
    async fn a_deleted_agents_controller_is_handed_out_to_nobody_at_once() {
        let (stores, _, manager) = manager();
        let agent = agent_in(&stores).await;
        let system = SecurityContext::system();
        let held = manager.controller(&system, agent.id).await.unwrap();

        assert!(manager.delete(&system, agent.id).await.unwrap(), "deleted");
        let refused = manager.controller(&system, agent.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though it is held");
        assert!(held.is_deleted(), "it knows");

        manager.restore(&system, agent.id).await.unwrap();
        let again = manager.controller(&system, agent.id).await.unwrap();
        assert!(Arc::ptr_eq(&again, &held), "the one that lives");
    }

    #[tokio::test]
    async fn an_agent_has_one_controller_in_the_instance_while_it_is_used() {
        let (stores, _, manager) = manager();
        let agent = agent_in(&stores).await;

        let first = manager.controller(&SecurityContext::system(), agent.id).await.unwrap();
        assert!(
            Arc::ptr_eq(
                &first,
                &manager.controller(&SecurityContext::system(), agent.id).await.unwrap()
            ),
            "every session gets the same agent controller"
        );

        // Nobody uses it any more: the next one is loaded again, as stored now.
        drop(first);
        let mut renamed = agent.clone();
        renamed.name.name = Name::new("renamed").unwrap();
        stores.agents.update(&SecurityContext::system(), &mut renamed).await.unwrap();
        assert_eq!(
            manager.controller(&SecurityContext::system(), agent.id).await.unwrap().name(),
            "renamed"
        );

        let gone = manager.controller(&SecurityContext::system(), AgentId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "an agent that does not exist has none, got {gone:?}"
        );
    }

    /// Changes whose announcements were lost on the bus are read again as stored.
    #[tokio::test]
    async fn changes_whose_announcements_were_lost_are_read_again() {
        let (stores, bus, manager) = manager();
        let agent = agent_in(&stores).await;
        let system = SecurityContext::system();
        let controller = manager.controller(&system, agent.id).await.unwrap();

        // Changed in the store, as elsewhere, and not announced here.
        let mut renamed = agent.clone();
        renamed.name.name = Name::new("renamed").unwrap();
        stores.agents.update(&system, &mut renamed).await.unwrap();
        // Published before the follower runs again: it falls behind.
        bus.publish_past_capacity(&GlobalEvent::created::<Session>(&SessionId::new()));

        eventually(Duration::from_secs(2), "the name is taken over", async || {
            (controller.name() == "renamed").then_some(())
        })
        .await;
    }

    #[tokio::test]
    async fn an_announced_change_of_an_agent_reaches_its_live_controller() {
        let (stores, bus, manager) = manager();
        let agent = agent_in(&stores).await;
        let system = SecurityContext::system();
        let controller = manager.controller(&system, agent.id).await.unwrap();

        // Stored and announced, as another instance would.
        let elsewhere = Name::new("from elsewhere").unwrap();
        let mut renamed = Agent::clone(&controller.load());
        renamed.name.name = elsewhere.clone();
        stores.agents.update(&system, &mut renamed).await.unwrap();
        let event = GlobalEvent::renamed::<Agent>(&agent.id, &elsewhere);
        bus.publish(event, SecurityAttributes::systems());

        eventually(Duration::from_secs(2), "the name is taken over", async || {
            (controller.name() == "from elsewhere").then_some(())
        })
        .await;
    }

    #[tokio::test]
    async fn a_change_made_here_is_not_undone_when_its_announcement_comes_back() {
        let (stores, _, manager) = manager();
        let agent = agent_in(&stores).await;
        let controller = manager.controller(&SecurityContext::system(), agent.id).await.unwrap();

        controller.set_name(&SecurityContext::system(), "first").await.unwrap();
        controller.set_name(&SecurityContext::system(), "second").await.unwrap();
        // Both announcements come back through the follower, which reads
        // the agent anew as stored each time: the last name stays.
        time::sleep(Duration::from_millis(50)).await;
        assert_eq!(controller.name(), "second");
    }

    /// An owner's controller loaded for their agent alone, before anyone asked for a user, follows
    /// too: the agent acts with the roles announced afterwards.
    #[tokio::test]
    async fn an_agent_handed_out_first_acts_with_the_roles_its_owner_is_given_later() {
        let (stores, bus, manager) = manager();
        let system = SecurityContext::system();
        let mut alice = make_user("alice");
        stores.users.create(&system, &mut alice).await.unwrap();
        let personality = make_personality("plain");
        let agent = stored_agent(&stores, "helper", personality, ActorId::User(alice.id)).await;
        let agent = manager.controller(&system, agent.id).await.unwrap();
        assert_eq!(agent.security_context(None).roles, [], "none yet");

        alice.roles = vec![RoleId::new()];
        stores.users.update(&system, &mut alice).await.unwrap();
        let given = UserUpdateEvent::RolesChanged(alice.roles.clone());
        let given = GlobalEvent::updated::<User>(&alice.id, &given);
        bus.publish(given, SecurityAttributes::systems());

        eventually(Duration::from_secs(2), "it has her roles", async || {
            (agent.security_context(None).roles == alice.roles).then_some(())
        })
        .await;
    }

    /// The actors of a personality's agents answer from one copy of it, which takes in what is
    /// stored whenever it is asked for.
    #[tokio::test]
    async fn a_personality_has_one_copy_in_the_instance_while_it_is_used() {
        let (stores, _, manager) = manager();
        let agent = agent_in(&stores).await;
        let system = SecurityContext::system();

        let first = manager.live_personality(agent.personality_id).await.unwrap();
        assert!(
            Arc::ptr_eq(&first, &manager.live_personality(agent.personality_id).await.unwrap()),
            "every agent of it gets the same copy"
        );

        let mut narrowed = Personality::clone(&first.load());
        narrowed.roles = Some(vec![RoleId::new()]);
        stores.personalities.update(&system, &mut narrowed).await.unwrap();
        assert_eq!(first.load().roles, None, "not taken in by itself");
        manager.live_personality(agent.personality_id).await.unwrap();
        assert_eq!(
            first.load().roles,
            narrowed.roles,
            "taken in when asked for, for all that hold it"
        );

        stores
            .personalities
            .delete(&system, agent.personality_id, &Removal::now(system.caller_id))
            .await
            .unwrap();
        let deleted = manager.live_personality(agent.personality_id).await;
        assert!(
            matches!(deleted, Err(StoreError::NotFound { .. })),
            "a deleted one is not handed out, got {deleted:?}"
        );
        assert_eq!(first.load().roles, narrowed.roles, "but kept for those that hold it");

        let gone = manager.live_personality(PersonalityId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "a personality that does not exist has none, got {gone:?}"
        );
    }
}
