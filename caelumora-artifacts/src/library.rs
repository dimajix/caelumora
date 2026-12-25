//! Artifacts as a library (issue 516): the `artifacts` component, which publishes through the
//! `ArtifactPublisher` the plugin binds, and its texts.

use crate::component;
use crate::{ARTIFACTS, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Artifacts, as a library: what of them an agent uses.
#[derive(Debug, Default)]
pub struct ArtifactsLibrary;

impl Plugin for ArtifactsLibrary {
    fn name(&self) -> &'static str {
        ARTIFACTS
    }

    /// Registers the service `artifacts_library`, which brings the kind `artifacts` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given("artifacts_library")
                .offers::<dyn ComponentFactories>(Arc::new(ArtifactsLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for ArtifactsLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
