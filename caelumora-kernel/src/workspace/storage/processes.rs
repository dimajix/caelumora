//! The processes of the workspaces of one storage (issue 254): each by its workspace, the scope it
//! was started with and its id. A storage's shells enter a process as they start it, so that none
//! is started past it, and the storage lists those that may still run - for the kernel, which ends
//! what may no longer run where it was started. What a shell keeps of a process besides is its own
//! (`P`).
//!
//! A process is kept while it may run and for `KEPT_AFTER_END` after it ended, so that its output
//! can still be asked for - as Open Terminal keeps its processes.
//!
//! `Processes` and `Process` are public, so that a storage outside the kernel keeps its processes
//! as the kernel's do (issue 327).

use caelumora_api::workspace::{StorageError, StorageResult};
use caelumora_domain::workspace::WorkspaceId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a process is kept after it ended.
pub(super) const KEPT_AFTER_END: Duration = Duration::from_secs(300);

/// A process, as its storage knows it: its workspace, the scope it was started with, its id.
pub type ProcessKey = (WorkspaceId, String, String);

/// A lock of these few, never held across an await, taken also if a holder
/// panicked: nothing under it is left half changed.
pub(super) fn locked<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A process as a shell keeps it: when it ended, as far as it knows.
pub trait Process {
    /// When it ended; `None` while it may run.
    fn ended(&self) -> Option<Instant>;
}

/// A process shared between the storage and the shells that follow it.
impl<T: Process + ?Sized> Process for Arc<T> {
    fn ended(&self) -> Option<Instant> {
        T::ended(self)
    }
}

/// The processes of the workspaces of one storage.
#[derive(Debug)]
pub struct Processes<P> {
    processes: Mutex<HashMap<ProcessKey, P>>,
}

impl<P> Default for Processes<P> {
    fn default() -> Self {
        Self { processes: Mutex::default() }
    }
}

impl<P: Process + Clone> Processes<P> {
    /// The processes, those ended longer ago than `KEPT_AFTER_END` forgotten.
    fn kept(&self) -> MutexGuard<'_, HashMap<ProcessKey, P>> {
        let mut processes = locked(&self.processes);
        processes
            .retain(|_, process| process.ended().is_none_or(|at| at.elapsed() < KEPT_AFTER_END));
        processes
    }

    pub fn insert(&self, key: ProcessKey, process: P) {
        self.kept().insert(key, process);
    }

    /// Process `key`.
    ///
    /// # Errors
    /// `UnknownProcess` if it was never started, or ended a while ago.
    pub fn get(&self, key: &ProcessKey) -> StorageResult<P> {
        self.kept().get(key).cloned().ok_or_else(|| StorageError::UnknownProcess(key.2.clone()))
    }

    /// The processes that may still run.
    pub fn running(&self) -> Vec<ProcessKey> {
        self.kept()
            .iter()
            .filter(|(_, process)| process.ended().is_none())
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// Forgets the processes of workspace `id`: they ended with its place.
    pub fn forget(&self, id: WorkspaceId) {
        self.kept().retain(|(workspace, _, _), _| *workspace != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default)]
    struct Fake(Mutex<Option<Instant>>);

    impl Process for Fake {
        fn ended(&self) -> Option<Instant> {
            *locked(&self.0)
        }
    }

    fn key(workspace: WorkspaceId, id: &str) -> ProcessKey {
        (workspace, "channel".to_string(), id.to_string())
    }

    #[test]
    fn a_process_is_listed_while_it_may_run_and_kept_a_while_after() {
        let processes = Processes::default();
        let (workspace, other) = (WorkspaceId::new(), WorkspaceId::new());
        let running = Arc::new(Fake::default());
        let ended = Arc::new(Fake::default());
        let long_ended = Arc::new(Fake::default());
        processes.insert(key(workspace, "running"), Arc::clone(&running));
        processes.insert(key(workspace, "ended"), Arc::clone(&ended));
        processes.insert(key(other, "long ended"), Arc::clone(&long_ended));
        *locked(&ended.0) = Some(Instant::now());
        *locked(&long_ended.0) = Instant::now().checked_sub(KEPT_AFTER_END);

        assert_eq!(processes.running(), [key(workspace, "running")], "only what may still run");
        assert!(processes.get(&key(workspace, "ended")).is_ok(), "kept a while after it ended");
        assert!(
            matches!(
                processes.get(&key(other, "long ended")),
                Err(StorageError::UnknownProcess(id)) if id == "long ended"
            ),
            "forgotten after that"
        );
        assert!(
            matches!(
                processes.get(&(workspace, "elsewhere".to_string(), "running".to_string())),
                Err(StorageError::UnknownProcess(_))
            ),
            "under its scope alone"
        );

        processes.forget(workspace);
        assert!(
            processes.running().is_empty() && processes.get(&key(workspace, "ended")).is_err(),
            "gone with its workspace"
        );
    }
}
