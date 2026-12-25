//! How artifacts are joined to the agent side: the plugin that registers the `artifacts` component
//! and its texts (`ArtifactsAgentPlugin`).

use crate::component;
use crate::{NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_artifacts_domain::ARTIFACTS;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Artifacts, as a plugin of the agent side: what of them an agent uses.
#[derive(Debug, Default)]
pub struct ArtifactsAgentPlugin;

impl Plugin for ArtifactsAgentPlugin {
    fn name(&self) -> &'static str {
        ARTIFACTS
    }

    /// Registers the service `artifacts_agent`, which brings the kind `artifacts` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("artifacts_agent")
                .offers::<dyn ComponentFactories>(Arc::new(ArtifactsAgentPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for ArtifactsAgentPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
