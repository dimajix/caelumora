//! The workspace as a library is handed it (issues 251, 516): as an agent's work uses it, cut into
//! a reader - what of the workspace of its session the work may use in its channel it reads, and
//! its files to read (`WorkspaceReader`) - and a writer - its files to change and its shell
//! (`WorkspaceWriter`) -, what using a workspace fails with (`WorkspaceError`), its files (`files`)
//! and its processes (`shell`), and what its storage answers them with (`StorageError`). The kernel
//! binds the reader and the writer to every piece of work and asks in the work's context at every
//! use (`caelumora_kernel::workspace::extension`).

pub mod files;
pub mod shell;

use crate::error::StorageGone;
use async_trait::async_trait;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::security::Refused;
use caelumora_domain::store::StoreError;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::text::Description;
use caelumora_domain::value::ValueError;
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use files::{WorkspaceFiles, WorkspaceFilesReader};
use shell::Shell;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// No such workspace, or not one the caller may use - one case, so
    /// that nothing can be probed.
    #[error("there is no workspace {0}")]
    NotFound(WorkspaceId),
    /// A storage the caller named, for a workspace to be made in, that is not configured.
    #[error("no storage named '{0}' is configured")]
    UnknownStorage(String),
    /// The storage a workspace lies in, since removed from the configuration.
    #[error(transparent)]
    StorageGone(#[from] StorageGone),
    #[error("a workspace belongs to a user")]
    OwnerNotAUser,
    #[error("the classification may not be given")]
    ClassificationRefused,
    #[error("you are not cleared for the classification of the workspace")]
    NotCleared,
    /// What its access list grants the caller is reading, not changing its
    /// files (issue 23).
    #[error("you may read the workspace {id}, not change its files")]
    ReadOnly {
        id: WorkspaceId,
        #[source]
        refused: Refused,
    },
    /// No workspace the caller may use in the channel they act in: none is
    /// attached, the channel does not use it, they may not read the channel
    /// or the workspace, or the two do not flow both ways - one case, so
    /// that nothing can be probed (issue 296).
    #[error("there is no workspace you can use in this channel")]
    NotUsableInChannel,
    /// The workspace of a name asked for lies where it is asked for, but in another storage than
    /// the one asked for (issue 251): neither reused nor replaced.
    #[error("the workspace '{0}' already exists where it is asked for, in another storage")]
    InAnotherStorage(Name),
    /// Its storage may not hold what is so classified (issue 251): a place
    /// with a shell or a remote side is cleared for so much.
    #[error("the storage '{0}' may not hold a workspace so classified")]
    StorageNotCleared(String),
    #[error(transparent)]
    Invalid(#[from] ValueError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Store(StoreError),
}

/// What the store reports, as the workspace's error: that it is not there - or not the caller's to
/// see - is its `NotFound`, what was asked for and not found (issue 323); any other error stays
/// the store's.
impl From<StoreError> for WorkspaceError {
    fn from(error: StoreError) -> Self {
        match error.not_found::<Workspace>() {
            Some(id) => Self::NotFound(id),
            None => Self::Store(error),
        }
    }
}

pub type WorkspaceResult<T> = Result<T, WorkspaceError>;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    /// A path that is not one inside a workspace, as the caller wrote it.
    #[error("'{0}' is not a path inside the workspace")]
    InvalidPath(String),
    #[error("'{0}' does not exist in the workspace")]
    NotFound(String),
    #[error("'{0}' exists already in the workspace")]
    Exists(String),
    #[error("'{0}' is a directory")]
    IsADirectory(String),
    #[error("'{0}' is not a directory")]
    NotADirectory(String),
    #[error("the directory '{0}' is not empty")]
    NotEmpty(String),
    #[error("the file is larger than {limit} bytes")]
    TooLarge { limit: u64 },
    /// The place of the workspace could not be used: what failed, never
    /// where on the host.
    #[error("the workspace's storage failed: {0}")]
    Unavailable(String),
    /// A process not known under the scope it was asked for - never started there, or forgotten a
    /// while after it ended.
    #[error("no process '{0}' is known here: it was never started here, or ended a while ago and its output was given then")]
    UnknownProcess(String),
}

pub type StorageResult<T> = Result<T, StorageError>;

/// The workspace of its session an agent's work may use in its channel, as the work reads it.
#[async_trait]
pub trait WorkspaceReader: Send + Sync {
    /// The workspace used.
    fn id(&self) -> WorkspaceId;

    /// Its name, unique where it lies.
    fn name(&self) -> &Name;

    /// What it holds, in a line; `None` if nobody said.
    fn description(&self) -> Option<&Description>;

    /// How its files are classified.
    fn classification(&self) -> &Classification;

    /// Whether processes can be run in it (issue 344).
    fn has_shell(&self) -> bool;

    /// Whether the work may change its files.
    async fn may_write(&self) -> bool;

    /// The workspace as it is now and its files to read - asked as reading them is asked -, through
    /// a reader of its files, which changes nothing.
    ///
    /// # Errors
    /// As `WorkspaceController::reader_in`.
    async fn files(&self) -> WorkspaceResult<(Workspace, Arc<dyn WorkspaceFilesReader>)>;
}

/// The workspace of its session an agent's work acts on in its channel: what a tool of a turn
/// changes its files by and runs its processes by, each use asked in the work's context as it is
/// made. Reading goes through the reader, in a tool too.
#[async_trait]
pub trait WorkspaceWriter: Send + Sync {
    /// The workspace and its files, to change them - asked as changing them is asked
    /// (`WriteWorkspace`). A handle that carries the right to change them, and writes no file
    /// larger than the workspaces take.
    ///
    /// # Errors
    /// As `WorkspaceController::files_in`.
    async fn files(&self) -> WorkspaceResult<(Workspace, Arc<dyn WorkspaceFiles>)>;

    /// The workspace and its shell as the work's channel sees it, the shell `None` where its
    /// storage runs no processes.
    ///
    /// # Errors
    /// As `WorkspaceController::shell_in`.
    async fn shell(&self) -> WorkspaceResult<(Workspace, Option<Arc<dyn Shell>>)>;
}
