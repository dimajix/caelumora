//! How the tools of MCP servers are joined to the kernel (issue 325): by their component kind
//! alone.

use crate::component;
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The tools of MCP servers, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct McpToolPlugin;

impl Plugin for McpToolPlugin {
    fn name(&self) -> &'static str {
        "tool_mcp"
    }

    /// Registers the service `tool_mcp`, which brings its kind.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(McpToolPlugin), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for McpToolPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
