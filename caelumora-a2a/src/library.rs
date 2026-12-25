//! How external agents reached over A2A are joined to the kernel (issue 326): by their component
//! kind alone.

use crate::agent;
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// External agents reached over A2A, as a library.
#[derive(Debug, Default)]
pub struct A2aLibrary;

impl Plugin for A2aLibrary {
    fn name(&self) -> &'static str {
        "a2a"
    }

    /// Registers the service `a2a`, which brings its kind.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(A2aLibrary), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for A2aLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        agent::register(kinds)
    }
}
