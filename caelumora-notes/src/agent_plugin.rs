//! An agent's notes as a plugin of the agent side: the components `notes` and `private_notes`,
//! which reach the notes through the `NotesReader` and the `NotesWriter` the plugin binds, and
//! their texts.

use crate::component;
use crate::{NAMESPACE, NOTES, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// An agent's notes, as a plugin of the agent side: what of them an agent uses.
#[derive(Debug, Default)]
pub struct NotesAgentPlugin;

impl Plugin for NotesAgentPlugin {
    fn name(&self) -> &'static str {
        NOTES
    }

    /// Registers the service `notes_agent`, which brings the kinds `notes` and `private_notes` and
    /// their texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("notes_agent")
                .offers::<dyn ComponentFactories>(Arc::new(NotesAgentPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for NotesAgentPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
