//! The event bus of the platform: what happens to entities, announced to whoever follows them and
//! may read them.
//!
//! It links the domain, whose events it carries, the policies, which it asks whom an event reaches,
//! and the microkernel, which wires it (`plugin`).

pub mod bus;
pub mod plugin;
