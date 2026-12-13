//! The processes of a workspace as a library is handed them (issue 251): its `Shell`, and how
//! running a command is called (`RUN_COMMAND`, `run_description`), shown (`SHELL_PRESENTATION`) and
//! answered - by its `ProcessState` with the end of its output (`ProcessState::keeping_last`, by
//! default `MAX_OUTPUT_BYTES`), read back by `process_state` -, and killed if the call is dropped
//! while it waits (`kill_on_drop`); how it is served is the kernel's
//! (`caelumora_kernel::workspace::storage`).

use super::{StorageError, StorageResult};
use crate::end_on_drop::EndOnDrop;
use async_trait::async_trait;
use caelumora_domain::operation::ToolPresentation;
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::workspace::ProcessState;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

/// The name of the call that runs a command in a workspace (issue 251).
pub const RUN_COMMAND: &str = "run_command";

/// How a shell command is shown (issue 251): its `command` as a line of code, its `output` as a
/// terminal shows it, and its exit code.
pub const SHELL_PRESENTATION: ToolPresentation = ToolPresentation::new("shell");

/// What a call of `RUN_COMMAND` does, in words for a person - an approver, a frontend, whoever
/// searches a history (issues 586, 587): the command, whole.
pub fn run_description(command: &str) -> String {
    format!("Run in the workspace:\n{command}")
}

/// Where the process `result` tells of stands, as a frontend reads it back to show it (issue 586):
/// of a call presented `shell` that answered, its `ProcessState`; none for a call presented
/// otherwise, one that did not answer, and an answer that is no such state.
pub fn process_state(result: &ToolCallResult) -> Option<ProcessState> {
    let of_a_process = result.presentation == SHELL_PRESENTATION && result.status.is_ok();
    of_a_process.then(|| serde_json::from_str(&result.content).ok()).flatten()
}

/// How much of a process's output a call's result holds, its end, unless configured otherwise: what
/// the workspace's tool gives its model, and what a person's call keeps (issue 587).
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// How long the kill of a dropped call's process may take.
const KILL_WITHIN: Duration = Duration::from_secs(5);

/// Kills the process `id` of `shell` if the guard is dropped before it is disarmed: a call dropped
/// while it waits for its process - its turn cancelled or stopped - kills the process, which would
/// go on writing into the workspace after the call that started it.
pub fn kill_on_drop(shell: Arc<dyn Shell>, id: String) -> EndOnDrop {
    let what = format!("the process {id}");
    EndOnDrop::new(what, KILL_WITHIN, async move { shell.kill(&id, 0).await.map(drop) })
}

/// Processes in a workspace (issue 251) as one scope sees them: started at once, followed by what
/// they print, killed with everything they started. A shell is bound to its scope when it is made
/// (`WorkspaceStorage::shell_for`, issue 296) and sees the processes started under it alone; for a
/// storage a scope is any text.
#[async_trait]
pub trait Shell: Send + Sync + Debug {
    /// Starts `command` in the workspace's directory; answers its id at once.
    async fn start(&self, command: &str) -> StorageResult<String>;
    /// What process `id` printed since `offset`, once it ended or `wait` is over, whichever is
    /// first.
    async fn output(&self, id: &str, offset: u64, wait: Duration) -> StorageResult<ProcessState>;
    /// Ends process `id` and what it started; what it printed since `offset`.
    async fn kill(&self, id: &str, offset: u64) -> StorageResult<ProcessState>;

    /// Ends process `id` with everything it started, as a storage ends one when told
    /// (`WorkspaceStorage::end_process`): one that ended meanwhile, or is no longer known, is no
    /// error.
    ///
    /// # Errors
    /// A `StorageError` of reaching its place.
    async fn end(&self, id: &str) -> StorageResult<()> {
        match self.kill(id, 0).await {
            Ok(_) | Err(StorageError::UnknownProcess(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
}
