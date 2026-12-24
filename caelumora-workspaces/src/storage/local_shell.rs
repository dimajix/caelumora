//! The shell of the `local` storage (issue 251): commands run with `bash -c` in the workspace's
//! directory on Caelumora's host, as its user - so it is opt-in (`shell` of the storage) and meant
//! for development, tests, and a program of one person, whose commands are its user's.
//!
//! - Each process runs in a process group of its own, and killing it kills the group: what it
//!   started goes with it.
//! - Its environment is cleared but for `PATH`, `HOME` (the workspace), `LANG`, `TERM=dumb`,
//!   `NO_COLOR`, `PWD` and `CAELUMORA_WORKSPACE`: nothing of Caelumora's own environment - no
//!   secret - reaches a process; unless the storage hands it on (`Environment::Inherit`), for a
//!   program of one person whose commands are its user's. Its `PWD` is the workspace's directory
//!   either way, so that `pwd` tells where it runs, not where Caelumora was started.
//! - What it prints is kept up to `KEPT_OUTPUT`, the oldest dropped first, and the process as long
//!   as its storage keeps processes (`processes::KEPT_AFTER_END`). The lock of its output, never
//!   held across an await, is taken also when a holder panicked: nothing under it is left half
//!   changed.
//! - Processes are kept by the storage, not by a call, so that one outlives the call that started
//!   it - for at most the storage's `max_run`, after which it is killed (issue 254); a process
//!   still running when Caelumora ends is not killed by it.

use super::processes::{Process, Processes};
use super::ProcessKey;
use async_trait::async_trait;
use caelumora_api::workspace::shell::Shell;
use caelumora_api::workspace::{StorageError, StorageResult};
use caelumora_commons::sync::locked;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_domain::workspace::{ProcessState, ProcessStatus};
use nix::sys::signal::{killpg, Signal};
use nix::unistd::Pid;
use serde::Deserialize;
use std::env;
use std::path::PathBuf;
use std::process::Stdio;
use std::str;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process;
use tokio::sync::watch;
use tokio::time;
use tokio_util::task::AbortOnDropHandle;
use tracing::info;
use uuid::Uuid;

/// How much of a process's output is kept; older output is dropped.
const KEPT_OUTPUT: usize = 1024 * 1024;
/// How long output is still read once the process ended - what it left running may hold its output
/// open.
const OUTPUT_AFTER_END: Duration = Duration::from_millis(500);
/// How long a kill waits for the process to end.
const KILL_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy)]
struct End {
    status: ProcessStatus,
    exit_code: Option<i32>,
    at: Instant,
}

/// What a process printed: the newest `KEPT_OUTPUT` bytes, after `dropped` older ones.
#[derive(Debug, Default)]
struct Output {
    bytes: Vec<u8>,
    dropped: u64,
}

/// What the process's task and its callers share.
#[derive(Debug)]
struct Running {
    output: Mutex<Output>,
    end: watch::Sender<Option<End>>,
    killed: AtomicBool,
}

impl Running {
    /// Kills the process group `group`, if the process still runs; marked first, so that its task
    /// tells it killed.
    fn kill(&self, group: Option<Pid>) {
        if self.end.borrow().is_none() {
            self.killed.store(true, Ordering::SeqCst);
            if let Some(group) = group {
                // Gone already is no error: it ended meanwhile.
                let _ = killpg(group, Signal::SIGKILL);
            }
        }
    }
}

/// A process of the `local` shell, as its storage keeps it.
#[derive(Debug)]
pub(super) struct LocalProcess {
    running: Arc<Running>,
    /// Its process group, the process's own id.
    group: Option<Pid>,
    /// Waits for it and reads its output; aborted - and the process killed - when it is forgotten.
    _task: AbortOnDropHandle<()>,
}

impl Process for LocalProcess {
    fn ended(&self) -> Option<Instant> {
        self.running.end.borrow().map(|end| end.at)
    }
}

/// The processes of the workspaces of a `local` storage.
pub(super) type LocalProcesses = Processes<Arc<LocalProcess>>;

/// What a process is given of the environment Caelumora runs in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Environment {
    /// Nothing but `PATH`, the workspace as its `HOME`: no secret of Caelumora's reaches it.
    #[default]
    Isolated,
    /// All of it, its `HOME` too: the commands of a program of one person are its user's, who
    /// needs their tools, their configuration and their keys there (issue 554).
    Inherit,
}

/// The shell of one workspace, as one scope sees it.
#[derive(Debug)]
pub(super) struct LocalShell {
    pub(super) dir: PathBuf,
    pub(super) workspace: WorkspaceId,
    pub(super) scope: String,
    pub(super) processes: Arc<LocalProcesses>,
    /// How long a process may run.
    pub(super) max_run: Duration,
    pub(super) environment: Environment,
}

impl LocalShell {
    fn key(&self, id: &str) -> ProcessKey {
        (self.workspace, self.scope.clone(), id.to_string())
    }
}

