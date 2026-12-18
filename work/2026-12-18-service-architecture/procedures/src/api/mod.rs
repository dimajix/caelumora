//! The procedures of the orchestrator, as they are handed to their clients: the frontends alone.

use domain::{GroupId, Refused, UserId};
use security::api::SecurityContext;
use std::{error::Error, fmt};

/// How a procedure fails.
#[derive(Debug, PartialEq, Eq)]
pub enum ProcedureError {
    /// The caller may not carry it out.
    Refused(Refused),
    /// Another procedure holds what it would change.
    Busy(String),
    /// A step failed; what was done before it is undone.
    Failed(String),
}

impl fmt::Display for ProcedureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProcedureError::Refused(refused) => refused.fmt(f),
            ProcedureError::Busy(key) => write!(f, "{key} is held by another change"),
            ProcedureError::Failed(why) => write!(f, "failed and undone: {why}"),
        }
    }
}

impl Error for ProcedureError {}

/// The procedures of the prototype.
pub trait Procedures: Send + Sync {
    /// Renames the user and makes a group of the new name with them, both or neither.
    ///
    /// # Errors
    /// `Refused` where the caller may not; `Busy` where another change holds the user or the
    /// name; `Failed` where a step failed, what was done before it undone.
    fn rename_and_found(
        &self,
        context: &SecurityContext,
        user: UserId,
        name: &str,
    ) -> Result<GroupId, ProcedureError>;
}
