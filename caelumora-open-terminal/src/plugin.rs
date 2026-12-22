//! How the Open Terminal storages are joined to a program: as a plugin of the microkernel that
//! brings backends of the storages of workspaces alone.

#[cfg(feature = "docker")]
use crate::docker;
use crate::shared;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_kernel::workspace::storage::WorkspaceStorage;
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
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
        builder.service(
            ServiceDecl::new("open_terminal", |_| {
                Ok(Provided::new().with::<dyn BackendFactories<dyn WorkspaceStorage>>(Arc::new(
                    OpenTerminalPlugin,
                )))
            })
            .provides::<dyn BackendFactories<dyn WorkspaceStorage>>(Reach::of(
                Circle::Platform,
                &[Role::Service],
            )),
        )
    }
}

impl BackendFactories<dyn WorkspaceStorage> for OpenTerminalPlugin {
    fn register(
        &self,
        origin: &str,
        backends: &mut Backends<dyn WorkspaceStorage>,
    ) -> Result<(), RegisteredTwice> {
        shared::register_backend(origin, backends)?;
        #[cfg(feature = "docker")]
        docker::register_backend(origin, backends)?;
        Ok(())
    }
}
