//! The event bus of the platform: what happens to entities, announced to whoever follows them and
//! may read them.
//!
//! It links the domain, whose events it carries, and the policies, which it asks whom an event
//! reaches.

pub mod bus;
