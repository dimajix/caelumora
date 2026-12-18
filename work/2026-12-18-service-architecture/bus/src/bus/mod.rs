//! The event bus's implementation, and its registration with the microkernel.

use crate::api::{Events, Publisher};
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use std::sync::{Arc, Mutex, PoisonError};

/// What was announced, in its order: one bus behind both interfaces.
#[derive(Default)]
struct EventBus {
    announced: Mutex<Vec<String>>,
}

impl Events for EventBus {
    fn announced(&self) -> Vec<String> {
        self.announced.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Publisher for EventBus {
    fn announce(&self, what: String) {
        self.announced.lock().unwrap_or_else(PoisonError::into_inner).push(what);
    }
}

/// The event bus as a plugin.
pub struct BusPlugin;

impl Plugin for BusPlugin {
    fn name(&self) -> &'static str {
        "bus"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("bus", |_| {
                let bus = Arc::new(EventBus::default());
                let events: Arc<dyn Events> = Arc::<EventBus>::clone(&bus);
                let publisher: Arc<dyn Publisher> = bus;
                Ok(Provided::new().with(events).with(publisher))
            })
            .provides::<dyn Events>(Reach::of(Circle::Platform, &[Role::Frontend, Role::Service]))
            .provides::<dyn Publisher>(Reach::of(Circle::Platform, &[Role::Service])),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::EventBus;
    use crate::api::{Events, Publisher};

    #[test]
    fn what_is_announced_is_read_in_its_order() {
        let bus = EventBus::default();
        bus.announce("first".into());
        bus.announce("second".into());
        assert_eq!(bus.announced(), ["first", "second"]);
    }
}
