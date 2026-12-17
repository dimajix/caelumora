//! The processes of a workspace as a library is handed them (issue 251): its `Shell`, how a
//! command is run - the one way, for a person's `/workspace run` and an agent's `run_command` alike
//! (`run`, issue 645) -, and how running one is called (`RUN_COMMAND`, `run_description`), shown
//! (`SHELL_PRESENTATION`) and answered - by its `ProcessState` with the end of its output
//! (`ProcessState::keeping_last`, by default `MAX_OUTPUT_BYTES`), read back by `process_state`; how
//! it is served is the kernel's (`caelumora_kernel::workspace::storage`).

use super::{StorageError, StorageResult};
use crate::end_on_drop::EndOnDrop;
use async_trait::async_trait;
use caelumora_domain::operation::CallPresentation;
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::workspace::{ProcessState, ProcessStatus};
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

/// The name of the call that runs a command in a workspace (issue 251).
pub const RUN_COMMAND: &str = "run_command";

/// How a shell command is shown (issue 251): its `command` as a line of code, its `output` as a
/// terminal shows it, and its exit code.
pub const SHELL_PRESENTATION: CallPresentation = CallPresentation::new("shell");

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

/// How long one wait for a process's output lasts, followed until it ends, before it is asked for
/// again.
const FOLLOW_FOR: Duration = Duration::from_secs(30);

/// How long a run follows its process (`run`, issue 645).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// For a while at most: as an agent's `run_command` follows it, then handing back one still
    /// running, with what it printed so far.
    Waited(Duration),
    /// Until it ended, keeping the last `keep` bytes of all it printed: as a person's
    /// `/workspace run` follows it.
    Ended { keep: usize },
}

/// Starts `command` in `shell` and follows its process as `until` says - the one way a command is
/// run in a workspace. A run dropped while it follows - its call cancelled or stopped - kills the
/// process, which would go on writing into the workspace after the call that started it.
///
/// # Errors
/// A `StorageError` of starting or reaching the process.
pub async fn run(
    shell: &Arc<dyn Shell>,
    command: &str,
    until: Until,
) -> StorageResult<ProcessState> {
    let id = shell.start(command).await?;
    let guard = kill_on_drop(Arc::clone(shell), id.clone());
    let state = match until {
        Until::Waited(wait) => shell.output(&id, 0, wait).await,
        Until::Ended { keep } => followed(&**shell, &id, keep).await,
    };
    guard.disarm();
    state
}

/// The process `id` of `shell`, followed until it ended, with the last `keep` bytes of all it
/// printed.
async fn followed(shell: &dyn Shell, id: &str, keep: usize) -> StorageResult<ProcessState> {
    let mut state = shell.output(id, 0, FOLLOW_FOR).await?.keeping_last(keep);
    while state.status == ProcessStatus::Running {
        let next = shell.output(id, state.next_offset, FOLLOW_FOR).await?;
        let output = state.output + &next.output;
        let truncated = state.truncated || next.truncated;
        state = ProcessState { output, truncated, ..next }.keeping_last(keep);
    }
    Ok(state)
}

/// Kills the process `id` of `shell` if the guard is dropped before it is disarmed.
fn kill_on_drop(shell: Arc<dyn Shell>, id: String) -> EndOnDrop {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::future;
    use std::sync::Mutex;
    use tokio::{task, time};

    /// A shell whose process printed `chunks`, one each time it is asked, running until the last -
    /// or, `waiting`, never answering - and which records the processes it was told to kill.
    #[derive(Debug, Default)]
    struct Printing {
        chunks: Mutex<Vec<String>>,
        waiting: bool,
        killed: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl Shell for Printing {
        async fn start(&self, _command: &str) -> StorageResult<String> {
            Ok("x".to_string())
        }

        async fn output(&self, id: &str, offset: u64, _: Duration) -> StorageResult<ProcessState> {
            if self.waiting {
                return future::pending().await;
            }
            let mut chunks = self.chunks.lock().unwrap();
            let output = chunks.remove(0);
            let ended = chunks.is_empty();
            Ok(ProcessState {
                id: id.to_string(),
                status: if ended { ProcessStatus::Completed } else { ProcessStatus::Running },
                exit_code: ended.then_some(0),
                next_offset: offset + output.len() as u64,
                output,
                truncated: false,
            })
        }

        async fn kill(&self, id: &str, _offset: u64) -> StorageResult<ProcessState> {
            self.killed.lock().unwrap().push(id.to_string());
            Err(StorageError::UnknownProcess(id.to_string()))
        }
    }

    fn printing(chunks: Vec<String>) -> Arc<dyn Shell> {
        Arc::new(Printing { chunks: Mutex::new(chunks), ..Printing::default() })
    }

    #[tokio::test]
    async fn a_process_is_followed_until_it_ended_and_the_end_of_its_output_kept() {
        let half = MAX_OUTPUT_BYTES * 2 / 3;
        let shell = printing(vec!["a".repeat(half), "b".repeat(half), "c".to_string()]);
        let until = Until::Ended { keep: MAX_OUTPUT_BYTES };
        let state = run(&shell, "x", until).await.unwrap();
        assert_eq!((state.status, state.exit_code), (ProcessStatus::Completed, Some(0)));
        assert_eq!(state.output.len(), MAX_OUTPUT_BYTES, "as much as a result keeps");
        assert!(state.output.ends_with(&format!("{}c", "b".repeat(half))), "its end");
        assert!(state.truncated, "and that its beginning was dropped");
    }

    #[tokio::test]
    async fn a_process_waited_for_is_handed_back_as_it_stands() {
        let shell = printing(vec!["a".to_string(), "b".to_string()]);
        let state = run(&shell, "x", Until::Waited(Duration::from_secs(1))).await.unwrap();
        assert_eq!((state.status, state.output.as_str()), (ProcessStatus::Running, "a"));
    }

    /// A run dropped while it follows its process - its call cancelled or stopped - kills the
    /// process, which would go on writing into the workspace after the call that started it.
    #[tokio::test]
    async fn a_run_dropped_while_it_follows_kills_its_process() {
        let killed = Arc::new(Mutex::new(Vec::new()));
        let waiting =
            Printing { waiting: true, killed: Arc::clone(&killed), ..Printing::default() };
        let shell: Arc<dyn Shell> = Arc::new(waiting);
        let until = Until::Ended { keep: MAX_OUTPUT_BYTES };
        let dropped = time::timeout(Duration::from_millis(50), run(&shell, "x", until)).await;
        assert!(dropped.is_err(), "it never ended, and was dropped");
        time::timeout(Duration::from_secs(5), async {
            while killed.lock().unwrap().is_empty() {
                task::yield_now().await;
            }
        })
        .await
        .expect("its process is killed");
        assert_eq!(*killed.lock().unwrap(), ["x"]);
    }
}
