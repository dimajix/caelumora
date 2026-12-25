//! How the tools of the workspace are joined to the kernel (issues 428, 532): their texts and the
//! component kind `workspace`.

use crate::{component, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The tools of the workspace and its prompt part, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct WorkspaceToolPlugin;

impl Plugin for WorkspaceToolPlugin {
    fn name(&self) -> &'static str {
        "tool_workspace"
    }

    /// Registers the service `tool_workspace`, which brings the kind `workspace` and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(WorkspaceToolPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for WorkspaceToolPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
