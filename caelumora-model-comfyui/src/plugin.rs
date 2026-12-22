//! How image models served by ComfyUI are joined to a program: as a plugin of the microkernel that
//! brings backends of the image models of the plugin `caelumora-model` alone.

use crate::model;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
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
        builder.service(
            ServiceDecl::new("model_comfyui", |_| {
                Ok(Provided::new().with::<dyn BackendFactories<dyn ImageModelBackend>>(Arc::new(
                    ComfyUiModelPlugin,
                )))
            })
            .provides::<dyn BackendFactories<dyn ImageModelBackend>>(Reach::of(
                Circle::Platform,
                &[Role::Service],
            )),
        )
    }
}

impl BackendFactories<dyn ImageModelBackend> for ComfyUiModelPlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn ImageModelBackend>,
    ) -> Result<(), RegisteredTwice> {
        model::register_backend(origin, backends)
    }
}
