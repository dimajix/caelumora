//! Skills as a plugin of the agent side: the `skills` component, which reaches skills through the
//! `SkillReader` and the `SkillWriter` the plugin binds, and its texts.

use crate::component;
use crate::{NAMESPACE, PROMPTS, SKILLS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Skills, as a plugin of the agent side: what of them an agent uses.
#[derive(Debug, Default)]
pub struct SkillsAgentPlugin;

impl Plugin for SkillsAgentPlugin {
    fn name(&self) -> &'static str {
        SKILLS
    }

    /// Registers the service `skills_agent`, which brings the kind `skills` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("skills_agent")
                .offers::<dyn ComponentFactories>(Arc::new(SkillsAgentPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for SkillsAgentPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
