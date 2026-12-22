//! How decision models reached through `/v1/systemone` are joined to a program: as a plugin of the
//! microkernel that brings backends of the decision models of the plugin `caelumora-model` alone.

use crate::model;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use caelumora_model::DecisionModelBackend;
use std::sync::Arc;

/// The backend `systemone`, as a plugin.
#[derive(Debug, Default)]
pub struct SystemOneModelPlugin;

impl Plugin for SystemOneModelPlugin {
    fn name(&self) -> &'static str {
        "model_systemone"
    }

    /// Registers the service `model_systemone`, which brings the backend.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("model_systemone", |_| {
                Ok(Provided::new().with::<dyn BackendFactories<dyn DecisionModelBackend>>(
                    Arc::new(SystemOneModelPlugin),
                ))
            })
            .provides::<dyn BackendFactories<dyn DecisionModelBackend>>(Reach::of(
                Circle::Platform,
                &[Role::Service],
            )),
        )
    }
}

impl BackendFactories<dyn DecisionModelBackend> for SystemOneModelPlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn DecisionModelBackend>,
    ) -> Result<(), RegisteredTwice> {
        model::register_backend(origin, backends)
    }
}
