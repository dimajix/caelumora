//! `MemoryManager`: the one keeper of agents' memory.
//!
//! It keeps the lifecycle of memories, hands out the writer of each in this instance, one per agent
//! served (`MemoryController`), and removes a memory with its agent.

use crate::controller::MemoryController;
use async_trait::async_trait;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::store::StoreResult;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_events::bus::EventBus;
use caelumora_memory_domain::memory::{AgentMemory, AgentMemoryId};
use caelumora_store::EntityStore;
use std::convert::Infallible;
use std::fmt;
use std::future;
use std::sync::Arc;

/// The one keeper of agents' memory.
pub(crate) struct MemoryManager {
    /// The memories made, and purged with their agents, each made announced.
    memories: Arc<Lifecycle<AgentMemory>>,
    /// Where a write to a memory made is announced.
    events: Arc<EventBus>,
    /// The writers of the memories that are in use, by agent.
    controllers: LiveRegistry<AgentId, MemoryController>,
    /// The agents, whose owners their memories belong to.
    agents: Arc<dyn EntityStore<Agent>>,
}

impl fmt::Debug for MemoryManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryManager").finish_non_exhaustive()
    }
}

impl MemoryManager {
    /// The keeper of the memories `memories` holds, of the agents `agents` holds, announcing what
    /// it stores on `events`.
    pub fn new(
        memories: Lifecycle<AgentMemory>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> Self {
        Self {
            memories: Arc::new(memories),
            events,
            controllers: LiveRegistry::default(),
            agents: Arc::clone(agents),
        }
    }

    /// The writer of the memory of `agent` in this instance: the one in use, or one made anew.
    ///
    /// It is handed out without reading ahead, since there is no memory before the first write.
    /// The store asks each read and write in the work's name.
    pub async fn controller(&self, agent: AgentId) -> Arc<MemoryController> {
        let made = || {
            let controller =
                MemoryController::new(agent, &self.memories, &self.agents, &self.events);
            future::ready(Ok::<_, Infallible>(controller))
        };
        let Ok(controller) = self.controllers.get_or_load(agent, made).await;
        controller
    }
}

/// An agent's memory goes with it: removed, in the system's name, when the agent is purged.
#[async_trait]
impl Dependent<Agent> for MemoryManager {
    async fn purge(&self, agent: &Agent) -> StoreResult<()> {
        self.memories.purge_for_good(AgentMemoryId::of(agent.id)).await?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_security::{Policies, SecurityContext};
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStores, Persistence};

    /// The keeper of the memories `memories` holds, of the agents `agents` holds, announcing on
    /// `events`, by a lifecycle of its own.
    pub(crate) fn keeper(
        memories: &Arc<dyn EntityStore<AgentMemory>>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> MemoryManager {
        let lifecycle = Lifecycle::permitting(memories, Arc::<EventBus>::clone(&events));
        MemoryManager::new(lifecycle, agents, events)
    }

    /// The memories and the agents of one store under `policies`, with an agent of `owner` among
    /// them.
    pub(crate) async fn with_agent_of(
        owner: ActorId,
        policies: &Policies,
    ) -> (Arc<dyn EntityStore<AgentMemory>>, Arc<dyn EntityStore<Agent>>, AgentId) {
        let persistence = Persistence::in_memory(policies.clone());
        let stores = EntityStores::open(&persistence).unwrap();
        let agent = stored_agent(&stores, "helper", make_personality("plain"), owner).await;
        let memories = persistence.entity_store::<AgentMemory>().unwrap();
        (memories, stores.agents, agent.id)
    }

    /// The context of the work of `agent`, acting for `owner`.
    pub(crate) fn work_of(agent: AgentId, owner: ActorId) -> SecurityContext {
        SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{keeper, with_agent_of, work_of};
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::user::UserId;
    use caelumora_memory_domain::memory::MemoryId;
    use caelumora_security::Policies;

    /// The writer of a memory is shared while it is in use, and made anew once nobody holds it,
    /// counting on from the numbers it reserved.
    #[tokio::test]
    async fn a_writer_nobody_holds_is_made_anew_and_counts_on() {
        let policies = Policies::permitting_all();
        let owner = ActorId::User(UserId::new());
        let (memories, agents, agent) = with_agent_of(owner, &policies).await;
        let manager = keeper(&memories, &agents, Arc::new(EventBus::new(&policies)));
        let context = work_of(agent, owner);

        let first = manager.controller(agent).await;
        let again = manager.controller(agent).await;
        assert!(Arc::ptr_eq(&first, &again), "shared while in use");
        let reserved = first.reserve_id(&context).await.unwrap();
        assert_eq!(reserved, MemoryId(1), "the first number");
        let gone = Arc::downgrade(&first);
        drop((first, again));
        let anew = manager.controller(agent).await;

        assert!(gone.upgrade().is_none(), "not kept once nobody holds it");
        assert_eq!(anew.reserve_id(&context).await.unwrap(), MemoryId(2), "counts on");
    }
}
