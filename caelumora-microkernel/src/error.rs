//! How the start of a program fails: each error names what failed and whom it concerns.

use crate::reach::{Role, Trust};
use std::error::Error;

/// A composition that is wrong, or a service or frontend that cannot be made.
#[derive(Debug, thiserror::Error)]
pub enum WiringError {
    /// The reach of the interface does not admit the client.
    #[error("{client}, a {role:?} trusted as {trust:?}, may not reach {interface}")]
    Unreachable { client: String, interface: &'static str, trust: Trust, role: Role },
    /// The collector of an extension point does not admit providers of the provider's trust.
    #[error("{collector} does not admit {provider}, trusted as {trust:?}, to provide {interface}")]
    NotAdmitted { provider: String, trust: Trust, interface: &'static str, collector: String },
    /// A service provides an interface to clients of another trust than its own, which the agent
    /// side may not.
    #[error("{service}, trusted as {trust:?}, provides {interface} beyond its side")]
    ReachesBeyond { service: String, trust: Trust, interface: &'static str },
    /// The client asked for an interface it did not declare it uses.
    #[error("{client} did not declare that it uses {interface}")]
    Undeclared { client: String, interface: &'static str },
    /// The client asked for an extension point it did not declare it collects.
    #[error("{client} did not declare that it collects {interface}")]
    Uncollected { client: String, interface: &'static str },
    /// The client asked for a binding it did not declare it binds.
    #[error("{client} did not declare that it binds {interface}")]
    Unbound { client: String, interface: &'static str },
    /// The client uses, collects or binds an extension point, which its collector alone is handed.
    #[error("{client} may not reach {interface}, collected by {collector}")]
    NotTheCollector { client: String, interface: &'static str, collector: String },
    /// No service provides the interface.
    #[error("no service provides {interface}, which {client} asks for")]
    Missing { client: String, interface: &'static str },
    /// The first is made of the second, by a use or a collection, which cannot be made without the
    /// first.
    #[error("{first} is made of {second}, which cannot be made without it")]
    Cycle { first: String, second: String },
    /// The same thing was registered before.
    #[error("{what} is registered by {first} and again by {again}")]
    RegisteredTwice { what: String, first: String, again: String },
    /// The factory did not make an interface the service declared.
    #[error("{service} declared {interface} and does not provide it")]
    NotProvided { service: String, interface: &'static str },
    /// A section of the configuration none claimed once every plugin registered.
    #[error("the configuration has a section '{section}' that nobody claims")]
    SectionUnclaimed { section: String },
    /// A section of the configuration is not what its claimant reads it as.
    #[error("cannot read the section '{section}' of the configuration")]
    SectionUnreadable { section: String, source: serde_json::Error },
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
