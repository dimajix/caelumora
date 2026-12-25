//! How a workspace is reached (issue 251, part A): every workspace lies in a storage
//! (`WorkspaceStorage`), which makes and removes the place of a workspace there and hands out its
//! `WorkspaceFiles` - the one handle through which its files are read and written, writing no file
//! larger than its storage takes (`max_file_bytes`, a parameter of the storage). What only reads
//! holds its reading part, a `WorkspaceFilesReader`, which changes nothing (issue 516). Whatever
//! works on a workspace - the panel, uploads and downloads, the tools of agents - holds one of
//! them; nothing else reaches the files.
//!
//! What a caller writes as a path is made a `WorkspacePath` before any storage sees it: relative,
//! without `..`, so that no storage is ever handed one that leaves the workspace. An error never
//! names more of a path than the caller wrote.
//!
//! A storage may have a `Shell`, a capability the storage hands out itself for a scope
//! (`WorkspaceStorage::shell_for`), not its `WorkspaceFiles`: its processes run in the workspace's
//! directory, each seen only under the scope it was started with - a channel - and kept a while
//! after it ended. A storage knows its processes (`processes.rs`, issue 254): the storage lists
//! those that may still run and ends one when told, and none runs longer than the storage's
//! `max_run`.
//!
//! A storage is a backend (issue 324): it is made by the factory registered for its type - `local`
//! and `directory` here (`register_backends`), others by a plugin, such as the Open Terminal
//! storages of `caelumora-open-terminal` (issue 327) -, from its parameters, which that factory
//! reads and checks. What a storage outside this crate has to offer is this module's public API: a
//! `WorkspaceStorage` with its `WorkspaceFiles`, `WorkspaceFilesReader` and `Shell` - the handles
//! it hands out, which are the API's (`caelumora_api::workspace`, issue 516) -, the processes of
//! its storage kept in `Processes`, and its `max_run_secs` and `max_file_bytes` checked as
//! `check_max_run_secs` and `check_max_file_bytes` check them.

mod local;
mod local_shell;
mod processes;

pub use processes::{Process, ProcessKey, Processes};

use async_trait::async_trait;
use caelumora_api::component::{FactoryError, FactoryResult};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::workspace::files::WorkspaceFiles;
use caelumora_api::workspace::shell::Shell;
use caelumora_api::workspace::{StorageResult, WorkspaceError};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::config::DEFAULT_MAX_FILE_BYTES;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use caelumora_entity::dependent::Dependent;
use caelumora_factory::Backends;
use caelumora_factory::NamedBackends;
use std::fmt::Debug;
use std::sync::Arc;

/// A storage of workspaces (issue 251, part A): it makes and reaches the places of its workspaces;
/// a backend (issue 324).
#[async_trait]
pub trait WorkspaceStorage: Send + Sync + Debug {
    /// Makes the place of the workspace `id`: empty, but where a storage keeps its workspaces in
    /// a directory there already (`directory`).
    async fn create(&self, id: WorkspaceId) -> StorageResult<()>;
    /// Removes the place of the workspace `id`, with everything in it - the processes running there
    /// ended first (issue 254) -, but where a storage keeps its workspaces in a directory there
    /// already, which stays; nothing there is no error.
    async fn remove(&self, id: WorkspaceId) -> StorageResult<()>;
    /// The files of the workspace `id`: a handle that writes no file larger than the storage takes.
    async fn files_for(&self, id: WorkspaceId) -> StorageResult<Arc<dyn WorkspaceFiles>>;
    /// The shell of the workspace `id` as `scope` sees it - the processes started under that scope
    /// alone (issue 296) -, `None` where the storage has none.
    async fn shell_for(
        &self,
        id: WorkspaceId,
        scope: &str,
    ) -> StorageResult<Option<Arc<dyn Shell>>>;
    /// Whether it has a shell - asked without reaching one.
    fn has_shell(&self) -> bool;
    /// The processes of its workspaces that may still run (issue 254) - listed without reaching any
    /// place.
    fn processes(&self) -> Vec<ProcessKey>;
    /// Ends process `key` with everything it started, without asking anything (issue 254): for what
    /// the kernel decided may no longer run. One that ended meanwhile, or is no longer known, is no
    /// error; a place that is not running is not started for it.
    ///
    /// # Errors
    /// A `StorageError` of reaching its place.
    async fn end_process(&self, key: &ProcessKey) -> StorageResult<()>;
    /// Ends the processes of workspace `id` that may still run, as `end_process` ends one: what
    /// runs in a place goes before the place.
    ///
    /// # Errors
    /// A `StorageError` of reaching its place.
    async fn end_processes_of(&self, id: WorkspaceId) -> StorageResult<()> {
        for key in self.processes().into_iter().filter(|(workspace, _, _)| *workspace == id) {
            self.end_process(&key).await?;
        }
        Ok(())
    }
    /// Ends, as Caelumora ends (issue 297), what it ran that does not outlive it - the `local`
    /// shell's processes, which nothing would know of after a restart. A storage whose processes
    /// outlive Caelumora keeps them, as an Open Terminal instance does: the model can follow them
    /// by their id after a restart, and their bound ends them.
    async fn shutdown(&self) {}
    /// What may be put into this storage: the classification a workspace
    /// in it may have at most; `None` for no bound (issue 251, part B2).
    fn destination(&self) -> Option<&Classification>;
}

