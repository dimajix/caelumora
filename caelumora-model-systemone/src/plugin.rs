//! How decision models reached through `/v1/systemone` are joined to a program: as a plugin of the
//! microkernel that brings backends of the decision models of the plugin `caelumora-model` alone.

use crate::model;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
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
        let brought = Arc::new(SystemOneModelPlugin);
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn BackendFactories<dyn DecisionModelBackend>>(brought, Reach::SERVICES),
        )
    }
}

impl BackendFactories<dyn DecisionModelBackend> for SystemOneModelPlugin {
    fn register(
        &self,
        registrar: &str,
        backends: &mut Backends<dyn DecisionModelBackend>,
    ) -> Result<(), RegisteredTwice> {
        model::register_backend(registrar, backends)
    }
}
