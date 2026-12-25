//! How the tools on attachments are joined to the kernel (issue 533): their texts and the component
//! kind `attachments`.

use crate::{component, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The tools on attachments, as a library.
#[derive(Debug, Default)]
pub struct AttachmentToolLibrary;

impl Plugin for AttachmentToolLibrary {
    fn name(&self) -> &'static str {
        "tool_attachment"
    }

    /// Registers the service `tool_attachment`, which brings the kind `attachments` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(
                    Arc::new(AttachmentToolLibrary),
                    Reach::AGENT_SIDE,
                )
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for AttachmentToolLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
