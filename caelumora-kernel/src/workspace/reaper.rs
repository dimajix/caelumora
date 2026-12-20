//! The `ProcessReaper` (issues 254, 344): ends the processes of the storages that nobody may run
//! any longer, and those of a stopped session's channels.
//!
//! A process in a workspace is its channel's - the scope of its shell - and runs on only as long as
//! some current participant of the channel could start it there, as `WorkspaceController::shell_in`
//! asks: a task ends every other process its storage lists, at each event that can change the
//! answer and besides every `PROCESSES_CHECKED_EVERY`.

use super::WorkspaceManager;
use crate::agent::AgentManager;
use crate::backend::NamedBackends;
use crate::user::UserManager;
use crate::workspace::storage::{ProcessKey, WorkspaceStorage};
use caelumora_api::component::{ComponentError, ComponentResult};
use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::{self, Channel, ChannelId, Participant};
use caelumora_domain::event::{EntityChange, GlobalEvent};
use caelumora_domain::security::Grant;
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreResultExt, Stored};
use caelumora_domain::user::User;
use caelumora_domain::workspace::Workspace;
use caelumora_events::bus::EventBus;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use futures::future::join_all;
use std::fmt;
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::time;
use tokio_util::task::AbortOnDropHandle;
use tracing::{info, warn};
use uuid::Uuid;

/// How often the processes of the storages are checked besides the events that can change who may
/// run them (issue 254).
const PROCESSES_CHECKED_EVERY: Duration = Duration::from_secs(60);

/// The scope of the shell a workspace has in channel `id`: a process is its channel's (issues 251,
/// 296).
pub(crate) fn scope_of(id: ChannelId) -> String {
    id.to_string()
}

/// The channel scope `scope` is; `None` for one that is no channel's.
fn channel_of(scope: &str) -> Option<ChannelId> {
    scope.parse::<Uuid>().ok().map(ChannelId::from)
}

pub(crate) struct ProcessReaper {
    sessions: Arc<dyn EntityStore<Session>>,
    channels: Arc<dyn EntityStore<Channel>>,
    /// The workspaces asked whether a participant may use them.
    workspaces: Arc<WorkspaceManager>,
    /// The agents a channel's participants are, with their personalities.
    agents: Arc<AgentManager>,
    /// The users a channel's participants are, with their roles as they are now.
    users: Arc<UserManager>,
    /// The storages, by name, whose processes it ends.
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    /// The task that ends the processes nobody may run any longer; ends with the reaper.
    checker: OnceLock<AbortOnDropHandle<()>>,
}

impl fmt::Debug for ProcessReaper {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessReaper").field("storages", &self.storages).finish_non_exhaustive()
    }
}

impl ProcessReaper {
    /// The reaper of the processes of `storages`, asking what `sessions` and `channels` hold and
    /// `workspaces`, `agents` and `users` give.
    ///
    /// Where one of the storages has a shell, it starts the task that ends the processes nobody may
    /// run any longer, woken by `events`.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` for a storage with a shell outside a
    /// Tokio runtime.
    pub fn new(
        sessions: Arc<dyn EntityStore<Session>>,
        channels: Arc<dyn EntityStore<Channel>>,
        events: &EventBus,
        workspaces: Arc<WorkspaceManager>,
        agents: Arc<AgentManager>,
        users: Arc<UserManager>,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    ) -> ComponentResult<Arc<Self>> {
        let with_shell = storages.iter().any(|(_, storage)| storage.has_shell());
        let reaper = Arc::new(Self {
            sessions,
            channels,
            workspaces,
            agents,
            users,
            storages,
            checker: OnceLock::new(),
        });
        if with_shell {
            let runtime = Handle::try_current().map_err(|_| {
                ComponentError::InvalidConfig(
                    "a storage of workspaces with a shell needs a running runtime".to_string(),
                )
            })?;
            let subscription = events.subscribe_all().into_receiver();
            let _ = reaper.checker.set(AbortOnDropHandle::new(
                runtime.spawn(check_processes(Arc::downgrade(&reaper), subscription)),
            ));
        }
        Ok(reaper)
    }

    /// Ends every process started in one of `channels`, with what it started, without asking
    /// anything: what stops a session ends what runs in its channels (issue 254).
    pub async fn end_processes_in(&self, channels: &[ChannelId]) {
        let scopes: Vec<String> = channels.iter().copied().map(scope_of).collect();
        for (_, storage) in self.storages.iter() {
            let ending = storage
                .processes()
                .into_iter()
                .filter(|(_, scope, _)| scopes.contains(scope))
                .collect();
            end_processes(storage.as_ref(), ending, "its session stopped").await;
        }
    }

