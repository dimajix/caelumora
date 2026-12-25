//! How the operations of servers described by OpenAPI are joined to the kernel (issue 252): by
//! their component kind alone.

use crate::component;
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The operations of servers described by OpenAPI, as a library.
#[derive(Debug, Default)]
pub struct OpenApiToolLibrary;

impl Plugin for OpenApiToolLibrary {
    fn name(&self) -> &'static str {
        "tool_openapi"
    }

    /// Registers the service `tool_openapi`, which brings its kind.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(OpenApiToolLibrary), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for OpenApiToolLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        component::register(kinds)
    }
}
