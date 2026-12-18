//! How wiring fails: every error names what failed and whom it concerns.

use crate::reach::{Circle, Role};
use std::{error::Error, fmt};

/// What refused a registration, a container or a lookup.
#[derive(Debug, PartialEq, Eq)]
pub enum WiringError {
    /// The client asked for an interface whose reach does not admit its role in its circle.
    Unreachable { client: String, interface: &'static str, circle: Circle, role: Role },
    /// The client asked for, or gathered too, an extension point its holder alone is handed.
    NotTheHolder { client: String, interface: &'static str, holder: String },
    /// The client asked for an interface it did not declare it uses or needs.
    Undeclared { client: String, interface: &'static str },
    /// Nobody provides the interface the client asked for.
    Missing { client: String, interface: &'static str },
    /// Several provide the interface of which the client asked for one.
    Several { client: String, interface: &'static str },
    /// The second was asked for while it was still being built for the first.
    Cycle { first: String, second: String },
    /// Two registrants registered the same thing.
    RegisteredTwice { what: String, first: String, second: String },
    /// A plugin of the agent side declared a service that reaches beyond the agent side.
    ReachesBeyond { plugin: &'static str, what: String },
    /// A factory did not provide an interface its declaration promised.
    NotProvided { service: String, interface: &'static str },
    /// A component names a kind nobody registered.
    UnknownKind { component: String, kind: String },
    /// A component provides nothing the owner asks for, nor what that needs.
    NotAccepted { component: String },
    /// The owner asked its container for a facet it did not declare it asks for.
    NotAsked { facet: &'static str },
    /// A factory failed for a reason of its own.
    Failed { client: String, message: String },
    /// The configuration has a section no plugin, nor the program, claimed.
    SectionUnclaimed { section: String },
    /// A section of the configuration could not be read as what its claimant reads it as.
    SectionUnreadable { section: String, message: String },
    /// A claimant named a section it may not claim: `agents`, from the platform, or one with a dot.
    SectionReserved { section: String, claimant: String },
}

impl fmt::Display for WiringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WiringError::Unreachable { client, interface, circle, role } => {
                write!(f, "{client} ({role} of the circle {circle}) may not reach {interface}")
            }
            WiringError::NotTheHolder { client, interface, holder } => {
                write!(f, "{client} may not reach {interface}, an extension point of {holder}")
            }
            WiringError::Undeclared { client, interface } => {
                write!(f, "{client} did not declare {interface}")
            }
            WiringError::Missing { client, interface } => {
                write!(f, "nobody provides {interface}, which {client} asks for")
            }
            WiringError::Several { client, interface } => {
                write!(f, "several provide {interface}, which {client} asks one of")
            }
            WiringError::Cycle { first, second } => {
                write!(f, "{first} asks for {second}, which is being built for it")
            }
            WiringError::RegisteredTwice { what, first, second } => {
                write!(f, "{what} is registered by {first} and again by {second}")
            }
            WiringError::ReachesBeyond { plugin, what } => {
                write!(f, "{what}, of the agent side's plugin {plugin}, reaches beyond it")
            }
            WiringError::NotProvided { service, interface } => {
                write!(f, "{service} does not provide {interface}, which it declares")
            }
            WiringError::UnknownKind { component, kind } => {
                write!(f, "{component} is of kind {kind}, which nobody registered")
            }
            WiringError::NotAccepted { component } => {
                write!(f, "{component} provides nothing its owner asks for")
            }
            WiringError::NotAsked { facet } => write!(f, "the owner does not ask for {facet}"),
            WiringError::Failed { client, message } => write!(f, "{client} failed: {message}"),
            WiringError::SectionUnclaimed { section } => {
                write!(f, "the configuration has a section {section}, which nobody claims")
            }
            WiringError::SectionUnreadable { section, message } => {
                write!(f, "the section {section} of the configuration cannot be read: {message}")
            }
            WiringError::SectionReserved { section, claimant } => {
                write!(f, "{claimant} may not claim the section {section}")
            }
        }
    }
}

impl Error for WiringError {}
