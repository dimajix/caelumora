//! How external agents reached over A2A are joined to the kernel (issue 326): by their component
//! kind alone.

use crate::agent;
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// External agents reached over A2A, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct A2aPlugin;

impl Plugin for A2aPlugin {
    fn name(&self) -> &'static str {
        "a2a"
    }

    /// Registers the service `a2a`, which brings its kind.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(A2aPlugin), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for A2aPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        agent::register(kinds)
    }
}
