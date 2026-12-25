//! An agent's memory as a plugin of the agent side: the `agent_memory` component, which reaches the
//! memory through the `MemoryReader` and the `MemoryWriter` the plugin binds, and its texts.

use crate::component;
use crate::{MEMORY, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// An agent's memory, as a plugin of the agent side: what of it an agent uses.
#[derive(Debug, Default)]
pub struct MemoryAgentPlugin;

impl Plugin for MemoryAgentPlugin {
    fn name(&self) -> &'static str {
        MEMORY
    }

    /// Registers the service `memory_agent`, which brings the kind `agent_memory` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("memory_agent")
                .offers::<dyn ComponentFactories>(Arc::new(MemoryAgentPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for MemoryAgentPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
