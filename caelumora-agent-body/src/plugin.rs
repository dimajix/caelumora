//! What every agent is given, as a plugin of the agent side (`AgentBodyPlugin`): the facet of its
//! context, the kinds of the prompt parts any agent may have, and their texts.

use crate::{prompt, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// What every agent is given, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct AgentBodyPlugin;

impl Plugin for AgentBodyPlugin {
    fn name(&self) -> &'static str {
        "agent_body"
    }

    /// Registers the service `agent_body`, which brings the kinds of the prompt parts and their
    /// texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(AgentBodyPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for AgentBodyPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        prompt::register_all(kinds)
    }
}
