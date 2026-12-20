//! What the tests of the microkernel share: a plugin that registers the services a test gives it.

use caelumora_microkernel::{Circle, Plugin, PluginBuilder, Reach, Role, ServiceDecl, WiringError};

/// Reaches the services alone.
pub const SERVICES: Reach = Reach::of(Circle::Platform, &[Role::Service]);

/// A plugin that registers the services its function gives.
pub struct Brings<F>(pub &'static str, pub F);

impl<F: Fn() -> Vec<ServiceDecl>> Plugin for Brings<F> {
    fn name(&self) -> &'static str {
        self.0
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        for service in (self.1)() {
            builder.service(service)?;
        }
        Ok(())
    }
}
