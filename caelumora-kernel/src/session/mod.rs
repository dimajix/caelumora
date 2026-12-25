//! Sessions, with all that lies in them: their channels and the actors in these, the moderators and
//! commands of a channel, the attachments of its messages, and the views of it all.
//!
//! The running session is the `SessionLoop`. The `SessionRegister` knows those that run here, each
//! leased against the other processes (`SessionLeases`). The `SessionManager` keeps the lifecycles
//! of sessions and their channels, and the one controller of each, which writes its document. The
//! procedures of a session and of what lies in it are in `procedure`, those across it and other
//! services in `caelumora_procedures`.

pub mod actor;
pub mod attachment;
pub mod channel;
mod channels;
pub mod command;
mod controller;
mod manager;
pub mod moderator;
pub mod procedure;
mod register;
mod spec;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod transport;
pub mod view;

pub(crate) use channels::{reaches, unavailable};
pub use controller::SessionController;
pub(crate) use manager::SessionManager;
pub(crate) use register::{Found, SessionRegister};
pub use spec::{ChannelSpec, SessionSpec};

use crate::component::ComponentRegistry;
use crate::kernel::{ChannelRuntime, Kernel};
use crate::lock::KernelExecutor;
use crate::session::channel::ChannelLoop;
use crate::session::command::CommandExecutor;
use crate::session::view::{Viewer, Views};
use anyhow::{anyhow, Result};
use arc_swap::ArcSwapOption;
use caelumora_api::component::ComponentError;
use caelumora_api::error::{component_message, RegisteredTwice};
use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::{Channel, ChannelId, Participant, STARTED, STOPPED};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{Announcing, EntityChange, GlobalEvent};
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::project::ProjectId;
use caelumora_domain::scope::ScopeNotEmpty;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::template::SessionTemplateId;
use caelumora_domain::user::User;
use caelumora_domain::value::name::Name;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_events::bus::{EventBus, EventSubscription, Following, SubscriptionTopic};
use caelumora_locks::{ProcedureError, Uncovered};
use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityQuestions};
use caelumora_security::{Policies, SecurityContext};
use caelumora_workspaces::{WorkspaceController, WorkspaceManager};
use dashmap::DashMap;
use std::convert::Infallible;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::task::{AbortHandle, JoinSet};

