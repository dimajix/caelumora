//! How the Open Terminal storages are joined to a program: as a plugin of the microkernel that
//! brings backends of the storages of workspaces alone.

#[cfg(feature = "docker")]
use crate::docker;
use crate::shared;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use caelumora_workspaces::storage::WorkspaceStorage;
use std::sync::Arc;

/// The storages `open_terminal_shared` and, with the feature `docker`,
/// `open_terminal_docker`, as a plugin.
#[derive(Debug, Default)]
pub struct OpenTerminalPlugin;

impl Plugin for OpenTerminalPlugin {
    fn name(&self) -> &'static str {
        "open_terminal"
    }

    /// Registers the service `open_terminal`, which brings the backends.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let brought = Arc::new(OpenTerminalPlugin);
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn BackendFactories<dyn WorkspaceStorage>>(brought, Reach::SERVICES),
        )
    }
}

impl BackendFactories<dyn WorkspaceStorage> for OpenTerminalPlugin {
    fn register(
        &self,
        registrar: &str,
        backends: &mut Backends<dyn WorkspaceStorage>,
    ) -> Result<(), RegisteredTwice> {
        shared::register_backend(registrar, backends)?;
        #[cfg(feature = "docker")]
        docker::register_backend(registrar, backends)?;
        Ok(())
    }
}
