//! Projects: what holds the results of sessions.
//!
//! Making a project is the `ProjectManager`'s, which holds the lifecycle of every one; deleting,
//! restoring and purging one, with the sessions that lie in it and what lies in its scope, are the
//! procedures of a project (`procedure`). What a project is, its name, description, members, access
//! list and where it lies, its `ProjectController` changes; reading it is the `ProjectView`'s.
//!
//! A session's own project is the session's: made, deleted, restored and purged with the session
//! (`session::procedure`), by the same lifecycle. A session is put into a project or taken out into
//! its own by `procedure::project::move_to`, which has `OwnProject` make it a new own where its own
//! was lifted.

mod controller;
mod manager;
mod own;
pub mod procedure;
mod spec;
mod view;

pub use controller::ProjectController;
pub use manager::ProjectManager;
pub(crate) use own::OwnProject;
pub use spec::ProjectSpec;
pub use view::ProjectView;

use anyhow::Error;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::store::StoreError;
use caelumora_domain::user::UserId;
use caelumora_domain::value::ValueError;
use caelumora_entity::scoped::ScopeNotEmpty;
use caelumora_locks::{ProcedureError, Uncovered};

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// No such project, or not one the caller may read - one case, so that nothing can be probed.
    #[error("there is no project {0}")]
    NotFound(ProjectId),
    /// Made or lifted where a shared project does not lie - it lies in the global scope or its
    /// owner's -, or a session's own project asked to be deleted, restored or purged by itself,
    /// which goes with its session, or to be lifted once it is shared.
    #[error(
        "a project lies in the global scope or its owner's; a session's own goes with the session"
    )]
    InvalidScope,
    #[error("there is no user {0}")]
    UnknownMember(UserId),
    #[error(transparent)]
    ScopeNotEmpty(#[from] ScopeNotEmpty),
    #[error(transparent)]
    Invalid(#[from] ValueError),
    #[error(transparent)]
    Store(StoreError),
    /// What the executor of procedures failed with (issue 593).
    #[error(transparent)]
    Procedure(#[from] ProcedureError),
    /// A session of the project another process holds (issue 554), to a caller who may not read
    /// that session: which one is not told (issue 659).
    #[error("a session of the project runs in another process")]
    SessionElsewhere,
    /// A step was handed a proof of a lock that does not cover what it changes: a fault of its
    /// procedure, shown to nobody.
    #[error(transparent)]
    Uncovered(#[from] Uncovered),
    /// A session of the project that could not be deleted, restored or purged with it.
    #[error("a session of the project: {0}")]
    Session(#[source] Error),
}

/// What the store reports, as the project's error: that it is not there - or not the caller's to
/// see - is its `NotFound`, what was asked for and not found (issue 323); any other error stays
/// the store's.
impl From<StoreError> for ProjectError {
    fn from(error: StoreError) -> Self {
        match error.not_found::<Project>() {
            Some(id) => Self::NotFound(id),
            None => Self::Store(error),
        }
    }
}

pub type ProjectResult<T> = Result<T, ProjectError>;
