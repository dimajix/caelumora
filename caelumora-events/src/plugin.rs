//! How the event bus is joined to a program: as one service of the microkernel.

use crate::bus::EventBus;
use caelumora_microkernel::{Plugin, PluginBuilder, Provided, Reach, ServiceDecl, WiringError};
use caelumora_security::Policies;
use std::sync::Arc;

/// The name of the service of the event bus.
const BUS: &str = "bus";

/// The service `bus`: the `EventBus`, whose subscriptions are asked by the `Policies` of the
/// program.
#[derive(Debug)]
pub struct EventsPlugin;

impl Plugin for EventsPlugin {
    fn name(&self) -> &'static str {
        "events"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let bus = ServiceDecl::new(BUS, |wiring| {
            let policies = wiring.get::<Policies>()?;
            Ok(Provided::new().with(Arc::new(EventBus::new(&policies))))
        });
        builder.service(bus.uses::<Policies>().provides::<EventBus>(Reach::SERVICES))
    }
}
