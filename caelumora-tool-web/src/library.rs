//! How the tools that reach the web are joined to the kernel (issue 544): their texts and the
//! component kinds `web_fetch` and `web_search`.

use crate::{component, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The tools that reach the web, as a library.
#[derive(Debug, Default)]
pub struct WebToolLibrary;

impl Plugin for WebToolLibrary {
    fn name(&self) -> &'static str {
        "tool_web"
    }

    /// Registers the service `tool_web`, which brings the kinds `web_fetch` and `web_search` and
    /// their texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(WebToolLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for WebToolLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
