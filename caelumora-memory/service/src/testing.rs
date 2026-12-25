//! What the tests of agents' memory share, behind the feature `test-support` as the kernel's
//! `testing` is.
//!
//! In the world of the security suite: what an agent remembers, as it is stored.

use caelumora_domain::agent::AgentId;
use caelumora_kernel::testing::World;
use caelumora_memory_domain::memory::{AgentMemory, AgentMemoryId, Memory};

/// What `agent` remembers as it is stored, read as the system; nothing stored, nothing.
pub async fn stored(world: &World, agent: AgentId) -> Vec<Memory> {
    let memories = world.entity_store::<AgentMemory>();
    match memories.get(&World::system(), AgentMemoryId::of(agent)).await {
        Ok(memory) => memory.ledger.current(),
        Err(_) => Vec::new(),
    }
}
