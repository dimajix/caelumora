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
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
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
/// The lifecycle of agents purges an agent's controller, then the dependents of agents it binds,
/// and puts an agent into a scope only while the holders of scopes it binds hold it. The lifecycle
/// of personalities announces nothing and guards no holder, since only the seed makes them.
///
/// | Service | Uses | Binds | Provides |
/// |---|---|---|---|
/// | `agents` | `Persistence`, `EventBus`, `Policies`, `UserManager`, `GroupManager` | `dyn Dependent<Agent>`, `dyn ScopeHolders` | `AgentManager`, `Lifecycle<Agent>`, `Lifecycle<Personality>` |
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
                .binds::<dyn Dependent<Agent>>()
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
/// As `Wiring::get` and `Wiring::binding`; if the store of agents or of personalities cannot be
/// opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let agents = persistence.entity_store::<Agent>().map_err(|e| wiring.failed(e))?;
    let personalities = persistence.entity_store::<Personality>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let access_policy = Arc::clone(policies.access_policy());
    let events = wiring.get::<EventBus>()?;
    let controllers = Arc::new(LiveRegistry::default());
    let dependents: Arc<dyn Dependent<Agent>> = Arc::new(wiring.binding::<dyn Dependent<Agent>>()?);
    let holders: Arc<dyn ScopeHolders> = Arc::new(wiring.binding::<dyn ScopeHolders>()?);
    let policy = Arc::clone(&access_policy);
    let lifecycle =
        lifecycle_of_agents(&agents, &events, policy, &controllers, dependents, &holders);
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
    use caelumora_domain::agent::{AgentId, PersonalityId};
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::{StoreError, StoreResult};
    use caelumora_domain::user::UserId;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::MicrokernelBuilder;
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::SecurityContext;
    use caelumora_store::plugin::StorePlugin;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::EntityStores;
    use caelumora_users::plugin::UsersPlugin;
    use std::sync::{Mutex, OnceLock};

    /// What another service is asked by the agents' lifecycle: the agents whose purge reached it,
    /// as a dependent of agents, and the scopes asked of it, as their holders, which refuse each.
    #[derive(Default)]
    struct Recorder {
        purged: Mutex<Vec<AgentId>>,
        asked: Mutex<Vec<Scope>>,
    }

    #[async_trait]
    impl Dependent<Agent> for Recorder {
        async fn purge(&self, agent: &Agent) -> StoreResult<()> {
            self.purged.lock().unwrap().push(agent.id);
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

    /// A service that provides the agents' lifecycle a `Recorder`, as dependent and as holders,
    /// and keeps the manager of agents and the stores it was handed.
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
            let service = ServiceDecl::new("probe", move |wiring| {
                let _ = handed.set((wiring.get::<AgentManager>()?, wiring.get()?));
                let dependent: Arc<dyn Dependent<Agent>> = Arc::<Recorder>::clone(&recorder);
                let holders: Arc<dyn ScopeHolders> = Arc::<Recorder>::clone(&recorder);
                Ok(Provided::new().with(dependent).with(holders))
            });
            builder.service(
                service
                    .uses::<AgentManager>()
                    .uses::<Persistence>()
                    .provides::<dyn Dependent<Agent>>(Reach::SERVICES)
                    .provides::<dyn ScopeHolders>(Reach::SERVICES),
            )
        }
    }

    /// The agents' lifecycle asks the service that provides them the holders of scopes before an
    /// agent is put into one, and purges an agent with the dependents that service provides.
    #[tokio::test]
    async fn the_lifecycle_asks_the_holders_and_purges_the_dependents_the_service_binds() {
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
        let wired = MicrokernelBuilder::new().with_platform(platform).build();
        let _microkernel = wired.expect("the services are made").open().await.unwrap();
        let (agents, persistence) = handed.get().expect("what the probe was handed");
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
        let system = SecurityContext::system();
        assert!(agents.delete(&system, agent.id).await.unwrap(), "deleted");
        assert!(agents.purge(&system, agent.id).await.unwrap(), "purged");
        assert_eq!(*recorder.purged.lock().unwrap(), [agent.id], "with the dependents bound");
    }
}
