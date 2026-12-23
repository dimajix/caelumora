//! How the start of a program fails: each error names what failed and whom it concerns.

use crate::reach::{Circle, Role};
use std::error::Error;

/// A composition that is wrong, or a service or frontend that cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum WiringError {
    /// The reach of the interface does not admit the client.
    #[error("{client}, a {role:?} of the circle {circle:?}, may not reach {interface}")]
    Unreachable { client: String, interface: &'static str, circle: Circle, role: Role },
    /// The client asked for an interface it did not declare it uses.
    #[error("{client} did not declare that it uses {interface}")]
    Undeclared { client: String, interface: &'static str },
    /// The client gathered an extension point it did not declare it needs.
    #[error("{client} did not declare that it needs {interface}")]
    Unneeded { client: String, interface: &'static str },
    /// The client asked for a binding it did not declare it binds.
    #[error("{client} did not declare that it binds {interface}")]
    Unbound { client: String, interface: &'static str },
    /// The client uses an extension point or a binding, or needs or binds it too, which its holder
    /// alone is handed.
    #[error("{client} may not reach {interface}, held by {holder}")]
    NotTheHolder { client: String, interface: &'static str, holder: String },
    /// No service provides the interface.
    #[error("no service provides {interface}, which {client} asks for")]
    Missing { client: String, interface: &'static str },
    /// The first is made of the second, by a use or a need, which cannot be made without the
    /// first.
    #[error("{first} is made of {second}, which cannot be made without it")]
    Cycle { first: String, second: String },
    /// The same thing was registered before.
    #[error("{what} is registered by {first} and again by {again}")]
    RegisteredTwice { what: String, first: String, again: String },
    /// The factory did not make an interface the service declared.
    #[error("{service} declared {interface} and does not provide it")]
    NotProvided { service: String, interface: &'static str },
    /// The client failed for a reason of its own, as it registered or as it was made.
    #[error("{client} failed")]
    Failed { client: String, source: Box<dyn Error + Send + Sync> },
}

/// What a service opens could not be opened.
#[derive(Debug, thiserror::Error)]
#[error("{service} cannot be opened")]
pub struct OpenError {
    /// The service, as messages name it.
    pub service: String,
    pub source: Box<dyn Error + Send + Sync>,
}
