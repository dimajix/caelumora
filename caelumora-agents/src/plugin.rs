//! How the agents are joined to a program: as the service `agents` of the microkernel, which makes
//! their manager over the lifecycle of agents.

use crate::manager::lifecycle_of_agents;
use crate::AgentManager;
use caelumora_domain::agent::{Agent, Personality};
use caelumora_entity::dependent::Dependent;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_entity::scoped::ScopeHolders;
use caelumora_events::bus::EventBus;
use caelumora_groups::GroupManager;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Trust, Wiring, WiringError,
};
use caelumora_security::Policies;
use caelumora_store::Persistence;
use caelumora_users::UserManager;
use std::sync::Arc;

/// The name of the service of the agents.
const AGENTS: &str = "agents";

/// The service `agents`: the manager of the agents over their lifecycle, which it provides with the
/// lifecycle of personalities, so that what lies in a scope goes with its holder.
///
/// The lifecycle of agents purges an agent's controller, then its states in the state store, then
/// the dependents of agents it collects, in the order of their plugins; it puts an agent into a
/// scope only while the holders of scopes it binds hold it. A dependent of agents is made before
/// the agents are, so that it uses nothing made of them. The lifecycle of personalities announces
/// nothing and guards no holder, since only the seed makes them.
///
/// | Service | Uses | Collects | Binds | Provides |
/// |---|---|---|---|---|
/// | `agents` | `Persistence`, `EventBus`, `Policies`, `UserManager`, `GroupManager` | `dyn Dependent<Agent>` | `dyn ScopeHolders` | `AgentManager`, `Lifecycle<Agent>`, `Lifecycle<Personality>` |
#[derive(Debug)]
pub struct AgentsPlugin;

impl Plugin for AgentsPlugin {
    fn name(&self) -> &'static str {
        "agents"
    }

    /// Registers the service `agents`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(AGENTS, made)
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<UserManager>()
                .uses::<GroupManager>()
                .collects::<dyn Dependent<Agent>>(&[Trust::Platform])
                .binds::<dyn ScopeHolders>()
                .provides::<AgentManager>(Reach::SERVICES)
                .provides::<Lifecycle<Agent>>(Reach::SERVICES)
                .provides::<Lifecycle<Personality>>(Reach::SERVICES),
        )
    }
}

