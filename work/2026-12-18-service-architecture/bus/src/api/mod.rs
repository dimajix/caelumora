//! The event bus, as its clients are handed it: two interfaces of one bus, one per reach.
//!
//! Traits, not the bus itself: the wiring tells interfaces apart by type, and the bus has two
//! reaches - what changed is read by the frontends and the services, announced by the services
//! alone, whose objects change.

/// What changed, as whoever follows reads it.
pub trait Events: Send + Sync {
    /// What was announced, in its order.
    fn announced(&self) -> Vec<String>;
}

/// Announces what changed: the services', whose objects change.
pub trait Publisher: Send + Sync {
    /// Announces what changed.
    fn announce(&self, what: String);
}
