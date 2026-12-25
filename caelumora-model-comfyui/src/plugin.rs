//! How image models served by ComfyUI are joined to a program: as a plugin of the microkernel that
//! brings backends of the image models of the plugin `caelumora-model` alone.

use crate::model;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use caelumora_model::ImageModelBackend;
use std::sync::Arc;

/// The backend `comfyui`, as a plugin.
#[derive(Debug, Default)]
pub struct ComfyUiModelPlugin;

impl Plugin for ComfyUiModelPlugin {
    fn name(&self) -> &'static str {
        "model_comfyui"
    }

    /// Registers the service `model_comfyui`, which brings the backend.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let brought = Arc::new(ComfyUiModelPlugin);
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn BackendFactories<dyn ImageModelBackend>>(brought, Reach::SERVICES),
        )
    }
}

impl BackendFactories<dyn ImageModelBackend> for ComfyUiModelPlugin {
    fn register(
        &self,
        registrar: &str,
        backends: &mut Backends<dyn ImageModelBackend>,
    ) -> Result<(), RegisteredTwice> {
        model::register_backend(registrar, backends)
    }
}