/// Reads `from` into the output until it ends.
async fn pump(from: Option<impl AsyncRead + Unpin>, running: &Running) {
    let Some(mut from) = from else { return };
    let mut buffer = [0u8; 8192];
    while let Ok(read) = from.read(&mut buffer).await {
        if read == 0 {
            break;
        }
        let mut output = locked(&running.output);
        output.bytes.extend_from_slice(&buffer[..read]);
        if output.bytes.len() > KEPT_OUTPUT {
            let excess = output.bytes.len() - KEPT_OUTPUT;
            output.bytes.drain(..excess);
            output.dropped += excess as u64;
        }
    }
}

/// How much of `bytes` is complete text: all of it, but for a character
/// cut off at its end, which the next read completes.
fn complete(bytes: &[u8]) -> usize {
    match str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => bytes.len(),
    }
}

/// Process `id` as it stands, with what it printed since `offset`.
fn state(id: &str, running: &Running, offset: u64) -> ProcessState {
    let end = *running.end.borrow();
    let output = locked(&running.output);
    let truncated = offset < output.dropped;
    let start = (offset.saturating_sub(output.dropped) as usize).min(output.bytes.len());
    let rest = &output.bytes[start..];
    // A character cut off is given once it is whole - or as it is once the process ended and
    // nothing completes it.
    let taken = if end.is_some() { rest.len() } else { complete(rest) };
    ProcessState {
        id: id.to_string(),
        status: end.map_or(ProcessStatus::Running, |end| end.status),
        exit_code: end.and_then(|end| end.exit_code),
        output: String::from_utf8_lossy(&rest[..taken]).replace('\r', ""),
        next_offset: output.dropped + (start + taken) as u64,
        truncated,
    }
}

