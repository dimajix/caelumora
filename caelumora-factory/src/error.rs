//! What making, registering and finding a backend or a component fails with (`FactoryError`), as
//! far as it is not the made thing's own.
//!
//! An error's chain of causes is described as one line (`describe_chain`).

use std::error::Error;
use std::fmt;

/// Why a backend or a component could not be made of its configuration.
#[derive(Debug, thiserror::Error)]
pub enum FactoryError {
    /// The parameters are not what its type takes (`Params::read`), or name what cannot be had,
    /// such as a file that is not there.
    #[error("invalid configuration: {0}")]
    InvalidParams(String),
    /// A service it asks for is not among those it is made with (`service_of`).
    #[error("the {0} is not a service offered to it")]
    NoService(String),
}

pub type FactoryResult<T> = Result<T, FactoryError>;

/// A backend that something kept names as where it lies, since removed from the configuration. What
/// is kept is a workspace, an artifact's version or an attachment. It is the server's failure, not
/// the request's, however the kept thing was reached. Its message names the backend, which is the
/// configuration's: for the log, not for users or models.
#[derive(Debug, thiserror::Error)]
#[error("the storage '{0}' is no longer configured")]
pub struct StorageGone(pub String);

/// A registration under a key that is taken: of a component kind, a single, a service, a section or
/// a backend. The first is kept, so that what a program is built of does not depend on the order
/// its plugins and libraries register in. Its message names what was
/// registered and who registered it each time.
#[derive(Debug, thiserror::Error)]
#[error("{what} is registered by {first} and again by {again}")]
pub struct RegisteredTwice {
    what: String,
    first: String,
    again: String,
}

impl RegisteredTwice {
    /// `what`, such as "The component kind 'echo'", registered by `first` and again by `again`.
    pub fn new(what: String, first: impl fmt::Display, again: impl fmt::Display) -> Self {
        Self { what, first: first.to_string(), again: again.to_string() }
    }
}

/// The full chain of an error's causes as one line, e.g. "error sending
/// request: connection refused", for errors whose own `Display` stops at
/// the outermost layer.
pub fn describe_chain(error: &(dyn Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(e) = current {
        let text = e.to_string();
        if !parts.iter().any(|p| p.contains(&text)) {
            parts.push(text);
        }
        current = e.source();
    }
    parts.join(": ")
}
