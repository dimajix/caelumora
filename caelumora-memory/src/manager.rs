//! `MemoryManager`: the one keeper of agents' memory (issue 518) - it keeps the lifecycle of
//! memories, hands out the writer of each in this instance, one per agent served
//! (`MemoryController`, issue 677), and removes a memory with its agent.

use crate::controller::MemoryController;
use crate::memory::{AgentMemory, AgentMemoryId};
use async_trait::async_trait;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::store::StoreResult;
use caelumora_kernel::behind::KeptBehind;
use caelumora_kernel::event::EventBus;
use caelumora_kernel::lifecycle::Lifecycle;
use caelumora_store::EntityStore;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use tokio::sync::Mutex;

/// The one keeper of agents' memory.
pub(crate) struct MemoryManager {
    /// The memories made, and purged with their agents, each made announced.
    memories: Arc<Lifecycle<AgentMemory>>,
    /// Where a commit to a memory made is announced.
    events: Arc<EventBus>,
    /// The writers of the memories of the agents served since the process started, which hold
    /// their numbers and their locks.
    controllers: Mutex<HashMap<AgentId, Arc<MemoryController>>>,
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
    pub(crate) fn new(
        memories: Lifecycle<AgentMemory>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> Self {
        Self {
            memories: Arc::new(memories),
            events,
            controllers: Mutex::new(HashMap::new()),
            agents: Arc::clone(agents),
        }
    }

    /// The writer of the memory of `agent` in this instance, made once it is first asked for and
    /// kept, as it holds the numbers handed out and the lock of its commits. Handed out without
    /// reading ahead - there is no memory before the first commit -, each read and write asked by
    /// the store in the work's name.
    pub(crate) async fn controller(&self, agent: AgentId) -> Arc<MemoryController> {
        let mut controllers = self.controllers.lock().await;
        let controller = controllers.entry(agent).or_insert_with(|| {
            Arc::new(MemoryController::new(agent, &self.memories, &self.agents, &self.events))
        });
        Arc::clone(controller)
    }
}

/// An agent's memory goes with it: removed, in the kernel's name, when the agent is purged.
#[async_trait]
impl KeptBehind<Agent> for MemoryManager {
    async fn remove_behind(&self, agent: &Agent) -> StoreResult<()> {
        self.controllers.lock().await.remove(&agent.id);
        self.memories.purge_for_good(AgentMemoryId::of(agent.id)).await?;
        Ok(())
    }
}
