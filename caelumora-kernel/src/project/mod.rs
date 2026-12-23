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
pub(crate) use manager::lifecycle_of_projects;
pub use manager::ProjectManager;
pub(crate) use own::OwnProject;
pub use spec::ProjectSpec;
pub use view::ProjectView;

use anyhow::Error;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::scope::ScopeNotEmpty;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreError;
use caelumora_domain::user::UserId;
use caelumora_domain::value::ValueError;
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
    /// A session of the project it would change runs in another process: named to a caller who
    /// may read that session, `None` to one who may read the project alone.
    #[error("{} runs in another process", running_elsewhere(*.0))]
    RunsElsewhere(Option<SessionId>),
    /// Caelumora is ending: nothing is started or changed any more.
    #[error("Caelumora is shutting down: nothing is started or changed any more")]
    ShuttingDown,
    /// A fault of the procedure, the executor's or a step's proof that does not cover what it
    /// changes (`Uncovered`), or of the leases of its sessions: a failure judged along its chain.
    #[error("{0}")]
    Failed(#[source] Error),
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

/// A step's proof that does not cover what it changes: a fault of the procedure that handed it.
impl From<Uncovered> for ProjectError {
    fn from(error: Uncovered) -> Self {
        Self::Failed(error.into())
    }
}

/// What the executor of procedures answered instead of carrying one out, in the project's terms:
/// a session that runs in another process named, an ending process as `ShuttingDown`, and any
/// other answer as a fault of the procedure.
impl From<ProcedureError> for ProjectError {
    fn from(error: ProcedureError) -> Self {
        match error {
            ProcedureError::RunsElsewhere(id) => Self::RunsElsewhere(Some(id)),
            ProcedureError::ShuttingDown | ProcedureError::Gone => Self::ShuttingDown,
            fault @ (ProcedureError::Nested
            | ProcedureError::Ended
            | ProcedureError::Unleased(..)) => Self::Failed(fault.into()),
        }
    }
}

pub type ProjectResult<T> = Result<T, ProjectError>;

/// The session that runs in another process, as `ProjectError::RunsElsewhere` names it: by its id,
/// or as a session of the project where the caller may not read it.
fn running_elsewhere(session: Option<SessionId>) -> String {
    match session {
        Some(id) => format!("the session {id}"),
        None => "a session of the project".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::ProjectError;
    use caelumora_domain::session::SessionId;
    use caelumora_locks::ProcedureError;

    /// A session of the project that runs in another process is named to who may read it, and
    /// told as a session of the project otherwise: one fact, with its name or without.
    #[test]
    fn a_session_running_elsewhere_is_named_or_told_as_one_of_the_project() {
        let id = SessionId::new();
        let named = ProjectError::RunsElsewhere(Some(id)).to_string();
        assert_eq!(named, format!("the session {id} runs in another process"), "named");
        let unnamed = ProjectError::RunsElsewhere(None).to_string();
        assert_eq!(unnamed, "a session of the project runs in another process", "unnamed");
    }

    /// What the executor answers instead of carrying a procedure of a project out is the project's
    /// error in its own terms.
    #[test]
    fn what_the_executor_answers_is_told_in_the_projects_terms() {
        let id = SessionId::new();
        let elsewhere = ProjectError::from(ProcedureError::RunsElsewhere(id));
        assert!(
            matches!(elsewhere, ProjectError::RunsElsewhere(Some(of)) if of == id),
            "{elsewhere:?}"
        );
        let ending = ProjectError::from(ProcedureError::Gone);
        assert!(matches!(ending, ProjectError::ShuttingDown), "{ending:?}");
        let fault = ProjectError::from(ProcedureError::Ended);
        let kept = match &fault {
            ProjectError::Failed(cause) => cause.downcast_ref::<ProcedureError>().is_some(),
            _ => false,
        };
        assert!(kept, "a failure that keeps its cause, not {fault:?}");
    }
}