#[async_trait]
impl Shell for LocalShell {
    async fn start(&self, command: &str) -> StorageResult<String> {
        let mut bash = process::Command::new("bash");
        bash.arg("-c").arg(command).current_dir(&self.dir);
        if self.environment == Environment::Isolated {
            let path = env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
            bash.env_clear().env("PATH", path).env("HOME", &self.dir).env("LANG", "C.UTF-8");
        }
        let mut child = bash
            .env("TERM", "dumb")
            .env("NO_COLOR", "1")
            .env("CAELUMORA_WORKSPACE", &self.dir)
            .env("PWD", &self.dir)
            .env_remove("OLDPWD")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                StorageError::Unavailable(format!("the shell could not be started: {}", e.kind()))
            })?;
        let group = child.id().and_then(|pid| i32::try_from(pid).ok()).map(Pid::from_raw);
        let running = Arc::new(Running {
            output: Mutex::default(),
            end: watch::channel(None).0,
            killed: AtomicBool::new(false),
        });

        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let shared = Arc::clone(&running);
        let (max_run, workspace) = (self.max_run, self.workspace);
        let task = tokio::spawn(async move {
            let reading = Arc::clone(&shared);
            let mut pumps = AbortOnDropHandle::new(tokio::spawn(async move {
                tokio::join!(pump(stdout, &reading), pump(stderr, &reading));
            }));
            let exit = match time::timeout(max_run, child.wait()).await {
                Ok(exit) => exit,
                Err(_) => {
                    info!(%workspace, "A process ran as long as it may and is killed");
                    shared.kill(group);
                    child.wait().await
                }
            };
            let _ = time::timeout(OUTPUT_AFTER_END, &mut pumps).await;
            let killed = shared.killed.load(Ordering::SeqCst);
            let (status, exit_code) = match exit {
                Ok(_) if killed => (ProcessStatus::Killed, None),
                Ok(exit) => match exit.code() {
                    Some(code) => (ProcessStatus::Completed, Some(code)),
                    None => (ProcessStatus::Failed, None),
                },
                Err(_) => (ProcessStatus::Failed, None),
            };
            shared.end.send_replace(Some(End { status, exit_code, at: Instant::now() }));
        });

        let id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let process =
            Arc::new(LocalProcess { running, group, _task: AbortOnDropHandle::new(task) });
        self.processes.insert(self.key(&id), process);
        Ok(id)
    }

    async fn output(&self, id: &str, offset: u64, wait: Duration) -> StorageResult<ProcessState> {
        let process = self.processes.get(&self.key(id))?;
        let mut end = process.running.end.subscribe();
        let _ = time::timeout(wait, end.wait_for(Option::is_some)).await;
        Ok(state(id, &process.running, offset))
    }

    async fn kill(&self, id: &str, offset: u64) -> StorageResult<ProcessState> {
        let process = self.processes.get(&self.key(id))?;
        process.running.kill(process.group);
        let mut end = process.running.end.subscribe();
        let _ = time::timeout(KILL_WAIT, end.wait_for(Option::is_some)).await;
        Ok(state(id, &process.running, offset))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    /// The shell of a workspace in `dir`, as the scope "channel" sees it, whose processes may run
    /// for `max_run`.
    fn bounded(dir: &Path, max_run: Duration) -> LocalShell {
        LocalShell {
            dir: dir.to_path_buf(),
            workspace: WorkspaceId::new(),
            scope: "channel".to_string(),
            processes: Arc::default(),
            max_run,
            environment: Environment::Isolated,
        }
    }

    fn shell(dir: &Path) -> LocalShell {
        bounded(dir, Duration::from_secs(3600))
    }

    /// The shell of the same workspace as `scope` sees it.
    fn seen_from(shell: &LocalShell, scope: &str) -> LocalShell {
        LocalShell {
            dir: shell.dir.clone(),
            workspace: shell.workspace,
            scope: scope.to_string(),
            processes: Arc::clone(&shell.processes),
            max_run: shell.max_run,
            environment: shell.environment,
        }
    }

    /// Whether anything of the process group of process `id` still runs.
    fn group_runs(shell: &LocalShell, id: &str) -> bool {
        let group = shell.processes.get(&shell.key(id)).unwrap().group.unwrap();
        !Command::new("pgrep").args(["-g", &group.to_string()]).output().unwrap().stdout.is_empty()
    }

    const LONG: Duration = Duration::from_secs(10);

    #[tokio::test]
    async fn a_command_runs_in_the_workspace_and_its_output_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let shell = shell(dir.path());
        let id = shell.start("echo hello; pwd; echo oops >&2; exit 3").await.unwrap();
        let done = shell.output(&id, 0, LONG).await.unwrap();
        assert_eq!((done.status, done.exit_code), (ProcessStatus::Completed, Some(3)));
        let real = fs::canonicalize(dir.path()).unwrap();
        assert!(
            done.output.contains("hello")
                && done.output.contains(&real.display().to_string())
                && done.output.contains("oops"),
            "{:?}",
            done.output
        );
        let again = shell.output(&id, done.next_offset, Duration::ZERO).await.unwrap();
        assert_eq!(again.output, "", "nothing new past the offset");
    }

    #[tokio::test]
    async fn a_process_sees_nothing_of_caelumora_s_environment() {
        let dir = tempfile::tempdir().unwrap();
        let shell = shell(dir.path());
        let id = shell.start("env | sort").await.unwrap();
        let done = shell.output(&id, 0, LONG).await.unwrap();
        let names: Vec<&str> = done
            .output
            .lines()
            .filter_map(|line| line.split('=').next())
            .filter(|name| !["PWD", "SHLVL", "_"].contains(name))
            .collect();
        assert_eq!(
            names,
            ["CAELUMORA_WORKSPACE", "HOME", "LANG", "NO_COLOR", "PATH", "TERM"],
            "{}",
            done.output
        );
    }

    #[tokio::test]
    async fn a_process_is_seen_under_its_scope_alone() {
        let dir = tempfile::tempdir().unwrap();
        let shell = shell(dir.path());
        let id = shell.start("true").await.unwrap();
        let elsewhere = seen_from(&shell, "other").output(&id, 0, Duration::ZERO).await;
        assert!(matches!(elsewhere, Err(StorageError::UnknownProcess(_))), "{elsewhere:?}");
    }

    #[tokio::test]
    async fn a_long_process_is_handed_back_running_and_killed_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let shell = shell(dir.path());
        let id = shell.start("echo started; sleep 30 & sleep 30").await.unwrap();
        let running = shell.output(&id, 0, Duration::from_millis(300)).await.unwrap();
        assert_eq!(running.status, ProcessStatus::Running);
        assert!(running.output.contains("started"), "{:?}", running.output);
        assert_eq!(shell.processes.running(), [shell.key(&id)], "listed while it runs");
        let killed = shell.kill(&id, running.next_offset).await.unwrap();
        assert_eq!(killed.status, ProcessStatus::Killed);
        assert!(!group_runs(&shell, &id), "nothing of its group runs on");
        assert!(shell.processes.running().is_empty(), "no longer listed");
    }

    #[tokio::test]
    async fn a_process_that_runs_as_long_as_it_may_is_killed_with_what_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let shell = bounded(dir.path(), Duration::from_millis(300));
        let id = shell.start("echo started; sleep 30 & sleep 30").await.unwrap();
        let ended = shell.output(&id, 0, LONG).await.unwrap();
        assert_eq!((ended.status, ended.exit_code), (ProcessStatus::Killed, None));
        assert!(ended.output.contains("started"), "{:?}", ended.output);
        assert!(!group_runs(&shell, &id), "nothing of its group runs on");
    }

    #[test]
    fn output_is_given_from_the_offset_and_says_what_was_dropped() {
        let running = Running {
            output: Mutex::new(Output { bytes: "héllo".as_bytes().to_vec(), dropped: 10 }),
            end: watch::channel(None).0,
            killed: AtomicBool::new(false),
        };
        let all = state("x", &running, 10);
        assert_eq!((all.output.as_str(), all.next_offset, all.truncated), ("héllo", 16, false));
        assert!(state("x", &running, 4).truncated, "what was before the kept output is dropped");
        locked(&running.output).bytes.extend_from_slice(&[0xc3]);
        let cut = state("x", &running, 10);
        assert_eq!(
            (cut.output.as_str(), cut.next_offset),
            ("héllo", 16),
            "a character cut off waits to be whole"
        );
    }
}
