//! The machinery every service with a kind of its own builds on: its lifecycle, on the store
//! service's stores, and the undo of a change carried out in steps - each step's own
//! (`Compensated`), kept by the log of the change (`Compensation`).
//!
//! A library: it registers nothing with the microkernel. It links the domain and the store
//! service, which every crate that links it may link too.

mod compensation;
mod lifecycle;

pub use compensation::{Compensated, Compensation, all_or_nothing};
pub use lifecycle::Lifecycle;
