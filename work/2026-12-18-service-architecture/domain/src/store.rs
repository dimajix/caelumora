//! What the domain says of being stored: what a document is to be stored (`Stored`) and how a
//! store fails (`StoreError`); the stores themselves are the store service's.

use std::{error::Error, fmt, hash::Hash};

/// A document of a kind that is stored.
pub trait Stored: Clone + Send + Sync + 'static {
    /// The id it is found by, which names its kind as it reads (`user 7`) - where Caelumora's
    /// messages take the kind from `Stored::KIND`, an `EntityKind`.
    type Id: Copy + Eq + Hash + fmt::Display + Send + Sync + 'static;

    /// Its id.
    fn id(&self) -> Self::Id;
}

/// How a store fails.
#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    /// No document has the id, which names its kind.
    NotFound { id: String },
    /// A document has the id already.
    Exists { id: String },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NotFound { id } => write!(f, "no {id}"),
            StoreError::Exists { id } => write!(f, "{id} exists"),
        }
    }
}

impl Error for StoreError {}
