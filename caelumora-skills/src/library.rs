//! Skills as a library (issue 516): the `skills` component, which reaches skills through the
//! `SkillReader` and the `SkillWriter` the plugin binds, and its texts.

use crate::component;
use crate::{NAMESPACE, PROMPTS, SKILLS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Skills, as a library: what of them an agent uses.
#[derive(Debug, Default)]
pub struct SkillsLibrary;

impl Plugin for SkillsLibrary {
    fn name(&self) -> &'static str {
        SKILLS
    }

    /// Registers the service `skills_library`, which brings the kind `skills` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("skills_library")
                .offers::<dyn ComponentFactories>(Arc::new(SkillsLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for SkillsLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
