//! The microkernel: makes the services of a program of each other, by type and by reach, and opens
//! them.
//!
//! It knows services, interfaces, trust, roles and the sections of the configuration, never a
//! subject: it links the factory alone, for who registered what a service collects (`Registrar`). A
//! program starts in three steps, each a type that offers the next alone:
//!
//! 1. A `MicrokernelBuilder`, made of the sections of the configuration of each trust (`Sections`),
//!    lists the plugins, each of the platform or of the agent side, which register their services
//!    (`Plugin`) and claim their sections as they do (`PluginBuilder::section`).
//! 2. `MicrokernelBuilder::build` refuses a section none claimed, checks what they declared and
//!    makes every service of the interfaces it uses and the extension points it collects. Any
//!    number of services provide an extension point, of the trusts the service that collects it
//!    admits, and it is handed to that service alone; what else the agent side provides reaches the
//!    agent side alone. An interface a service binds is handed to it once its provider is made,
//!    which may be after it: the one cycle between services there may be, and any number of
//!    services may bind one interface. `build` waits for nothing.
//! 3. `WiredMicrokernel::open` opens what the services open, such as a connection (`Opens`).
//!
//! The `Microkernel` it gives builds the frontends of the program.

mod error;
mod microkernel;
mod opening;
mod plugin;
mod reach;
mod section;
mod wiring;

pub use error::{OpenError, WiringError};
pub use microkernel::{FrontendDecl, Microkernel, MicrokernelBuilder, WiredMicrokernel};
pub use opening::Opens;
pub use plugin::{Plugin, PluginBuilder, ServiceDecl};
pub use reach::{Reach, Role, Trust};
pub use section::Sections;
pub use wiring::{Binding, Provided, Wiring};
