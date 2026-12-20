//! How the event bus is joined to a program: as one service of the microkernel.

use crate::bus::EventBus;
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use caelumora_security::Policies;
use std::sync::Arc;

/// The service `bus`: the `EventBus`, whose subscriptions are asked by the `Policies` of the
/// program.
#[derive(Debug)]
pub struct EventsPlugin;

impl Plugin for EventsPlugin {
    fn name(&self) -> &'static str {
        "events"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let bus = ServiceDecl::new("bus", |wiring| {
            let policies = wiring.get::<Policies>()?;
            Ok(Provided::new().with(Arc::new(EventBus::new(&policies))))
        });
        let services = Reach::of(Circle::Platform, &[Role::Service]);
        builder.service(bus.uses::<Policies>().provides::<EventBus>(services))
    }
}
