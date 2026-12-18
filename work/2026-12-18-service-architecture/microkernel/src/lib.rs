//! The microkernel: finds the services and components of a program and wires them, by type and by
//! reach.
//!
//! It knows services, interfaces, circles, roles and components - by type, never by subject: it
//! links no other crate of the prototype. A plugin registers what it brings with a `PluginBuilder`;
//! the circle and the role the program lists it with are its clients'. Services and components are
//! wired by one engine (`graph`): the services in the graph of the process, built once as the
//! microkernel is built, an owner's components in a graph of their own whose parent is the
//! process's, with what the owner provides them beside it (`OwnerProvided`). A frontend is the
//! program's own: it declares what it uses and is built of it once, after the microkernel
//! (`Microkernel::frontend`). The configuration is one tree, each of whose sections one plugin
//! claims as it registers (`PluginBuilder::section`), the program its own
//! (`MicrokernelBuilder::section`), the agent side under `agents` alone (`section`).

mod error;
mod graph;
mod microkernel;
mod plugin;
mod reach;
mod section;

pub use error::WiringError;
pub use graph::{OwnerProvided, Provided, Wiring};
pub use microkernel::{
    ComponentDescriptor, Container, FacetType, FrontendDecl, Microkernel, MicrokernelBuilder,
};
pub use plugin::{ComponentKind, Plugin, PluginBuilder, ServiceDecl};
pub use reach::{Circle, Reach, Role};