/// How long a process in a workspace may run unless its storage says otherwise (issue 254): an
/// hour.
pub const DEFAULT_MAX_RUN_SECS: u64 = 3600;

/// The `max_file_bytes` of a storage that names none - the largest file a person may put into a
/// workspace of it -, for its parameters' `#[serde(default = ...)]`.
pub fn default_max_file_bytes() -> u64 {
    DEFAULT_MAX_FILE_BYTES
}

/// Checks `bytes`, a storage's `max_file_bytes`, for the `Params::check` of its parameters.
///
/// # Errors
/// `FactoryError::InvalidParams` for none at all.
pub fn check_max_file_bytes(bytes: u64) -> FactoryResult<()> {
    if bytes == 0 {
        return Err(FactoryError::InvalidParams("max_file_bytes must be more than 0".to_string()));
    }
    Ok(())
}

/// The `max_run_secs` of a storage that names none - for its parameters'
/// `#[serde(default = ...)]`.
pub fn default_max_run_secs() -> u64 {
    DEFAULT_MAX_RUN_SECS
}

/// Checks `secs`, a storage's `max_run_secs` - how long a process in one of its workspaces may run
/// (issue 254) -, for the `Params::check` of its parameters.
///
/// # Errors
/// `FactoryError::InvalidParams` for none at all.
pub fn check_max_run_secs(secs: u64) -> FactoryResult<()> {
    if secs == 0 {
        return Err(FactoryError::InvalidParams("max_run_secs must be more than 0".to_string()));
    }
    Ok(())
}

/// Registers the storages of workspaces this crate brings with `backends`: `local` and
/// `directory`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register_backends(
    registrar: &str,
    backends: &mut Backends<dyn WorkspaceStorage>,
) -> Result<(), RegisteredTwice> {
    local::register_backends(registrar, backends)
}

/// The places of the workspaces, in the storages of workspaces by their names. A type of its own
/// so that this crate may implement `Dependent` for them: the storages by their names are the
/// factory's, and a workspace is the domain's.
pub(crate) struct WorkspacePlaces {
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
}

impl WorkspacePlaces {
    /// The places in `storages`.
    pub fn new(storages: Arc<NamedBackends<dyn WorkspaceStorage>>) -> Self {
        Self { storages }
    }
}

/// The place of a workspace goes with it: removed by the storage it lies in, as the workspace is
/// purged or discarded.
#[async_trait]
impl Dependent<Workspace> for WorkspacePlaces {
    /// # Errors
    /// As `StoreError::Backend`, a storage no longer configured or one that cannot remove it.
    async fn purge(&self, workspace: &Workspace) -> StoreResult<()> {
        let removed = async {
            self.storages.kept_in(&workspace.storage)?.remove(workspace.id).await?;
            Ok::<_, WorkspaceError>(())
        };
        removed.await.map_err(|e| {
            StoreError::Backend(format!(
                "the place of workspace {} cannot be removed: {e}",
                workspace.id
            ))
        })
    }
}
