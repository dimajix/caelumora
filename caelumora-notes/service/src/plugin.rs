//! How agents' notes are joined to a program: as the service `notes` of the microkernel, which
//! makes their `NotesManager` (`NotesPlugin`).
//!
//! It offers the kernel the manager among its services, which the views reach them by, the
//! `NotesReader` and the `NotesWriter` bound to the views of an agent's work, the writer committing
//! what a turn staged of the notes, the manager as a dependent of agents and of channels, and the
//! component that brings `/channel notes`.

use crate::command;
use crate::manager::NotesManager;
use crate::view::{WorkNotesReader, WorkNotesWriter};
use caelumora_api::component::{ComponentRegistration, Services};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::Channel;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_events::bus::EventBus;
use caelumora_kernel::component::ComponentFactories;
use caelumora_kernel::kernel::WorkExtensions;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_notes_domain::extension::{NotesReader, NotesWriter};
use caelumora_notes_domain::note::{AgentNotes, NoteChange};
use caelumora_notes_domain::NOTES;
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The service `notes`: the manager of agents' notes, over a lifecycle asking its policies and
/// announced on its event bus.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `notes` | `Persistence`, `EventBus`, `Policies` | `Services`, `WorkExtensions`, `dyn Dependent<Agent>`, `dyn Dependent<Channel>`, `dyn ComponentFactories` |
///
/// It provides the manager as `Services`, which the kernel offers every kind that is not of the
/// agent side, the views and the routes.
#[derive(Debug, Default)]
pub struct NotesPlugin;

impl Plugin for NotesPlugin {
    fn name(&self) -> &'static str {
        NOTES
    }

    /// Registers the service `notes`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(NOTES, made)
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .provides::<Services>(Reach::SERVICES)
                .provides::<WorkExtensions>(Reach::SERVICES)
                .provides::<dyn Dependent<Agent>>(Reach::SERVICES)
                .provides::<dyn Dependent<Channel>>(Reach::SERVICES)
                .offers::<dyn ComponentFactories>(Arc::new(NotesPlugin), Reach::SERVICES),
        )
    }
}

impl ComponentFactories for NotesPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        command::register(kinds)
    }
}

/// The manager of the notes kept in the stores the wiring hands, by the agents they are of, and
/// the reader and the writer bound to every piece of work.
///
/// # Errors
/// As `Wiring::get`; if the store of notes or of agents cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let notes = persistence.entity_store::<AgentNotes>().map_err(|e| wiring.failed(e))?;
    let agents = persistence.entity_store::<Agent>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let events = wiring.get::<EventBus>()?;
    let policy = Arc::clone(policies.access_policy());
    let lifecycle = Lifecycle::new(&notes, Arc::<EventBus>::clone(&events), policy);
    let manager = Arc::new(NotesManager::new(lifecycle, &agents, events));
    let (reading, writing) = (Arc::clone(&manager), Arc::clone(&manager));
    let extensions = WorkExtensions::new()
        .reader::<dyn NotesReader, _, _>(move |session| {
            let manager = Arc::clone(&reading);
            async move {
                let read = WorkNotesReader::of_work(session, manager).await?;
                Some(Arc::new(read) as Arc<dyn NotesReader>)
            }
        })
        .writer::<dyn NotesWriter, _, _>(move |session| {
            let manager = Arc::clone(&writing);
            async move {
                let used = WorkNotesWriter::of_work(session, &manager).await?;
                Some(Arc::new(used) as Arc<dyn NotesWriter>)
            }
        })
        .commits::<NoteChange, dyn NotesWriter>();
    let of_agents: Arc<dyn Dependent<Agent>> = Arc::<NotesManager>::clone(&manager);
    let of_channels: Arc<dyn Dependent<Channel>> = Arc::<NotesManager>::clone(&manager);
    Ok(Provided::new()
        .with(Arc::new(Services::empty().with(manager)))
        .with(Arc::new(extensions))
        .with(of_agents)
        .with(of_channels))
}