/// The agents and personalities kept in the stores the wiring hands, by lifecycles asking its
/// policies; that of agents announced on its event bus. The manager asks its users and groups.
///
/// # Errors
/// As `Wiring::get`, `collected` and `binding`; if the store of agents or of personalities cannot
/// be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let agents = persistence.entity_store::<Agent>().map_err(|e| wiring.failed(e))?;
    let personalities = persistence.entity_store::<Personality>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let access_policy = Arc::clone(policies.access_policy());
    let events = wiring.get::<EventBus>()?;
    let controllers = Arc::new(LiveRegistry::default());
    let states = persistence.state_store();
    let collected = wiring.collected::<dyn Dependent<Agent>>()?;
    let dependents = collected.into_iter().map(|dependent| dependent.value).collect();
    let holders: Arc<dyn ScopeHolders> = Arc::new(wiring.binding::<dyn ScopeHolders>()?);
    let policy = Arc::clone(&access_policy);
    let lifecycle =
        lifecycle_of_agents(&agents, &events, policy, &controllers, states, dependents, &holders);
    let lifecycle = Arc::new(lifecycle);
    let of_personalities = Arc::new(Lifecycle::new(&personalities, Arc::new(()), access_policy));
    let groups: Arc<dyn NamedGroups> = wiring.get::<GroupManager>()?;
    let users = wiring.get::<UserManager>()?;
    let lifecycle_of_manager = Arc::clone(&lifecycle);
    let manager = AgentManager::new(
        lifecycle_of_manager,
        controllers,
        personalities,
        users,
        groups,
        events,
        &policies,
    );
    Ok(Provided::new().with(Arc::new(manager)).with(lifecycle).with(of_personalities))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentSpec;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{AgentChannelState, AgentId, PersonalityId};
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::{StoreError, StoreResult};
    use caelumora_domain::turn::TurnState;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::Work;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::{MicrokernelBuilder, Sections};
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::SecurityContext;
    use caelumora_store::plugin::StorePlugin;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStores, StateStore};
    use caelumora_users::plugin::UsersPlugin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    /// What another service is asked by the agents' lifecycle: the agents whose purge reached it,
    /// with whether their state in `channel` was gone by then, as a dependent of agents, which
    /// fails while `failing` is set; and the scopes asked of it, as their holders, which refuse
    /// each.
    struct Recorder {
        states: OnceLock<Arc<dyn StateStore>>,
        channel: ChannelId,
        failing: AtomicBool,
        purged: Mutex<Vec<(AgentId, bool)>>,
        asked: Mutex<Vec<Scope>>,
    }

    impl Default for Recorder {
        fn default() -> Self {
            Self {
                states: OnceLock::new(),
                channel: ChannelId::new(),
                failing: AtomicBool::new(true),
                purged: Mutex::new(Vec::new()),
                asked: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl Dependent<Agent> for Recorder {
        async fn purge(&self, agent: &Agent) -> StoreResult<()> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("not now".to_string()));
            }
            let states = self.states.get().expect("the state store is handed before a purge");
            let state = states.get::<AgentChannelState>((agent.id, self.channel)).await?;
            self.purged.lock().unwrap().push((agent.id, state.is_none()));
            Ok(())
        }
    }

    #[async_trait]
    impl ScopeHolders for Recorder {
        async fn require_held(&self, _: &SecurityContext, scope: &Scope) -> StoreResult<()> {
            self.asked.lock().unwrap().push(scope.clone());
            Err(StoreError::NotFound { entity: "session", id: "held by nobody".to_string() })
        }
    }

    /// The services that provide the agents' lifecycle a `Recorder`: `dependent`, given it as a
    /// dependent of agents, and `probe` as the holders of scopes, which keeps the manager of agents
    /// and the stores it was handed.
    #[derive(Default)]
    struct Probe {
        recorder: Arc<Recorder>,
        handed: Arc<OnceLock<(Arc<AgentManager>, Arc<Persistence>)>>,
    }

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let (recorder, handed) = (Arc::clone(&self.recorder), Arc::clone(&self.handed));
            let dependent: Arc<dyn Dependent<Agent>> = Arc::<Recorder>::clone(&recorder);
            builder.service(ServiceDecl::given("dependent").offers(dependent, Reach::SERVICES))?;
            let service = ServiceDecl::new("probe", move |wiring| {
                let _ = handed.set((wiring.get::<AgentManager>()?, wiring.get()?));
                let holders: Arc<dyn ScopeHolders> = Arc::<Recorder>::clone(&recorder);
                Ok(Provided::new().with(holders))
            });
            builder.service(
                service
                    .uses::<AgentManager>()
                    .uses::<Persistence>()
                    .provides::<dyn ScopeHolders>(Reach::SERVICES),
            )
        }
    }

    /// The agents' lifecycle asks the service that provides them the holders of scopes before an
    /// agent is put into one, and purges an agent with the dependents of agents it collects, after
    /// the agent's states. Where one cannot be purged, the agent stays deleted, and the next purge
    /// tries again.
    #[tokio::test]
    async fn the_lifecycle_asks_the_holders_and_purges_the_dependents_it_collects() {
        let config = AppConfig::default();
        let probe = Probe::default();
        let (recorder, handed) = (Arc::clone(&probe.recorder), Arc::clone(&probe.handed));
        let platform: Vec<Arc<dyn Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::new(&config)),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(StorePlugin::new(config.persistence.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(AgentsPlugin),
            Arc::new(probe),
        ];
        let wired = MicrokernelBuilder::new(Sections::default()).with_platform(platform).build();
        let _microkernel = wired.expect("the services are made").open().await.unwrap();
        let (agents, persistence) = handed.get().expect("what the probe was handed");
        let states = persistence.state_store();
        assert!(recorder.states.set(Arc::clone(&states)).is_ok(), "handed once");
        let owner = SecurityContext::new(ActorId::User(UserId::new()));
        let in_a_session = Scope::SessionScope { session_id: SessionId::new() };
        let spec = AgentSpec {
            name: "helper".to_string(),
            scope: in_a_session.clone(),
            personality_id: PersonalityId::new(),
        };

        let refused = agents.create(&owner, spec).await;
        assert!(refused.is_err(), "not where no holder holds its scope: {refused:?}");
        assert_eq!(*recorder.asked.lock().unwrap(), [in_a_session], "asked of the holders");

        let stores = EntityStores::open(persistence).unwrap();
        let personality = make_personality("plain");
        let agent = stored_agent(&stores, "helper", personality, owner.caller_id).await;
        let mut state = AgentChannelState::default();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        state.threads.entry(ThreadId::default()).or_default().turn =
            Some(TurnState { work, ..TurnState::default() });
        states.put((agent.id, recorder.channel), &mut state).await.unwrap();
        let system = SecurityContext::system();
        assert!(agents.delete(&system, agent.id).await.unwrap(), "deleted");

        agents.purge(&system, agent.id).await.expect_err("its dependent cannot be purged");
        assert!(recorder.purged.lock().unwrap().is_empty(), "nothing purged");
        let deleted = stores.agents.get_deleted(&system, agent.id).await;
        assert!(deleted.is_ok(), "the agent stays deleted: {deleted:?}");

        recorder.failing.store(false, Ordering::SeqCst);
        assert!(agents.purge(&system, agent.id).await.unwrap(), "purged the second time");
        let purged = recorder.purged.lock().unwrap().clone();
        assert_eq!(purged, [(agent.id, true)], "with the dependents collected, after its state");
    }
}