/// A request for a channel that cannot be met as asked (issue 09). The
/// messages are meant for users (see `crate::error::user_message`).
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// The channel's components cannot be built (issue 174): a kind that
    /// does not exist, two moderators, two policies, a component nobody asks
    /// for (issue 337), component bundles whoever creates the channel may
    /// not read (issue 321) - found before it is created; or whatever
    /// fails as they are built, after which a channel created so is taken
    /// back out.
    #[error("The channel's components cannot be built: {0}")]
    InvalidComponents(#[source] ComponentError),
    #[error("{participant} is not a participant of session {session}")]
    NotAParticipant { session: SessionId, participant: ActorId },
    /// Taken in already, and no channel named to take them into (issue 221); or an agent a thread
    /// is to own that takes part already (issue 598).
    #[error("{participant} is a participant of session {session} already")]
    AlreadyParticipant { session: SessionId, participant: ActorId },
    /// Only a user or an agent is taken into a session after it was built
    /// (issue 221); an approver is made with it.
    #[error("{0} cannot be taken into a session: only a user or an agent can")]
    CannotTakeIn(ActorId),
    /// There is no such session, or none the caller may see (issue 323).
    #[error("There is no session {0}")]
    NotFound(SessionId),
    /// There is no such session template, or none the caller may see.
    #[error("There is no session template {0}")]
    TemplateNotFound(SessionTemplateId),
    #[error("Session {session} has no channel {channel}")]
    ChannelNotFound { session: SessionId, channel: ChannelId },
    /// The session lists the channel, but it does not run (issues 463, 659): what of it cannot be
    /// read (`Unavailable`).
    #[error("Channel {channel} of session {session} does not run: {cause}")]
    ChannelUnavailable {
        session: SessionId,
        channel: ChannelId,
        #[source]
        cause: Arc<Unavailable>,
    },
    /// No classification that can be given (`require_classifiable`, issue
    /// 304): it names a compartment that is not configured.
    #[error(
        "A channel cannot be classified {0}: a compartment is not configured or may not be given"
    )]
    ClassificationRefused(Classification),
    /// The workspace lies in another session's scope, and is used within
    /// that session alone (issue 251, `Scope::admits`).
    #[error("The workspace {0} lies in another session's scope")]
    WorkspaceOutOfScope(WorkspaceId),
    /// The project is another session's own, which takes no other session in (issue 467).
    #[error("The project {0} is another session's own")]
    ProjectOutOfScope(ProjectId),
    /// The shared project a deleted session lies in is deleted too: the session comes back with
    /// it, not alone (issue 467).
    #[error(
        "The session lies in the project {0}, which is deleted: it comes back with the project"
    )]
    ProjectDeleted(ProjectId),
    /// What lies in the scope of a session or channel being deleted is not
    /// all the caller's to delete (issue 320): what was is deleted, the
    /// session or channel is kept.
    #[error(transparent)]
    ScopeNotEmpty(#[from] ScopeNotEmpty),
    /// A session it would change runs in another process that shares the stores, or is leased
    /// there: nothing of it is changed here meanwhile.
    #[error("The session {0} runs in another process")]
    RunsElsewhere(SessionId),
    /// Caelumora is ending: its sessions are shut down, and nothing is started or changed any more.
    #[error("Caelumora is shutting down: nothing is started or changed any more")]
    ShuttingDown,
    /// What a store reported.
    #[error(transparent)]
    Store(StoreError),
    /// What anything else a procedure of a session asked failed with (a template, a workspace, a
    /// channel), and the faults of the procedure itself: the executor's, and a step's proof that
    /// does not cover what it changes (`Uncovered`). Judged further along its chain.
    #[error("{0}")]
    Failed(#[source] anyhow::Error),
}

/// What the store reports, as the session's error: that it is not there - or not the caller's to
/// see - is its `NotFound`, what was asked for and not found (issue 323); any other error stays
/// the store's.
impl From<StoreError> for SessionError {
    fn from(error: StoreError) -> Self {
        match error.not_found::<Session>() {
            Some(id) => Self::NotFound(id),
            None => Self::Store(error),
        }
    }
}

impl SessionError {
    /// The error as the building block a procedure carried out failed, for whoever looks into it
    /// as it did before the procedure answered it (issue 593): what a store reported and what
    /// anything else failed with as they are - a `ChannelError` among them -, the session's own as
    /// it is.
    pub fn untyped(self) -> anyhow::Error {
        match self {
            SessionError::Store(error) => error.into(),
            SessionError::Failed(error) => error,
            error => error.into(),
        }
    }
}

/// A step's proof that does not cover what it changes: a fault of the procedure that handed it.
impl From<Uncovered> for SessionError {
    fn from(error: Uncovered) -> Self {
        Self::Failed(error.into())
    }
}

/// What the executor of procedures answered instead of carrying one out, in the session's terms:
/// a session another process runs, and that Caelumora is ending. Anything else is a fault of the
/// procedure or of the leases, a failure judged along its chain as any other (`Failed`).
impl From<ProcedureError> for SessionError {
    fn from(error: ProcedureError) -> Self {
        match error {
            ProcedureError::RunsElsewhere(id) => Self::RunsElsewhere(id),
            ProcedureError::ShuttingDown | ProcedureError::Gone => Self::ShuttingDown,
            fault @ (ProcedureError::Nested
            | ProcedureError::Ended
            | ProcedureError::Unleased(..)) => Self::Failed(fault.into()),
        }
    }
}

/// What a building block of a session, which answers `anyhow`, failed with, as a procedure of the
/// session answers it: the session's own error as it is, the executor's and the store's as the
/// session's error makes them (`From<ProcedureError>`, `From<StoreError>`), anything else as
/// `Failed`.
impl From<anyhow::Error> for SessionError {
    fn from(error: anyhow::Error) -> Self {
        let error = match error.downcast::<SessionError>() {
            Ok(own) => return own,
            Err(error) => error,
        };
        let error = match error.downcast::<ProcedureError>() {
            Ok(executor) => return executor.into(),
            Err(error) => error,
        };
        match error.downcast::<StoreError>() {
            Ok(store) => store.into(),
            Err(error) => SessionError::Failed(error),
        }
    }
}

/// Registers the component kinds of the sessions with `registry`: the user commands (`command`)
/// and a channel's moderation (`moderator`).
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register_all(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    command::register_all(registry)?;
    moderator::register_all(registry)
}

/// Nothing if a channel may be given `classification` at all - it names only configured
/// compartments (issues 133, 304) - checked before anything is stored: as a channel is created,
/// in a session made or later, and as it is reclassified
/// (`ChannelController::require_reclassifying`).
pub(crate) fn require_classification(
    policy: &dyn ConfidentialityPolicy,
    classification: &Classification,
) -> Result<()> {
    policy.require_classifiable(classification, || {
        SessionError::ClassificationRefused(classification.clone())
    })?;
    Ok(())
}

/// A channel the session lists, as the running session holds it.
#[derive(Debug)]
enum ChannelEntry {
    /// Built, and once `run` started it, with its task.
    Running { channel: Arc<ChannelLoop>, task: Option<ChannelTask> },
    /// Left out as the session opened (issues 463, 659), for why it cannot run. Held with its
    /// document as it was then; a channel that does not run is changed only as someone is let go
    /// from the session (issue 590), and its copy renewed with it
    /// (`session::procedure::participant::let_go_from_session`).
    Unavailable { channel: Arc<Channel>, cause: Arc<Unavailable> },
}

/// The task a running channel runs in, in the session's `run` (`SessionLoop::start_channel`):
/// how it is aborted, and how one waits until it has ended.
#[derive(Debug)]
struct ChannelTask {
    abort: AbortHandle,
    /// Closed as the task's future is dropped - as it ends, or is aborted.
    ended: oneshot::Receiver<()>,
}

impl ChannelTask {
    /// Aborts the task and waits until it has ended - the channel's `run` dropped, and with it the
    /// tasks of its actors aborted -, as `SessionRegister::stop_running` waits for the session's,
    /// so that nothing of it writes after its removal goes on (`SessionLoop::remove_channel`).
    async fn abort(self) {
        self.abort.abort();
        let _ = self.ended.await;
    }
}

/// Whether a channel the running session lists runs (issue 463).
#[derive(Debug, Clone)]
pub(crate) enum ChannelRun {
    /// It runs: its loop is where an operation goes.
    Running(Arc<ChannelLoop>),
    /// It was left out as the session opened, for why it cannot run.
    Unavailable(Arc<Unavailable>),
}

/// Why a channel the running session lists does not run (issues 463, 659): what of it cannot be
/// read - unlike a store that failed, which keeps the session from opening -, so that one channel
/// that cannot be read does not keep its session closed. It runs again once it can be read, as the
/// session is opened again (`session::procedure::channel::Start`).
#[derive(Debug, thiserror::Error)]
pub enum Unavailable {
    /// Its components cannot be read: a bundle it names is gone, or no longer its owner's to read.
    #[error(transparent)]
    Components(ComponentError),
    /// Its history cannot be read: what is kept of it is broken.
    #[error("its history cannot be read")]
    History(#[source] StoreError),
}

impl Unavailable {
    /// Why the channel does not run, as it may be shown: what its components say of themselves
    /// (`component_message`), or that its history cannot be read - never what the store reported.
    pub fn message(&self) -> Option<String> {
        match self {
            Self::Components(cause) => component_message(cause),
            Self::History(_) => Some(self.to_string()),
        }
    }
}

/// A channel the running session lists: its document, and whether it runs.
pub(crate) type Listed = (Arc<Channel>, ChannelRun);

impl ChannelEntry {
    fn listed(&self) -> Listed {
        match self {
            Self::Running { channel, .. } => {
                (channel.channel(), ChannelRun::Running(Arc::clone(channel)))
            }
            Self::Unavailable { channel, cause } => {
                (Arc::clone(channel), ChannelRun::Unavailable(Arc::clone(cause)))
            }
        }
    }

    fn running(&self) -> Option<&Arc<ChannelLoop>> {
        match self {
            Self::Running { channel, .. } => Some(channel),
            Self::Unavailable { .. } => None,
        }
    }
}

#[derive(Debug)]
pub struct SessionLoop {
    id: SessionId,
    session_controller: Arc<SessionController>,
    /// The workspace attached to the session, held live while it runs
    /// (issue 344); none if none is, or it is gone.
    workspace: ArcSwapOption<WorkspaceController>,
    /// What builds its channels' runtimes and the views of it.
    kernel: Arc<Kernel>,
    /// The services it works with, taken from `kernel` once (issue
    /// 229).
    policies: Policies,
    sessions: Arc<SessionManager>,
    workspaces: Arc<WorkspaceManager>,
    events: Arc<EventBus>,
    /// The user commands of every channel of the session.
    commands: Arc<CommandExecutor>,
    /// The session's channels, and which of them run (issues 116, 463). A
    /// channel deleted while it waits to be started has no entry any more, so
    /// `run` never starts it.
    channels: DashMap<ChannelId, ChannelEntry>,
    /// Channels to start. `run` starts them, those of the session as well as
    /// those created later, so that all of them run in its `JoinSet` - and
    /// stop with it when the session is stopped.
    start_tx: mpsc::UnboundedSender<ChannelId>,
    /// Taken by `run`, which is how it knows it is not already running.
    start_rx: Mutex<mpsc::UnboundedReceiver<ChannelId>>,
    /// The events about its participants' names, subscribed to as the session is made, so that
    /// nothing of whom it takes in before it runs is missed; taken by `run`, which follows them.
    /// Whether its agents exist the session follower follows (`session::procedure::follower`).
    /// Taking them into their controllers is the `UserManager`'s and the `AgentManager`'s.
    subscription: Mutex<EventSubscription>,
    /// What the participants it takes in are followed by on `subscription` (issue 590), from
    /// wherever it takes them in.
    following: Following,
}

/// The controller of the workspace `id` attached to session `session_id`,
/// to hold while it runs (issue 344); none if none is attached, or it is
/// gone - the session reads it as absent.
///
/// # Errors
/// Whatever else the store reports.
async fn held_workspace(
    workspaces: &WorkspaceManager,
    session_id: SessionId,
    id: Option<WorkspaceId>,
) -> StoreResult<Option<Arc<WorkspaceController>>> {
    let Some(id) = id else { return Ok(None) };
    let held = workspaces.controller(&SecurityContext::system(), id).await.optional()?;
    if held.is_none() {
        tracing::warn!(
            session = %session_id,
            workspace = %id,
            "The workspace attached to a session is gone"
        );
    }
    Ok(held)
}

impl SessionLoop {
    /// The commands of every channel of the session (issue 645): what an agent's work invokes
    /// them by, as a person's actor reaches them through its channel.
    pub(crate) fn command_executor(&self) -> &Arc<CommandExecutor> {
        &self.commands
    }

    /// What `channel` runs with: the one place a `ChannelRuntime` is made, so that a channel is
    /// given everything of its session, and its own controller, as it is built (issues 361, 374).
    async fn channel_runtime(self: &Arc<Self>, channel: Channel) -> ChannelRuntime {
        let channel = self.sessions.channel_controller(channel).await;
        ChannelRuntime::new(
            Arc::clone(&self.kernel),
            Arc::clone(&self.commands),
            Arc::clone(&self.session_controller),
            channel,
            Arc::downgrade(self),
        )
    }

    /// The loop of `session`, with its `channels` - documents of their own
    /// (issue 70), in the order the session lists them - each built when
    /// the session exists and given it, so that a channel reaches the
    /// others of its session (issues 17, 123, 361). A channel whose
    /// components cannot be read is left out (`add_listed_channel`, issue
    /// 463).
    ///
    /// # Errors
    /// Whatever building a channel reports otherwise - a store that failed
    /// among it -, and whatever making the session's commands or reading its
    /// workspace reports.
    pub(crate) async fn new(
        session: Session,
        channels: Vec<Channel>,
        kernel: Arc<Kernel>,
    ) -> Result<Arc<Self>> {
        let id = session.id;
        let commands = Arc::new(kernel.new_command_executor(&session).await?);
        let workspace = held_workspace(kernel.workspace_manager(), id, session.workspace).await?;
        let topics = session.participants.iter().map(SubscriptionTopic::of_participant).collect();
        let subscription = kernel.event_bus().subscribe(SecurityContext::system(), topics);
        let following = subscription.following();
        let session_controller = kernel.session_manager().session_controller(session).await;
        let (start_tx, start_rx) = mpsc::unbounded_channel();

        let session_loop = Arc::new(Self {
            id,
            session_controller,
            workspace: ArcSwapOption::new(workspace),
            policies: kernel.policies().clone(),
            sessions: Arc::clone(kernel.session_manager()),
            workspaces: Arc::clone(kernel.workspace_manager()),
            events: Arc::clone(kernel.event_bus()),
            kernel,
            commands,
            channels: DashMap::new(),
            start_tx,
            start_rx: Mutex::new(start_rx),
            subscription: Mutex::new(subscription),
            following,
        });
        for channel in channels {
            session_loop.add_listed_channel(channel).await?;
        }
        Ok(session_loop)
    }

    /// The views of this session alone, as `viewer`, reached through its loop: an agent's in it
    /// (issue 163), or those of whoever issued a command in one of its channels (issue 555).
    pub(crate) fn views(self: &Arc<Self>, viewer: Viewer) -> Views {
        Views::of_own_session(&self.kernel, Arc::clone(self), viewer)
    }

    pub fn id(&self) -> SessionId {
        self.session_controller.id()
    }

    /// The session's controller: its document live, through which it is changed and stored, each
    /// change asked by the store as it is stored - its name, language, time zone, privacy, rules of
    /// approval and description; what changes its channels, its participants, its project or its
    /// workspace is the crate's, written by the procedures - and its channels by the session as it
    /// opens.
    pub fn controller(&self) -> &Arc<SessionController> {
        &self.session_controller
    }

    /// The session as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn session(&self) -> Arc<Session> {
        self.session_controller.load()
    }

    /// The session as privacy sees it now (issue 134).
    pub fn privacy(&self) -> SessionPrivacy {
        SessionPrivacy::of(&self.session())
    }

    /// The executor of the kernel, for an entry point that reaches the session from within it - a
    /// command run in one of its channels, a plugin's writer bound to it - to carry out the
    /// procedures of its participants; never for a building block of one.
    pub fn procedures(&self) -> &Arc<KernelExecutor> {
        self.kernel.procedures()
    }

    pub fn name(&self) -> Name {
        self.session_controller.name()
    }

    /// The workspace attached to the session, as it holds it live (issue 344).
    ///
    /// # Errors
    /// `NotUsableInChannel` if none is, or it is gone: nothing of a workspace is usable in the
    /// session's channels then.
    pub fn workspace(&self) -> WorkspaceResult<Arc<WorkspaceController>> {
        self.workspace.load_full().ok_or(WorkspaceError::NotUsableInChannel)
    }

    /// Follows `participant` from now on, on the session's subscription (issue 590) - its names,
    /// and its deletion, which its actor follows once it is taken in (`participant::Follow`) -, so
    /// that nothing of it is missed until it is listed: for a procedure that takes them in, as it
    /// reads them (`session::procedure::participant::take_into_session`). A topic followed already
    /// is not followed twice.
    pub(crate) fn follow(&self, participant: &Participant) {
        self.events.follow(&self.following, SubscriptionTopic::of_participant(participant));
    }

    /// Runs the session's channels, those it has and those created while it runs, until the session
    /// is stopped - which aborts this, and with it every channel (issue 593).
    ///
    /// Its channels follow the names of its participants: told of a participant renamed, and after
    /// it lost events (issue 585). Whether its agents exist they follow by the session follower
    /// (`session::procedure::follower::SessionFollower`), which changes no lifecycle of theirs
    /// from here.
    ///
    /// # Errors
    /// If it runs already, or a channel panicked, which ends it with every channel - logged by
    /// whoever spawned it. Nothing else follows: the session stays registered as running, its
    /// channels listed, none of them running, until it is stopped, which announces them stopped
    /// only then.
    pub async fn run(&self) -> Result<Infallible> {
        let mut start_rx = self.start_rx.try_lock().map_err(|_| anyhow!("Already running"))?;
        let mut subscription =
            self.subscription.try_lock().map_err(|_| anyhow!("Already running"))?;

        let mut join_set = JoinSet::new();
        let mut following = true;

        loop {
            tokio::select! {
                Some(channel_id) = start_rx.recv() => {
                    self.start_channel(channel_id, &mut join_set);
                }
                // A channel's task ends as it is aborted - deleted, or abandoned as its founders
                // could not join -, which is let be; a `run` that failed was logged by
                // `start_channel` and ends its task without an error; a channel that panicked
                // ends the session, and with it every channel.
                Some(Err(e)) = join_set.join_next(), if !join_set.is_empty() => {
                    if !e.is_cancelled() {
                        return Err(e.into());
                    }
                }
                received = subscription.receiver().recv(), if following => {
                    match received {
                        Ok(global_event) => self.handle_global_event(&global_event),
                        Err(RecvError::Lagged(lost)) => {
                            tracing::warn!("Session {} lost {} events and looks at its participants' names again", self.id, lost);
                            // One renamed meanwhile is mentioned by its name (issue 585). Whom it
                            // takes in it follows as it takes them in, which loses nothing.
                            self.rebuild_mentions();
                        }
                        // Not while the session holds the bus.
                        Err(RecvError::Closed) => following = false,
                    }
                }
            }
        }
    }

    fn handle_global_event(&self, global_event: &GlobalEvent) {
        if let Some((participant, name)) = renamed(global_event) {
            self.participant_renamed(participant, &name);
        }
    }

    /// Starts the channel `id` in `join_set` - unless it was deleted while
    /// it waited to be started. The entry stays locked while its task is
    /// set, so that `remove_channel` either finds the task or no channel.
    fn start_channel(&self, id: ChannelId, join_set: &mut JoinSet<()>) {
        let Some(mut entry) = self.channels.get_mut(&id) else { return };
        let ChannelEntry::Running { channel, task } = &mut *entry else { return };
        let channel = Arc::clone(channel);
        self.events.announce(
            GlobalEvent::custom::<Channel>(&(self.id, id), STARTED, &()),
            &*channel.channel(),
        );
        let session = self.id;
        let (ending, ended) = oneshot::channel::<()>();
        let abort = join_set.spawn(async move {
            // Dropped with the future, however it ends: what `ChannelTask::abort` waits for.
            let _ending = ending;
            let Err(error) = channel.run().await;
            tracing::warn!("Channel {id} of session {session} could not run: {error:#}");
        });
        *task = Some(ChannelTask { abort, ended });
    }

    /// Announces every channel it started stopped (`STOPPED`), as `STARTED`
    /// announced it, for a session whose task has ended - and with it every channel's aborted -,
    /// and takes their tasks: a channel deleted meanwhile is not announced stopped again.
    fn announce_channels_stopped(&self) {
        for mut entry in self.channels.iter_mut() {
            let id = *entry.key();
            if let ChannelEntry::Running { channel, task } = entry.value_mut() {
                if task.take().is_some() {
                    self.events.announce(
                        GlobalEvent::custom::<Channel>(&(self.id, id), STOPPED, &()),
                        &*channel.channel(),
                    );
                }
            }
        }
    }

    /// Holds the workspace its document names now, live (issue 344): how the running session
    /// follows the workspace attached to it or taken away (`SessionAt::set_workspace`).
    ///
    /// # Errors
    /// Whatever reading the workspace reports but that it is gone; the session holds what it held.
    async fn follow_workspace(&self) -> StoreResult<()> {
        let named = self.session().workspace;
        let held = held_workspace(&self.workspaces, self.id, named).await?;
        self.workspace.store(held);
        Ok(())
    }
}

/// The participant `global_event` announces renamed, with its new name (issue 585); `None` if it
/// announces no rename, or one to a name that is none.
fn renamed(global_event: &GlobalEvent) -> Option<(ActorId, Name)> {
    let (participant, change) = match global_event.about::<Agent>() {
        Some((id, change)) => (ActorId::Agent(id), change),
        None => global_event.about::<User>().map(|(id, change)| (ActorId::User(id), change))?,
    };
    let EntityChange::Renamed(name) = change else { return None };
    Some((participant, Name::new(name).ok()?))
}

#[cfg(test)]
mod tests {
    use super::SessionError;
    use crate::kernel::Kernel;
    use crate::session::testing::*;
    use crate::session::view::Viewer;
    use caelumora_api::actor::Actor;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::Agent;
    use caelumora_domain::channel::HistoryAccess;
    use caelumora_domain::event::{EventPublisher, GlobalEvent};
    use caelumora_domain::lock::Key;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::security::{Grant, Subject};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::User;
    use caelumora_domain::value::name::Name;
    use caelumora_locks::{ProcedureError, Uncovered};
    use caelumora_security::SecurityContext;
    use caelumora_store::testing::record_users;
    use caelumora_store::testing::stored_agent;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    /// `actor` renamed to `name` as whoever changes users and agents does: stored in the system's
    /// name, and the announcement of it, which `done_once_renamed` publishes.
    async fn renamed(kernel: &Kernel, actor: ActorId, name: &str) -> GlobalEvent {
        let stores = kernel.entity_stores();
        let system = SecurityContext::system();
        match actor {
            ActorId::User(id) => {
                let mut user = stores.users.get(&system, id).await.unwrap();
                user.username = Name::new(name).unwrap();
                stores.users.update(&system, &mut user).await.unwrap();
                GlobalEvent::renamed::<User>(&id, &user.username)
            }
            ActorId::Agent(id) => {
                let mut agent = stores.agents.get(&system, id).await.unwrap();
                agent.name.name = Name::new(name).unwrap();
                stores.agents.update(&system, &mut agent).await.unwrap();
                GlobalEvent::renamed::<Agent>(&id, &agent.name.name)
            }
            other => panic!("{other} has no name of its own"),
        }
    }

    /// Announces `event` in `kernel`, as whoever renames a participant does, until `done`, within
    /// two seconds.
    ///
    /// # Panics
    /// If it is not done in time, saying `what` was waited for.
    async fn done_once_renamed(
        kernel: &Kernel,
        event: GlobalEvent,
        what: &str,
        done: impl Fn() -> bool,
    ) {
        let renamed = async || {
            kernel.event_bus().publish(event.clone(), SecurityAttributes::systems());
            done().then_some(())
        };
        eventually(Duration::from_secs(2), what, renamed).await;
    }

    #[tokio::test]
    async fn a_renamed_user_is_renamed_in_every_channel_of_the_session() {
        let kernel = test_kernel();
        let (session, ctx, other) = running_session_of_a_user(&kernel).await;
        let ActorId::User(owner) = ctx.initiator_id else { unreachable!() };
        let first = session.create_channel(&ctx, spec("first", vec![other])).await.unwrap();
        let second = session.create_channel(&ctx, spec("second", vec![other])).await.unwrap();

        // Stored and announced, as whoever changes users will: the `UserManager` has the one
        // controller both actors share read it anew.
        let event = renamed(&kernel, ActorId::User(owner), "renamed").await;
        let renamed = || {
            [&first, &second]
                .iter()
                .all(|c| c.user_actor(owner).expect("takes part").name() == "renamed")
        };
        done_once_renamed(&kernel, event, "both channels show the new name", renamed).await;
        assert_eq!(
            first.user_actor(other.as_user_id().unwrap()).unwrap().name(),
            "other",
            "nobody else is renamed"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// Issue 585: a participant renamed while it takes part is mentioned by the handle of its new
    /// name, and no longer by its old one, in every channel of the session it takes part in - an
    /// agent and a user alike, without anyone joining or leaving.
    #[tokio::test]
    async fn a_renamed_participant_is_mentioned_by_its_new_name_in_every_channel() {
        let kernel = test_kernel();
        let (session, ctx, other) = running_session_of_a_user(&kernel).await;
        let stores = kernel.entity_stores();
        let helper = stored_agent(stores, "helper", make_personality("plain"), ctx.caller_id).await;
        let agent = ActorId::Agent(helper.id);
        let main = Arc::clone(&session.channels()[0]);
        let into = Some((main.id(), HistoryAccess::All));
        session.add_participant(&ctx, agent, into).await.expect("taken in");
        let side = session.create_channel(&ctx, spec("side", vec![other, agent])).await.unwrap();
        let channels = [&*main, &*side];
        assert!(
            channels.iter().all(|c| c.mentions().resolve("@helper", &[]).0 == [agent]),
            "as named"
        );

        let mentioned = |handle: &str, actor| {
            channels.iter().all(|c| c.mentions().resolve(handle, &[]).0 == [actor])
        };

        let event = renamed(&kernel, agent, "Assistant").await;
        let by_new_name = || mentioned("@assistant", agent);
        done_once_renamed(&kernel, event, "the agent by its new name", by_new_name).await;
        let event = renamed(&kernel, other, "Bea").await;
        let by_new_name = || mentioned("@bea", other);
        done_once_renamed(&kernel, event, "the user by their new name", by_new_name).await;
        for old in ["@helper", "@other"] {
            assert!(channels.iter().all(|c| c.mentions().resolve(old, &[]).0.is_empty()), "{old}");
        }
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// Issue 585: a participant renamed among more events than the session's subscription holds is
    /// mentioned by its new name all the same, its announcement lost.
    #[tokio::test]
    async fn a_participant_renamed_while_events_were_lost_is_mentioned_by_its_new_name() {
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let stores = kernel.entity_stores();
        let helper = stored_agent(stores, "helper", make_personality("plain"), ctx.caller_id).await;
        let agent = ActorId::Agent(helper.id);
        let main = Arc::clone(&session.channels()[0]);
        let into = Some((main.id(), HistoryAccess::All));
        session.add_participant(&ctx, agent, into).await.expect("taken in");
        time::sleep(Duration::from_millis(50)).await;

        let controller =
            kernel.agent_manager().controller(&SecurityContext::system(), helper.id).await.unwrap();
        controller.set_name(&ctx, "Assistant").await.expect("renamed");
        // More than a subscription holds, on a topic the session follows and published before it
        // runs again: the announcement of the rename is lost.
        kernel.event_bus().publish_past_capacity(&GlobalEvent::created::<Agent>(&helper.id));
        let mentioned =
            async || (main.mentions().resolve("@assistant", &[]).0 == [agent]).then_some(());
        eventually(Duration::from_secs(2), "by its new name", mentioned).await;
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn only_the_owner_changes_a_sessions_privacy_and_everyone_in_it_sees_it() {
        use caelumora_domain::privacy::PrivacyConfig;
        use caelumora_domain::session::SessionUpdateEvent;
        use caelumora_domain::user::UserId;

        let kernel = owned_kernel(Default::default());

        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let as_user = |id: UserId| SecurityContext::new(ActorId::User(id));
        let mut session = make_session("hers", alice.id);
        session.security_attributes = session
            .security_attributes
            .clone()
            .granting(Subject::Actor(ActorId::User(bob.id)), Grant::Read);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        let session = create(&kernel, &as_user(alice.id), session).await.unwrap();
        let mut events = kernel.event_bus().subscribe_all();

        let refused = session
            .controller()
            .set_privacy(&as_user(bob.id), PrivacyConfig::SharedAudience)
            .await
            .expect_err("a participant may not");
        assert!(matches!(refused, StoreError::PermissionDenied(_)), "{refused}");
        assert_eq!(session.privacy().policy, PrivacyConfig::Private, "unchanged");

        session
            .controller()
            .set_privacy(&as_user(alice.id), PrivacyConfig::SharedAudience)
            .await
            .expect("the owner may");
        assert_eq!(session.privacy().policy, PrivacyConfig::SharedAudience);
        let stored = kernel
            .entity_stores()
            .sessions
            .get(&SecurityContext::system(), session.id())
            .await
            .unwrap();
        assert_eq!(stored.privacy, PrivacyConfig::SharedAudience, "stored");
        let shared = |event: &GlobalEvent| {
            let about = event.about::<Session>().filter(|(id, _)| *id == session.id());
            let update = about.and_then(|(_, change)| change.update::<SessionUpdateEvent>());
            matches!(
                update,
                Some(SessionUpdateEvent::PrivacyChanged(PrivacyConfig::SharedAudience))
            )
        };
        assert!(events.drain().await.iter().any(shared), "announced");
        let for_bob =
            kernel.views(Viewer::new(as_user(bob.id))).session(session.id()).await.unwrap();
        assert_eq!(
            for_bob.privacy().policy,
            PrivacyConfig::SharedAudience,
            "shown to everyone who takes part"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// A store's error carried through `anyhow` is made the session's as a plain `?` makes it: a
    /// session's `NotFound` the session's own, another kind's the store's.
    #[test]
    fn a_store_error_carried_through_anyhow_is_made_the_sessions() {
        let id = SessionId::new();
        let gone = StoreError::NotFound { entity: Session::KIND.name(), id: id.to_string() };
        let made = SessionError::from(anyhow::Error::new(gone));
        assert!(matches!(made, SessionError::NotFound(found) if found == id), "{made:?}");
        let other = StoreError::NotFound { entity: "personality", id: "p1".to_string() };
        let made = SessionError::from(anyhow::Error::new(other));
        assert!(
            matches!(made, SessionError::Store(StoreError::NotFound { entity: "personality", .. })),
            "{made:?}"
        );
    }

    /// A building block's error that holds a step's refused proof, below a context too, is a
    /// failure of the session that keeps the proof's refusal as its cause, with the key it names.
    #[test]
    fn a_proof_refused_within_a_building_blocks_error_is_a_failure_with_its_cause() {
        let key = Key::Session(SessionId::new());
        let failed = anyhow::Error::new(Uncovered { key }).context("starting a member");

        let error = SessionError::from(failed);

        let SessionError::Failed(cause) = &error else { panic!("a failure, not {error:?}") };
        let refused = cause.downcast_ref::<Uncovered>().map(|uncovered| uncovered.key);
        assert_eq!(refused, Some(key), "the refusal kept as its cause: {error:?}");
    }

    /// A building block's error that holds the executor's answer, below a context too, is told in
    /// the session's terms as that answer is: a kernel gone as a session opens is Caelumora
    /// ending, not a failure.
    #[test]
    fn the_executors_answer_within_a_building_blocks_error_is_told_in_the_sessions_terms() {
        let gone = anyhow::Error::new(ProcedureError::Gone).context("starting a session");
        let error = SessionError::from(gone);
        assert!(matches!(error, SessionError::ShuttingDown), "Caelumora ending: {error:?}");
        let id = SessionId::new();
        let elsewhere = anyhow::Error::new(ProcedureError::RunsElsewhere(id));
        let error = SessionError::from(elsewhere);
        assert!(matches!(error, SessionError::RunsElsewhere(of) if of == id), "named: {error:?}");
    }

    /// What the executor answers instead of carrying a procedure out is the session's error in its
    /// own terms: a session held elsewhere named, Caelumora ending, and a fault of the procedure or
    /// of the leases as a failure whose cause is kept for the log.
    #[test]
    fn what_the_executor_answers_is_told_in_the_sessions_terms() {
        let id = SessionId::new();
        let elsewhere = SessionError::from(ProcedureError::RunsElsewhere(id));
        assert!(matches!(elsewhere, SessionError::RunsElsewhere(of) if of == id), "{elsewhere:?}");
        for ending in [ProcedureError::ShuttingDown, ProcedureError::Gone] {
            let error = SessionError::from(ending);
            assert!(matches!(error, SessionError::ShuttingDown), "{error:?}");
        }
        let unleased = ProcedureError::Unleased(id, StoreError::Backend("a lock".to_string()));
        for fault in [ProcedureError::Nested, ProcedureError::Ended, unleased] {
            let shown = fault.to_string();
            let error = SessionError::from(fault);
            let kept = match &error {
                SessionError::Failed(cause) => cause.downcast_ref::<ProcedureError>().is_some(),
                _ => false,
            };
            assert!(kept, "{shown}: a failure that keeps its cause, not {error:?}");
        }
    }
}
