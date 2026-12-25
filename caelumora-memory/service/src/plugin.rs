//! How an agent's memory is joined to a program: as the service `memory` of the microkernel, which
//! makes the `MemoryManager` (`MemoryPlugin`).
//!
//! It offers the kernel the `MemoryReader` and the `MemoryWriter` bound to the views of an agent's
//! work, the writer committing what a turn staged of the memory, and the manager as a dependent of
//! agents.

use crate::manager::MemoryManager;
use crate::view::{WorkMemoryReader, WorkMemoryWriter};
use caelumora_domain::agent::Agent;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_events::bus::EventBus;
use caelumora_kernel::kernel::WorkExtensions;
use caelumora_memory_domain::extension::{MemoryReader, MemoryWriter};
use caelumora_memory_domain::memory::{AgentMemory, MemoryChange};
use caelumora_memory_domain::MEMORY;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The service `memory`: the manager of agents' memories, over a lifecycle asking its policies and
/// announced on its event bus.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `memory` | `Persistence`, `EventBus`, `Policies` | `WorkExtensions`, `dyn Dependent<Agent>` |
#[derive(Debug, Default)]
pub struct MemoryPlugin;

impl Plugin for MemoryPlugin {
    fn name(&self) -> &'static str {
        MEMORY
    }

    /// Registers the service `memory`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(MEMORY, made)
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .provides::<WorkExtensions>(Reach::SERVICES)
                .provides::<dyn Dependent<Agent>>(Reach::SERVICES),
        )
    }
}

/// The manager of the memories kept in the stores the wiring hands, by the agents they are of, and
/// the reader and the writer bound to every piece of work.
///
/// # Errors
/// As `Wiring::get`; if the store of memories or of agents cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let memories = persistence.entity_store::<AgentMemory>().map_err(|e| wiring.failed(e))?;
    let agents = persistence.entity_store::<Agent>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let events = wiring.get::<EventBus>()?;
    let policy = Arc::clone(policies.access_policy());
    let lifecycle = Lifecycle::new(&memories, Arc::<EventBus>::clone(&events), policy);
    let manager = Arc::new(MemoryManager::new(lifecycle, &agents, events));
    let (reading, writing) = (Arc::clone(&manager), Arc::clone(&manager));
    let extensions = WorkExtensions::new()
        .reader::<dyn MemoryReader, _, _>(move |session| {
            let manager = Arc::clone(&reading);
            async move {
                let recalled = WorkMemoryReader::of_work(&session, &manager).await?;
                Some(Arc::new(recalled) as Arc<dyn MemoryReader>)
            }
        })
        .writer::<dyn MemoryWriter, _, _>(move |session| {
            let manager = Arc::clone(&writing);
            async move {
                let used = WorkMemoryWriter::of_work(session, &manager).await?;
                Some(Arc::new(used) as Arc<dyn MemoryWriter>)
            }
        })
        .commits::<MemoryChange, dyn MemoryWriter>();
    let of_agents: Arc<dyn Dependent<Agent>> = manager;
    Ok(Provided::new().with(Arc::new(extensions)).with(of_agents))
}
