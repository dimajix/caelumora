//! What the tests of the microkernel share: a plugin that registers the services a test gives it,
//! and programs of such plugins.

#![allow(dead_code, reason = "each test crate uses a part of it")]

use caelumora_microkernel::{
    Circle, MicrokernelBuilder, Plugin, PluginBuilder, Reach, Role, ServiceDecl, WiredMicrokernel,
    WiringError,
};

/// Reaches the services alone.
pub const SERVICES: Reach = Reach::of(Circle::Platform, &[Role::Service]);

/// Reaches the frontends alone.
pub const FRONTENDS: Reach = Reach::of(Circle::Platform, &[Role::Frontend]);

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

/// The services of a program of these plugins of the platform, in the order listed, made.
pub fn built(plugins: &[&dyn Plugin]) -> Result<WiredMicrokernel, WiringError> {
    let builder = plugins.iter().fold(MicrokernelBuilder::new(), |b, plugin| b.platform(*plugin));
    builder.build()
}

/// Why a program of these plugins cannot be built.
pub fn refused(plugins: &[&dyn Plugin]) -> WiringError {
    built(plugins).map(drop).expect_err("the composition is wrong")
}
