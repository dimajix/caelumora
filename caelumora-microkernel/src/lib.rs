//! The microkernel: makes the services of a program of each other, by type and by reach, and opens
//! them.
//!
//! It knows services, interfaces, circles and roles, never a subject: it links no crate of the
//! workspace. A program starts in three steps, each a type that offers the next alone:
//!
//! 1. A `MicrokernelBuilder` lists the plugins, which register their services (`Plugin`).
//! 2. `MicrokernelBuilder::build` checks what they declared and makes every service of the
//!    interfaces it uses and the extension points it needs. Any number of services provide an
//!    extension point, and the service that needs it is handed it alone. An interface a service
//!    binds is handed to it alone, too, once its provider is made, which may be after it: the one
//!    cycle between services there may be. It waits for nothing.
//! 3. `WiredMicrokernel::open` opens what the services open, such as a connection (`Opens`).
//!
//! The `Microkernel` it gives builds the frontends of the program.

mod error;
mod microkernel;
mod opening;
mod plugin;
mod reach;
mod wiring;

pub use error::{OpenError, WiringError};
pub use microkernel::{FrontendDecl, Microkernel, MicrokernelBuilder, WiredMicrokernel};
pub use opening::Opens;
pub use plugin::{Plugin, PluginBuilder, ServiceDecl};
pub use reach::{Circle, Reach, Role};
pub use wiring::{Binding, Provided, Wiring};
