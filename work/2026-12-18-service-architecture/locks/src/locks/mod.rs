//! The lock service's registration with the microkernel.

use crate::api::LockTable;
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use std::sync::Arc;

/// The lock service as a plugin: the one table of the process.
pub struct LocksPlugin;

impl Plugin for LocksPlugin {
    fn name(&self) -> &'static str {
        "locks"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("locks", |_| Ok(Provided::new().with(Arc::new(LockTable::new()))))
                .provides::<LockTable>(Reach::of(
                    Circle::Platform,
                    &[Role::Procedure, Role::Service],
                )),
        )
    }
}
