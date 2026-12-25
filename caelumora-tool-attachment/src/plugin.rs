//! How the tools on attachments are joined to the kernel (issue 533): their texts and the component
//! kind `attachments`.

use crate::{component, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The tools on attachments, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct AttachmentToolPlugin;

impl Plugin for AttachmentToolPlugin {
    fn name(&self) -> &'static str {
        "tool_attachment"
    }

    /// Registers the service `tool_attachment`, which brings the kind `attachments` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(AttachmentToolPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for AttachmentToolPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
