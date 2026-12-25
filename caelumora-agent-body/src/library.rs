//! What every agent is given, as a library (`AgentBodyLibrary`): the facet of its context, the
//! kinds of the prompt parts any agent may have, and their texts.

use crate::{prompt, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// What every agent is given, as a library.
#[derive(Debug, Default)]
pub struct AgentBodyLibrary;

impl Plugin for AgentBodyLibrary {
    fn name(&self) -> &'static str {
        "agent_body"
    }

    /// Registers the service `agent_body`, which brings the kinds of the prompt parts and their
    /// texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(AgentBodyLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for AgentBodyLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        prompt::register_all(kinds)
    }
}
