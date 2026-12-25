//! An agent's notes as a library (issue 607): the components `notes` and `private_notes`, which
//! reach the notes through the `NotesReader` and the `NotesWriter` the plugin binds, and their
//! texts.

use crate::component;
use crate::{NAMESPACE, NOTES, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// An agent's notes, as a library: what of them an agent uses.
#[derive(Debug, Default)]
pub struct NotesLibrary;

impl Plugin for NotesLibrary {
    fn name(&self) -> &'static str {
        NOTES
    }

    /// Registers the service `notes_library`, which brings the kinds `notes` and `private_notes`
    /// and their texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("notes_library")
                .offers::<dyn ComponentFactories>(Arc::new(NotesLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for NotesLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
