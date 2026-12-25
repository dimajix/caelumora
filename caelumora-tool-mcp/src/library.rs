//! How the tools of MCP servers are joined to the kernel (issue 325): by their component kind
//! alone.

use crate::component;
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The tools of MCP servers, as a library.
#[derive(Debug, Default)]
pub struct McpToolLibrary;

impl Plugin for McpToolLibrary {
    fn name(&self) -> &'static str {
        "tool_mcp"
    }

    /// Registers the service `tool_mcp`, which brings its kind.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(McpToolLibrary), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for McpToolLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
