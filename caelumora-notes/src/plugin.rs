//! How agents' notes are joined to the kernel.
//!
//! It joins:
//!
//! - the store of their kind;
//! - the `NotesManager`, announcing on the event bus, as a service, which the views reach them by,
//!   and as a dependent of agents and of channels;
//! - the `NotesReader` and the `NotesWriter`, bound to the views of an agent's work, the writer
//!   committing what a turn staged of the notes;
//! - the component that brings `/channel notes`.

use crate::command;
use crate::extension::{NotesReader, NotesWriter};
use crate::manager::NotesManager;
use crate::note::{AgentNotes, NoteChange};
use crate::view::{NotesRead, NotesUse};
use crate::NOTES;
use anyhow::Result;
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::Channel;
use caelumora_kernel::kernel::KernelBuilder;
use caelumora_kernel::plugin::Plugin;
use std::sync::Arc;

/// Agents' notes, as a plugin.
#[derive(Debug, Default)]
pub struct NotesPlugin;

impl Plugin for NotesPlugin {
    fn name(&self) -> &'static str {
        NOTES
    }

    fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
        let notes = kernel.entity_store::<AgentNotes>()?;
        let lifecycle = kernel.lifecycle(&notes, Vec::new());
        let agents = &kernel.entity_stores().agents;
        let manager =
            Arc::new(NotesManager::new(lifecycle, agents, Arc::clone(kernel.event_bus())));
        kernel.provide(Arc::clone(&manager))?;
        kernel.dependent::<Agent>(Arc::<NotesManager>::clone(&manager));
        kernel.dependent::<Channel>(Arc::<NotesManager>::clone(&manager));
        let reading = Arc::clone(&manager);
        kernel.extend_readers::<dyn NotesReader, _, _>(move |session| {
            let manager = Arc::clone(&reading);
            async move {
                let read = NotesRead::of_work(session, manager).await?;
                Some(Arc::new(read) as Arc<dyn NotesReader>)
            }
        })?;
        kernel.extend_writers::<dyn NotesWriter, _, _>(move |session| {
            let manager = Arc::clone(&manager);
            async move {
                let used = NotesUse::of_work(session, &manager).await?;
                Some(Arc::new(used) as Arc<dyn NotesWriter>)
            }
        })?;
        kernel.commits::<NoteChange, dyn NotesWriter>()?;
        command::register(kernel.components())?;
        Ok(())
    }
}