    /// Ends, as Caelumora ends, what the storages ran that does not outlive it (issue 297): each
    /// storage decides what that is (`WorkspaceStorage::shutdown`).
    pub async fn shutdown(&self) {
        join_all(self.storages.iter().map(|(_, storage)| storage.shutdown())).await;
    }

    /// Ends every process of the storages that nobody may run any longer where it was started
    /// (issue 254). One whose question cannot be answered now runs on until it can.
    async fn end_unusable_processes(&self) {
        for (_, storage) in self.storages.iter() {
            let mut ending = Vec::new();
            for key in storage.processes() {
                match self.may_run(&key).await {
                    Ok(true) => {}
                    Ok(false) => ending.push(key),
                    Err(e) => {
                        warn!(
                            workspace = %key.0,
                            process = %key.2,
                            "Whether a process may still run could not be asked: {e}"
                        )
                    }
                }
            }
            end_processes(
                storage.as_ref(),
                ending,
                "nobody may run it any longer where it was started",
            )
            .await;
        }
    }

    /// Whether some current participant of the channel process `key` was started in - its scope -
    /// could start it there, as `shell_in` asks: a process is its channel's, not its starter's
    /// (issue 254). The session and the channel are read as they are stored now, in the kernel's
    /// name; asked in each participant's name, with the kernel as initiator: it asks on its own.
    ///
    /// # Errors
    /// What the store reports.
    async fn may_run(&self, (workspace, scope, _): &ProcessKey) -> WorkspaceResult<bool> {
        let system = SecurityContext::system();
        let Some(channel_id) = channel_of(scope) else { return Ok(false) };
        let Some(channel) = self.channels.get(&system, channel_id).await.optional()? else {
            return Ok(false);
        };
        let Some(session) = self.sessions.get(&system, channel.session_id).await.optional()? else {
            return Ok(false);
        };
        let Some(workspace) = self.workspaces.controller(&system, *workspace).await.optional()?
        else {
            return Ok(false);
        };
        for participant in &channel.participants {
            let as_participant = match participant {
                // One whose record is gone asks with no roles, as before.
                Participant::User(user) => {
                    match self.users.controller(&system, *user).await.optional()? {
                        Some(controller) => controller.security_context(),
                        None => SecurityContext::new(ActorId::User(*user)),
                    }
                }
                Participant::Agent(agent) => {
                    match self.agents.controller(&system, *agent).await.optional()? {
                        Some(agent) => {
                            let personality = self
                                .agents
                                .live_personality(agent.personality_id())
                                .await
                                .optional()?;
                            let personality = personality.as_ref().map(|p| p.load());
                            agent.security_context(
                                personality.as_ref().and_then(|p| p.limiting_roles()),
                            )
                        }
                        None => continue,
                    }
                }
            };
            let ctx = SecurityContext { initiator_id: ActorId::System, ..as_participant };
            match workspace.usable_in_channel(&ctx, &session, &channel, Grant::Write).await {
                Ok(_) => return Ok(true),
                Err(WorkspaceError::NotUsableInChannel | WorkspaceError::ReadOnly { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(false)
    }
}

/// Ends the processes `keys` of `storage`, for the reason `why`; one that cannot be ended runs on,
/// logged.
async fn end_processes(storage: &dyn WorkspaceStorage, keys: Vec<ProcessKey>, why: &str) {
    for key in keys {
        info!(workspace = %key.0, process = %key.2, "Ending a process: {why}");
        if let Err(e) = storage.end_process(&key).await {
            warn!(workspace = %key.0, process = %key.2, "A process to end could not be ended: {e}");
        }
    }
}

/// Ends, at every event that can change who may use a workspace in a channel and besides every
/// `PROCESSES_CHECKED_EVERY`, the processes nobody may run any longer (issue 254), until `reaper`
/// or the bus is gone. Events it fell behind on are a reason to check, as any is.
async fn check_processes(
    reaper: Weak<ProcessReaper>,
    mut events: broadcast::Receiver<Arc<GlobalEvent>>,
) {
    let mut every = time::interval(PROCESSES_CHECKED_EVERY);
    loop {
        tokio::select! {
            received = events.recv() => match received {
                Ok(event) if !changes_who_may_run(&event) => continue,
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            },
            _ = every.tick() => {}
        }
        let Some(reaper) = reaper.upgrade() else { return };
        reaper.end_unusable_processes().await;
    }
}

/// Whether `event` can change who may run a process in a channel: the session, the channel, its
/// participants, the workspace or who someone is.
fn changes_who_may_run(event: &GlobalEvent) -> bool {
    match event.change {
        _ if event.change.changes_attributes() || event.change == EntityChange::Deleted => {
            [Session::KIND, Channel::KIND, Agent::KIND, User::KIND, Workspace::KIND]
                .contains(&event.kind)
        }
        EntityChange::Custom { name: channel::LEFT, .. } => event.kind == Channel::KIND,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::testing::{session_with_workspace, shell_in, WithWorkspace};
    use caelumora_api::workspace::shell::Shell;
    use caelumora_domain::channel::ChannelUpdateEvent;
    use caelumora_domain::event::EventPublisher;
    use caelumora_domain::workspace::{ProcessStatus, WorkspaceId};

    /// A process started by the agent in the session's channel, still running, with its shell.
    async fn running(w: &WithWorkspace) -> (Arc<dyn Shell>, String) {
        let main = w.session.channels()[0].id();
        let (_, shell) = shell_in(&w.session, main, &w.context).await.unwrap();
        let shell = shell.expect("its storage gives a shell");
        let id = shell.start("sleep 30").await.unwrap();
        (shell, id)
    }

    /// Whether the channel uses the workspace.
    async fn use_workspace(w: &WithWorkspace, uses: bool) -> Channel {
        let mut channel = w
            .kernel
            .entity_stores()
            .channels
            .get(&SecurityContext::system(), w.session.channels()[0].id())
            .await
            .unwrap();
        channel.uses_workspace = uses;
        w.kernel
            .entity_stores()
            .channels
            .update(&SecurityContext::system(), &mut channel)
            .await
            .unwrap();
        channel
    }

    #[tokio::test]
    async fn a_process_runs_on_while_its_channel_may_use_the_workspace_and_ends_once_it_may_not() {
        let w = session_with_workspace().await;
        let reaper = w.kernel.process_reaper();
        let (shell, id) = running(&w).await;

        reaper.end_unusable_processes().await;
        assert_eq!(
            shell.output(&id, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Running,
            "the channel may still use it"
        );

        use_workspace(&w, false).await;
        reaper.end_unusable_processes().await;
        assert_eq!(
            shell.output(&id, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Killed,
            "the channel no longer uses the workspace"
        );
    }

    #[tokio::test]
    async fn a_process_runs_on_as_long_as_some_participant_could_start_it_there() {
        let w = session_with_workspace().await;
        let reaper = w.kernel.process_reaper();
        let (shell, id) = running(&w).await;
        let mut channel = w
            .kernel
            .entity_stores()
            .channels
            .get(&SecurityContext::system(), w.session.channels()[0].id())
            .await
            .unwrap();

        channel.participants.retain(|participant| !matches!(participant, Participant::Agent(_)));
        w.kernel
            .entity_stores()
            .channels
            .update(&SecurityContext::system(), &mut channel)
            .await
            .unwrap();
        reaper.end_unusable_processes().await;
        assert_eq!(
            shell.output(&id, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Running,
            "the agent that started it left, the owner may still start it there"
        );

        channel.participants.clear();
        w.kernel
            .entity_stores()
            .channels
            .update(&SecurityContext::system(), &mut channel)
            .await
            .unwrap();
        reaper.end_unusable_processes().await;
        assert_eq!(
            shell.output(&id, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Killed,
            "nobody left who could"
        );
    }

    #[tokio::test]
    async fn a_shutdown_ends_the_processes_that_would_outlive_caelumora() {
        let w = session_with_workspace().await;
        let (shell, id) = running(&w).await;
        w.kernel.process_reaper().shutdown().await;
        assert_eq!(
            shell.output(&id, 0, Duration::ZERO).await.unwrap().status,
            ProcessStatus::Killed,
            "a `local` shell's, which nothing would know of after a restart (issue 297)"
        );
    }

    /// Issue 638: a changed access list of a workspace can change who may run a process in it, as
    /// its kind's update can.
    #[test]
    fn a_changed_access_list_can_change_who_may_run() {
        let changed = GlobalEvent::access_changed::<Workspace>(&WorkspaceId::new());
        assert!(changes_who_may_run(&changed));
    }

    #[tokio::test]
    async fn a_change_announced_ends_a_process_at_once() {
        let w = session_with_workspace().await;
        let (shell, id) = running(&w).await;
        let channel = use_workspace(&w, false).await;
        w.kernel.event_bus().publish(
            GlobalEvent::updated::<Channel>(
                &(channel.session_id, channel.id),
                &ChannelUpdateEvent::UsesWorkspaceChanged(false),
            ),
            channel.security_attributes.clone(),
        );
        let ended = shell.output(&id, 0, Duration::from_secs(10)).await.unwrap();
        assert_eq!(ended.status, ProcessStatus::Killed, "not only at the next round");
    }
}
