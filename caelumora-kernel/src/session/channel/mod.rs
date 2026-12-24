//! The channels of a session: the one writer of each one's document and state, whether it runs or
//! not, and the `ChannelLoop` of one that runs.
//!
//! The document is the `ChannelController`'s. The state is kept by `ChannelStates`, a user's in a
//! channel by `UserChannelStates`, and the `ActorDirectory` resolves whom a channel names. Of a
//! running channel, a thread is `thread`'s, what is chosen of a new one `spec`'s, and opening and
//! closing one `threads`'.

mod actors;
mod control;
mod controller;
mod delegation;
mod directory;
mod door;
mod history;
mod inbox;
mod invocations;
mod live_state;
mod participants;
mod participation;
mod resolved;
mod run;
mod running;
mod spec;
mod state_controller;
mod states;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
#[cfg(test)]
mod tests;
mod thread;
mod threads;
mod user_states;

pub use controller::ChannelController;
pub(crate) use directory::ActorDirectory;
pub(crate) use door::Admitted;
pub(crate) use history::history_start;
pub(crate) use participation::Participation;
pub(crate) use resolved::{ResolvedKind, ResolvedParticipant};
pub use spec::ThreadSpec;
pub(crate) use state_controller::{Announcements, ChannelStateController};
pub(crate) use states::ChannelStates;
pub(crate) use threads::{require_closing, require_opening, require_origin};
pub use user_states::{UserChannelStateController, UserChannelStates};

use crate::component::BuildContext;
use crate::kernel::{owner_context, ChannelRuntime};
use crate::session::actor::approval::ApproverActor;
use crate::session::actor::user::UserActor;
use crate::session::actor::AgentBuilder;
use crate::session::attachment::AttachmentManager;
use crate::session::moderator::Moderator;
use crate::session::SessionError;
use crate::session::SessionLoop;
use actors::{ChannelActor, ChannelActors};
use anyhow::{Error, Result};
use arc_swap::ArcSwap;
use caelumora_agents::AgentManager;
use caelumora_api::actor::Actor;
use caelumora_api::component::{ComponentError, ComponentImpl};
use caelumora_api::error::component_unavailable;
use caelumora_domain::actor::ActorId;
#[cfg(any(test, feature = "test-support"))]
use caelumora_domain::actor::Envelope;
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{Channel, ChannelId, Delegation, Opening, Participant, ThreadId};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::inquiry::InquiryId;
use caelumora_domain::message::MessageId;
use caelumora_domain::question::QuestionError;
use caelumora_domain::security::{Refused, SecurityAttributes};
use caelumora_domain::session::SessionId;
use caelumora_domain::store::{StoreError, Stored};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::TurnId;
use caelumora_security::{ActionType, Enforcement, Policies, SecurityContext, Verb};
use caelumora_store::history::HistoryStore;
use invocations::AdmittedInvocations;
use std::any::Any;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync;
use std::sync::Arc;
use std::time::Duration;
use thread::Thread;
#[cfg(any(test, feature = "test-support"))]
use tokio::sync::broadcast;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

/// A participant of a channel, with the handle it is `@`-mentioned by.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelParticipant {
    pub id: ActorId,
    pub name: Name,
    /// The handle the participant is mentioned by (see `caelumora_domain::mention`),
    /// or `None` if it cannot be mentioned - approvers, and names that yield
    /// no handle.
    pub handle: Option<String>,
}

/// Something that may not be done in a channel. Raised by `ChannelLoop`;
/// the messages are meant for users (see `crate::error::user_message`).
#[derive(Debug, thiserror::Error)]
pub enum ChannelError {
    /// The `AccessPolicy` refused the action. Deliberately silent about
    /// which rule refused it and about what the caller would have to be
    /// instead - like a refused tool call (issue 15).
    #[error("{action} channel {channel} is not permitted")]
    Forbidden {
        action: &'static str,
        channel: ChannelId,
        #[source]
        refused: Refused,
    },
    /// Only participants of the session can be added to its channels
    /// (issue 46).
    #[error("{participant} is not a participant of the session of channel {channel}")]
    NotInSession { participant: ActorId, channel: ChannelId },
    /// An agent of another session's or channel's scope, which takes part
    /// only there (issue 178).
    #[error(
        "{participant} lies in the scope of another session or channel than channel {channel}"
    )]
    OutOfScope { participant: ActorId, channel: ChannelId },
    #[error("{participant} already takes part in channel {channel}")]
    AlreadyParticipant { participant: ActorId, channel: ChannelId },
    #[error("{participant} takes no part in channel {channel}")]
    NotAParticipant { participant: ActorId, channel: ChannelId },
    /// A user nudging themselves (issue 278): nobody would be asked.
    #[error("{participant} cannot nudge themselves in channel {channel}")]
    NudgesItself { participant: ActorId, channel: ChannelId },
    #[error("channel {channel} has no message {message}")]
    MessageNotFound { message: MessageId, channel: ChannelId },
    /// A tool call is interrupted on its own only while it runs or waits to run in the step of
    /// the turn under way (issue 276) - not behind a call waiting for a person.
    #[error("tool call {call} of turn {turn} does not run in channel {channel}")]
    ToolCallNotRunning { call: String, turn: TurnId, channel: ChannelId },
    /// A participant not cleared for the channel's classification - to
    /// join it, or for the classification it would be raised to (issue
    /// 133).
    #[error(
        "{participant} is not cleared for channel {channel} as it is, or would be, classified"
    )]
    NotCleared { participant: ActorId, channel: ChannelId },
    /// An agent whose personality is of a kind the program runs none of
    /// (`AgentKinds`, issue 370): its actor cannot be built.
    #[error("{participant} is of a kind of agent that cannot take part in channel {channel} here")]
    UnknownAgentKind { participant: ActorId, channel: ChannelId },
    /// The channel stopped before it started the actor of one taken in (issue 593): deleted
    /// meanwhile, since whoever takes someone in holds the session.
    #[error("Channel {channel} stopped before it took {participant} in")]
    Stopped { participant: ActorId, channel: ChannelId },
    /// Questions of an agent's call cannot be answered so (issue 165): they
    /// are not open, not put to the one answering, or not answered as they
    /// ask. The reason never repeats an answer.
    #[error("questions {question} in channel {channel} cannot be answered: {reason}")]
    Question { question: InquiryId, channel: ChannelId, reason: QuestionError },
    /// A thread that is not open in the channel - never opened, or closed (issue 557).
    #[error("thread {thread} is not open in channel {channel}")]
    ThreadNotOpen { thread: ThreadId, channel: ChannelId },
    /// A thread closed while someone still takes part in it (issue 557): whoever does is let go
    /// first.
    #[error("thread {thread} of channel {channel} is not closed while someone takes part in it")]
    ThreadNotEmpty { thread: ThreadId, channel: ChannelId },
    /// A participant that does not run in the thread named of the channel (issue 557): whom a
    /// brief is delegated to there, or whoever delegates it where the thread was opened; one let go
    /// from a thread it takes no part in (issue 602).
    #[error("{participant} takes no part in thread {thread} of channel {channel}")]
    NotInThread { participant: ActorId, thread: ThreadId, channel: ChannelId },
    /// One taken into a thread of the channel it takes part in already (issue 602).
    #[error("{participant} already takes part in thread {thread} of channel {channel}")]
    AlreadyInThread { participant: ActorId, thread: ThreadId, channel: ChannelId },
    /// What is kept of the channel's state - its history, who takes part - cannot be read (issue
    /// 659): the channel is not built, and its session holds it as one that cannot run.
    #[error("the history of channel {channel} cannot be read")]
    HistoryUnreadable {
        channel: ChannelId,
        #[source]
        cause: StoreError,
    },
    /// One taken into a further thread that takes part in one thread alone (issue 602): an
    /// external agent, which keeps one remote state in its channel.
    #[error("{participant} takes part in one thread of channel {channel} alone")]
    InOneThreadAlone { participant: ActorId, channel: ChannelId },
    /// One let go from the last thread it takes part in (issue 602): it leaves the channel
    /// instead.
    #[error("{participant} takes part in no other thread of channel {channel} than {thread}")]
    LastThread { participant: ActorId, thread: ThreadId, channel: ChannelId },
    /// Someone taken into a thread whose circle is closed (issue 602), or a person saying anything
    /// there from outside it (issue 690): those it was opened with take part in it and speak
    /// there, and nobody else.
    #[error(
        "the circle of thread {thread} of channel {channel} is closed: only those it was opened \
         with take part and speak in it"
    )]
    ClosedCircle { thread: ThreadId, channel: ChannelId },
    /// Delegating into a thread whose circle is open (issue 602): what its recipient makes of a
    /// brief is the first turn it ends there, which a thread others write in and are drawn into
    /// would mistake.
    #[error(
        "the circle of thread {thread} of channel {channel} is open: nothing is delegated into it"
    )]
    OpenCircle { thread: ThreadId, channel: ChannelId },
    /// A thread delegated into by another giver, or to another recipient, than a brief names
    /// (issue 557): a thread has one delegation, which brings back to its giver what its recipient
    /// made of it.
    #[error("thread {thread} of channel {channel} is delegated by another or to another")]
    DelegatedOtherwise { thread: ThreadId, channel: ChannelId },
    /// A brief into a thread whose delegation was let go (issue 598): its giver's word on what
    /// came of the last brief was none, or the giver left; the thread is to be closed.
    #[error("the delegation into thread {thread} of channel {channel} was let go")]
    DelegationLetGo { thread: ThreadId, channel: ChannelId },
    /// A brief given from another thread than the one the thread it goes into was opened at (issue
    /// 690): what comes of it is given back there, where the giver's turns read it one at a time.
    #[error("thread {thread} of channel {channel} is given briefs only from where it was opened")]
    NotWhereOpened { thread: ThreadId, channel: ChannelId },
    /// A brief into a thread from the giver's turn that gave its last brief (issue 616): what came
    /// of that one is given to read between the giver's turns, so that a turn gives a thread one
    /// brief.
    #[error("thread {thread} of channel {channel} was given a brief in this turn already")]
    BriefedInTurn { thread: ThreadId, channel: ChannelId },
    /// A brief into a thread quiet after a cancel (issue 557): delegating does not wake it, so that
    /// a giver cannot undo a user's cancel.
    #[error("thread {thread} of channel {channel} is quiet after a cancel")]
    ThreadQuiet { thread: ThreadId, channel: ChannelId },
}

/// Whether `error` of `ActorDirectory::resolve` or of building its actor says
/// that the participant cannot be run - its agent's personality, or the
/// component bundles it includes (issue 270), are gone or not the
/// agent's to read - rather than that the store failed.
pub(crate) fn cannot_run(error: &Error) -> bool {
    error.downcast_ref::<StoreError>().is_some_and(StoreError::is_absent_or_refused)
        || error
            .chain()
            .any(|e| e.downcast_ref::<ComponentError>().is_some_and(component_unavailable))
}

/// How long an actor that stops or leaves gets to end its task by itself
/// before it is aborted (issues 75, 377). An agent's tool under way is
/// interrupted rather than waited for (issue 161); this is for whatever
/// else hangs.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

/// How long letting a participant go waits for its actor to end: past `STOP_GRACE`, after which
/// that actor's task is aborted, by as long as the abort takes to reach it.
pub(crate) const LEAVE_GRACE: Duration = Duration::from_secs(STOP_GRACE.as_secs() + 1);

/// A change handed to `run` (`ChannelLoop::request`), with whom `run` answers once it has carried
/// it out (issue 593).
struct Request {
    change: ChannelLoopChange,
    carried_out: oneshot::Sender<()>,
}

/// What `run` answers a change it was handed (`ChannelLoop::request`, issue 593): that it carried
/// it out - the actor started and its join announced, or found removed again; the actor's leave
/// announced once its task has ended, at once for one without an actor, and nothing to let go of
/// one that neither runs nor attends (`Remove`); the handles built anew (`Mentions`); the tasks of
/// every actor ended (`End`); the thread's opening announced; the thread closed and announced; the
/// brief handed to the delegate; the history fitted into the channel's classification and announced
/// (`Fit`) -, or nothing, if `run` ended with the change under way or before
/// it was handed in, or the channel is gone, or a brief was not taken (issue 598: a thread no
/// longer open, delegated otherwise, its delegation let go). A change handed in before `run` starts
/// waits for it.
#[derive(Debug)]
pub struct Answer(oneshot::Receiver<()>);

impl Answer {
    /// Waits for the answer: whether `run` carried the change out.
    pub async fn carried_out(self) -> bool {
        self.0.await.is_ok()
    }

    /// The answer to a change carried out already, without `run`.
    fn given() -> Self {
        let (carried_out, answer) = oneshot::channel();
        let _ = carried_out.send(());
        Answer(answer)
    }
}

/// A change of what a running channel runs - its actors (issue 46), its threads (issue 557) - or
/// of what it announces in order with them - its history fitted (issue 650) -, carried out by
/// `run`, which owns the actors' tasks.
enum ChannelLoopChange {
    /// The actor to start - every actor of the channel is started so, as the channel is built and
    /// as a participant joins -, which `run` takes into the channel as it starts it but where the
    /// channel did before `run` ran (`TakenIn`, issue 659), from which position on it is given the
    /// history - `None`: what is said from its start on, a founder's (issue 420), a newcomer's
    /// granted no message (issue 568) or an actor's that starts again with its channel -, and on
    /// whose behalf it joined, in whose name `run` announces it as it starts it
    /// (`ParticipantJoined`, issue 408) in each thread it takes part in (issue 602), with what it
    /// was given (`HistoryShared`, issue 417) before the join in the thread it joined in - `None`
    /// for an actor that starts again with its channel or as a member (`start_member`, issue
    /// 659), or an internal one, which join nothing.
    Start(ChannelActor, TakenIn, Option<Position>, Option<SecurityContext>),
    /// The participants to take into the thread as far as it draws them in, and on whose behalf
    /// (issue 602): `run` takes them in as `ChannelLoop::draw_in` says.
    DrawIn(ThreadId, Vec<ActorId>, SecurityContext),
    /// The participant taken into a further thread or let go from one, as `ThreadChange` says, what
    /// it is called, and on whose behalf (issue 602): `run` records its join or its leave there in
    /// the name of their caller, and its actor, if one runs, takes part there or no longer
    /// (`ChannelLoop::change_thread`), going on in its other threads.
    Thread(ActorId, String, ThreadId, ThreadChange, SecurityContext),
    /// The participant to let go, and on whose behalf (`ChannelLoop::remove_actor`): `run` ends
    /// its actor and takes it out of the channel, if one runs, and announces its leave once its
    /// task has ended; announces it at once for one that has no actor but takes part in the
    /// history - left out as the channel started (issue 590) -; and does nothing otherwise.
    Remove(ActorId, SecurityContext),
    /// The one let go before `run` ran, what it was called, and on whose behalf it was let go - in
    /// whose name `run` announces it once its task has ended, at once without an actor
    /// (`ParticipantLeft`, issue 408), in each thread it has a membership in (issues 557, 602).
    Leave(ActorId, String, SecurityContext),
    /// The handles of the participants to build anew from the names of the actors, of one renamed
    /// with the name announced (`ChannelLoop::participant_renamed`, `rebuild_mentions`, issue
    /// 585).
    Mentions(Option<(ActorId, Name)>),
    /// The thread opened as `Opening` says, with its moderator, on whose behalf - in whose name
    /// `run` announces it (`ThreadOpened`, issue 557), before anyone founding it joins it, and
    /// records it among the channel's threads (`ChannelState::threads`), as it takes it into the
    /// channel (issue 659).
    Open(ThreadId, Opening, Arc<Thread>, SecurityContext),
    /// The thread to close, on whose behalf - in whose name `run` announces it (`ThreadClosed`) -,
    /// recorded closed at once: whoever closes it holds it, as whoever lets someone go from it does
    /// until they have left (issue 593). Left open while anyone takes part in it, whom it drew in
    /// since closing it was asked (issue 602): `run` answers all the same, and whoever asked finds
    /// it open.
    Close(ThreadId, SecurityContext),
    /// What is delegated into the thread (issue 557), on whose behalf: `run` records its briefs
    /// behind those of the thread's delegation, starting the delegation with it if the thread has
    /// none - announced in their caller's name (`ThreadDelegated`, issue 621) -, and hands them to
    /// the thread's delegate - starting it if it does not run.
    Delegate(ThreadId, Delegation, SecurityContext),
    /// The classification the channel has now, which every message of its history is fitted into
    /// (issues 133, 650): `run` has the channel's state record it in the system's name
    /// (`ChannelFitted`) and announces it.
    Fit(Classification),
    /// Every actor of the channel told to end, as the channel stops or is deleted
    /// (`ChannelLoop::end_actors`): `run` answers once their tasks have ended - what they sent
    /// until then routed - or were aborted after `STOP_GRACE` (issue 593). Nobody is taken out of
    /// the channel, and no leave is announced.
    End,
}

/// Who takes an actor `run` starts into the channel (`ChannelLoopChange::Start`, issue 659).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TakenIn {
    /// The channel did, as it was built or before `run` ran (`adopt`): `run` starts it only while
    /// it is still taken in, so that one removed again before is never started - it would run
    /// next to whoever joins under its id after it (issue 171).
    Already,
    /// `run` does, as it starts it: whoever lets it go is handed to `run` after it.
    ByRun,
}

/// What changes of where a participant takes part (issue 602): it joins a further thread - one
/// that may take part in several threads (`several`,
/// `ResolvedParticipant::takes_part_in_several_threads`) -, or leaves one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThreadChange {
    Joins { several: bool },
    Leaves,
}

/// How the actors of a channel end as it stops (`ChannelLoop::end_actors`): stopped, to be resumed
/// when it runs again, or leaving for good, as it or its session is deleted (issue 377).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// Stopped, each keeping what it is in the middle of.
    Stop,
    /// Leaving, as from a deleted channel.
    Leave,
}

/// Of each agent, the users taking part who may read its context, with the turn of the agent they
/// were asked in (`ChannelLoop::context_readers_of`, issue 628).
type ContextReaders = HashMap<ActorId, (Option<TurnId>, HashSet<ActorId>)>;

#[derive(Debug)]
pub struct ChannelLoop {
    id: ChannelId,
    session_id: SessionId,
    channel: Arc<ChannelController>,
    /// What builds the runtimes of its actors.
    runtime: ChannelRuntime,
    /// The services it works with, taken from `runtime` once (issue 229).
    policies: Policies,
    directory: ActorDirectory,
    /// The agents it asks whether one still exists, and whose context a reader may read.
    agents: Arc<AgentManager>,
    participation: Arc<Participation>,
    /// What the attachments of a message are claimed from (issue 282).
    attachments: Arc<AttachmentManager>,
    /// What builds the actors of its agents, as their kind says (issue 370).
    agent_builder: Arc<AgentBuilder>,
    /// The actors of the participants and of the channel's internal actors (issue 420), with the
    /// handles by which a mention names them; changed by `run` alone once it runs (issue 659), as
    /// `threads` is.
    actors: ChannelActors,
    /// Its open threads (issue 557), each with a moderator of its own: what an event's thread
    /// decides of it is what the channel delivers. Its line, and the threads opened since
    /// (`threads`), each with the actors that take part in it (issue 602); replaced as a whole
    /// when one is opened or closed, as `actors` is.
    threads: ArcSwap<HashMap<ThreadId, Arc<Thread>>>,
    /// The users taking part who may read the context of each agent (issues 628, 651), with the
    /// turn of the agent they were asked in: at the first message of that turn that carries a part
    /// only the owner sees (`Message::has_owners_parts`) - whom such messages are given with those
    /// parts. Asked anew in each turn, so that a right withdrawn holds from the next one on, and a
    /// user who joins during a turn is given them from the next one on.
    context_readers: ArcSwap<ContextReaders>,
    /// The changes handed to `run` (`request`) - actors to start or let go, threads to open or
    /// close, briefs to hand to a delegate -, each with its answer. `run` takes the receiver as it
    /// starts, so that it runs once, and it goes with `run`: the requests still queued then, and
    /// every one handed in after, are answered with nothing (issue 593).
    requests_tx: mpsc::UnboundedSender<Request>,
    requests_rx: sync::Mutex<Option<mpsc::UnboundedReceiver<Request>>>,
    /// The writer of its state (issue 658): its history, its threads and their delegations,
    /// which it records what happens in it by.
    state: Arc<ChannelStateController>,
    /// The read side of the histories (issue 379): the channel's own, as it
    /// is stored with its state after every entry.
    history_store: Arc<dyn HistoryStore>,
    /// The requests to invoke an operation of an agent its door admitted (issue 645), which the
    /// calls they lead to are checked against (`take_invocation`).
    invocations: AdmittedInvocations,
    /// Every event the channel took in, for tests that watch what happens
    /// in it beyond what a user is told; nobody follows a channel this way
    /// otherwise - a user follows their actor (issue 220).
    #[cfg(any(test, feature = "test-support"))]
    observed: broadcast::Sender<Envelope>,
}

/// Builds the channel `runtime` holds the controller of, and its actors, whose runtimes `runtime`
/// creates and which reach the channel through it once it exists.
///
/// It is the one way to a `ChannelLoop`, and the kernel's alone.
///
/// # Errors
/// `ChannelError::HistoryUnreadable` if its history cannot be read; whatever else reading its
/// state or building its threads and actors reports.
pub(crate) async fn build_channel(runtime: ChannelRuntime) -> Result<Arc<ChannelLoop>> {
    let channel_controller = Arc::clone(runtime.channel_controller());
    let channel = channel_controller.load();
    let id = channel.id;
    let session_id = channel.session_id;
    let history_store = Arc::clone(runtime.history_store());
    let directory = runtime.actor_directory().clone();
    // What of its state cannot be read keeps it from being built, as what it is.
    let unreadable = |cause: StoreError| -> Error {
        match cause {
            StoreError::Unreadable { .. } => {
                Error::new(ChannelError::HistoryUnreadable { channel: id, cause })
            }
            cause => Error::new(cause),
        }
    };
    let state = runtime.channel_states().controller(&channel_controller).await;
    let state = state.map_err(unreadable)?;
    let named = |participant| directory.named(participant);
    state.reconcile_stored(named).await.map_err(unreadable)?;

    let (requests_tx, requests_rx) = mpsc::unbounded_channel();
    let channel_loop = Arc::new(ChannelLoop {
        id,
        session_id,
        channel: channel_controller,
        policies: runtime.policies().clone(),
        directory,
        agents: Arc::clone(runtime.agent_manager()),
        participation: Arc::clone(runtime.participation()),
        attachments: Arc::clone(runtime.attachment_manager()),
        agent_builder: Arc::clone(runtime.agent_builder()),
        runtime,
        actors: ChannelActors::new(),
        threads: ArcSwap::from_pointee(HashMap::new()),
        context_readers: ArcSwap::from_pointee(HashMap::new()),
        requests_tx,
        requests_rx: sync::Mutex::new(Some(requests_rx)),
        state,
        history_store,
        invocations: AdmittedInvocations::default(),
        #[cfg(any(test, feature = "test-support"))]
        observed: broadcast::channel(128).0,
    });
    channel_loop.runtime.attach(&channel_loop);
    channel_loop.reconcile().await?;
    Ok(channel_loop)
}

impl ChannelLoop {
    /// The facets it asks its components for (issue 337).
    pub const COMPONENT_FACETS: &[TypeKey] = &[TypeKey::of::<dyn Moderator>()];

    /// Brings what runs in line with what should be as the channel is built (reconciling, issues
    /// 590, 659) - the leaves its history missed recorded already, as its state was taken over
    /// (`ChannelStateController::reconcile_stored`) -, in this order: its threads
    /// (`build_threads`), which everything after takes part in (issue 557); its own machinery,
    /// which holds no membership - its internal actors (issue 420), in its line, and the delegates
    /// of what is still delegated (`start_delegates`, issue 557); then each participant's actor in
    /// the threads of its open memberships (issues 557, 602), which go on, nothing recorded. A
    /// participant without one - listed while its join was not recorded, a store having failed in
    /// between - joins the line as its actor starts, in the system's name, so that whom the channel
    /// lists has a membership. One that no longer exists or may not run - a user or agent deleted,
    /// an agent whose personality, or what it includes, was withdrawn (issue 270) - is left out,
    /// nothing recorded, and given back later (`follow_agents`): the channel runs without it rather
    /// than not at all (issues 120, 198), and neither its owner's loss nor a third party - the
    /// personality's owner, the components' - keeps everyone else out.
    ///
    /// # Errors
    /// As `build_threads`; what building an actor reports, but for one that cannot run.
    async fn reconcile(&self) -> Result<()> {
        let threads = self.state.read(|state| state.threads.clone()).await;
        let attending = self.attending().await;
        self.build_threads(&threads).await?;
        let line = ThreadId::line(self.id);
        let internal_actors = self.channel().internal_actors.clone();
        for internal in &internal_actors {
            let resolved = ResolvedParticipant::internal(internal, self.session_id, self.id);
            self.add_actor(resolved, BTreeSet::from([line]), None, None).await?;
        }
        self.start_delegates().await;
        let participants = self.channel().participants.clone();
        for participant in &participants {
            let started = async {
                let Some(resolved) = self.resolve(participant).await? else {
                    return Ok(false);
                };
                self.participation.require_runnable(&resolved).await?;
                let open = attending.get(&participant.actor_id());
                self.start_listed(resolved, open).await?;
                Ok(true)
            }
            .await;
            match started {
                Ok(true) => {}
                Ok(false) => info!(
                    "{} of channel {} no longer exists and is left out",
                    participant.actor_id(),
                    self.id
                ),
                Err(e) if cannot_run(&e) => warn!(
                    "{} of channel {} cannot be run and is left out: {:#}",
                    participant.actor_id(),
                    self.id,
                    e
                ),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// A moderator for a thread of the channel, built from its components (issue 174) in its
    /// owner's name, as an agent's are in the agent's, with the roles of now (issue 321): what they
    /// ask is asked as they are built; routing, they act in the context of the event they route.
    /// One for each thread (issue 557), built as it is opened.
    ///
    /// # Errors
    /// `SessionError::InvalidComponents` if the components make no moderator; what reading the
    /// owner's context reports.
    async fn moderator(&self) -> Result<ComponentImpl<dyn Moderator>> {
        let runtime = &self.runtime;
        let channel = self.channel.load();
        let owner = channel.security_attributes.owner_id;
        let security_context = owner_context(runtime.user_manager(), owner).await?;
        let components = runtime
            .component_builder()
            .build(
                &channel.components,
                Self::COMPONENT_FACETS,
                &BuildContext::new(security_context, runtime.services().clone()),
            )
            .await
            .map_err(SessionError::InvalidComponents)?;
        Ok(components.one::<dyn Moderator>().await.map_err(SessionError::InvalidComponents)?)
    }

    /// The thread `thread` of the channel (issue 557), if it holds it - closed, it does not.
    fn thread(&self, thread: ThreadId) -> Option<Arc<Thread>> {
        self.threads.load().get(&thread).map(Arc::clone)
    }

    /// The threads a participant takes part in as its actor starts, of those `attending` its
    /// ranges of attendance hold open (issue 602): those still open, or else the line.
    fn taking_part(&self, attending: &BTreeSet<ThreadId>) -> BTreeSet<ThreadId> {
        let open = attending.iter().copied().filter(|thread| self.is_open(*thread));
        let threads: BTreeSet<ThreadId> = open.collect();
        match threads.is_empty() {
            true => BTreeSet::from([ThreadId::line(self.id)]),
            false => threads,
        }
    }

    /// Starts the actor of `resolved` as `start_member` does, without a proof: for the channel's
    /// own start and its following of its agents, which change what nobody else holds.
    ///
    /// # Errors
    /// As `add_actor`.
    async fn start_listed(
        &self,
        resolved: ResolvedParticipant,
        open: Option<&BTreeSet<ThreadId>>,
    ) -> Result<Answer> {
        if let Some(open) = open {
            return self.add_actor(resolved, self.taking_part(open), None, None).await;
        }
        let (from, threads) = self.rejoining(resolved.actor_id()).await;
        let joined = SecurityContext::system();
        self.add_actor(resolved, self.taking_part(&threads), from, Some(&joined)).await
    }

    /// `participant` with what its actor is built from
    /// (`ActorDirectory::resolve`).
    async fn resolve(&self, participant: &Participant) -> Result<Option<ResolvedParticipant>> {
        self.directory.resolve(participant, self.session_id, Some(self.id)).await
    }

    /// The session the channel belongs to (issues 123, 361), given it with
    /// its runtime; `None` once it is gone, or for a channel of none, in
    /// tests.
    pub(crate) fn session_loop(&self) -> Option<Arc<SessionLoop>> {
        self.runtime.session_loop()
    }

    /// Hands `actor` to `run` to take into the channel and start (`ChannelLoopChange::Start`, given
    /// `from` and `joined` as it says): it takes part in `threads` (issues 557, 602). The one way
    /// an actor enters the channel - when the channel is built and when a participant joins (issue
    /// 91). Taken in at once while `run` has not run - as the channel is built, or as it is to
    /// start -, by `run` from then on alone (issue 659). What `run` answers once it started it
    /// (issue 593).
    async fn adopt(
        &self,
        actor: Arc<dyn Actor>,
        resolved: ResolvedParticipant,
        threads: Arc<ArcSwap<BTreeSet<ThreadId>>>,
        from: Option<Position>,
        joined: Option<SecurityContext>,
    ) -> Answer {
        let adopted = ChannelActor { actor, participant: resolved, threads };
        self.change_runs(ChannelLoopChange::Start(adopted, TakenIn::ByRun, from, joined))
    }

    /// Hands `change` of who runs in the channel - an actor started or let go, a thread opened,
    /// the handles built anew - to `run`, which alone carries such changes out once it runs (issue
    /// 659). Before, the channel carries out at once what it can (`before_run`), under the lock
    /// `run` takes its requests by, so that it crosses neither `run` starting nor another such
    /// change, and hands `run` what is left. What `run` answers once it carried it out.
    fn change_runs(&self, change: ChannelLoopChange) -> Answer {
        let requests = self.requests_rx.lock().unwrap_or_else(sync::PoisonError::into_inner);
        let left = match requests.is_some() {
            true => self.before_run(change),
            false => Some(change),
        };
        left.map_or_else(Answer::given, |change| self.request(change))
    }

    /// Carries out at once what `change` changes of who runs in the channel, for a channel whose
    /// `run` has not run (`change_runs`): an actor taken in - `run` starts it only while it is
    /// still taken in (`TakenIn::Already`) -, a thread taken in, the handles built anew, an actor
    /// let go - its leave left to `run`, as the leave of one without an actor is. What is left for
    /// `run`.
    fn before_run(&self, change: ChannelLoopChange) -> Option<ChannelLoopChange> {
        match change {
            ChannelLoopChange::Start(adopted, _, from, joined) => {
                self.take_in_actor(&adopted);
                Some(ChannelLoopChange::Start(adopted, TakenIn::Already, from, joined))
            }
            ChannelLoopChange::Open(thread, opening, opened, by) => {
                self.take_in_thread(thread, &opened);
                Some(ChannelLoopChange::Open(thread, opening, opened, by))
            }
            ChannelLoopChange::Mentions(renamed) => {
                let renamed = renamed.as_ref().map(|(id, name)| (*id, name));
                self.actors.rename(renamed, &self.channel());
                None
            }
            ChannelLoopChange::Remove(id, by) => match self.drop_running(id) {
                Some(name) => Some(ChannelLoopChange::Leave(id, name, by)),
                None => Some(ChannelLoopChange::Remove(id, by)),
            },
            change => Some(change),
        }
    }

    /// Takes `opened`, the thread `thread` with its moderator, into the channel, unless it holds
    /// it: by `run`, as it opens it, or before `run` ran (`before_run`).
    fn take_in_thread(&self, thread: ThreadId, opened: &Arc<Thread>) {
        self.threads.rcu(|threads| {
            let mut threads = HashMap::clone(threads);
            threads.entry(thread).or_insert_with(|| Arc::clone(opened));
            threads
        });
    }

    /// Takes `adopted` into the channel: it takes part in its threads, whose moderators route to
    /// it, it is among the participants' actors, and it can be mentioned. By `run`, as it starts
    /// it, and by the channel as it is built, or before `run` ran (`adopt`).
    fn take_in_actor(&self, adopted: &ChannelActor) {
        let id = adopted.actor.id();
        for thread in adopted.threads.load().iter() {
            match self.thread(*thread) {
                Some(taking_part) => taking_part.add_actor(Arc::clone(&adopted.actor)),
                None => {
                    warn!("{} takes part in thread {} the channel {} has not", id, thread, self.id)
                }
            }
        }
        self.actors.take_in(adopted.clone(), &self.channel());
    }

    /// Whether `run` has started - running, or ended -, having taken the requests (issue 593).
    fn has_run(&self) -> bool {
        self.requests_rx.lock().unwrap_or_else(sync::PoisonError::into_inner).is_none()
    }

    /// Drops the requests of a channel that will never run, as it is taken out of its session
    /// before it started: whoever waits for an answer of it is answered with nothing (issue 593).
    pub(crate) fn never_to_run(&self) {
        drop(self.requests_rx.lock().unwrap_or_else(sync::PoisonError::into_inner).take());
    }

    /// Hands `change` to `run`, which carries the changes out one after the other, those handed to
    /// it before it ran first; what it answers once it carried it out.
    fn request(&self, change: ChannelLoopChange) -> Answer {
        let (carried_out, answer) = oneshot::channel();
        let _ = self.requests_tx.send(Request { change, carried_out });
        Answer(answer)
    }

    pub fn id(&self) -> ChannelId {
        self.id
    }

    pub fn session_id(&self) -> SessionId {
        self.session_id
    }

    pub fn name(&self) -> Name {
        self.channel.name()
    }

    /// Who the channel belongs to and who contributes to it (issue 11).
    pub fn security_attributes(&self) -> SecurityAttributes {
        self.channel.load().security_attributes.clone()
    }

    /// The channel's state (`ChannelStateController`, issue 658), the one writer of what it
    /// records, which its loop follows: what a procedure reads of a channel that runs. Who takes
    /// part where, the threads, and the history fitted into a new classification are recorded by
    /// `run`, as `run` decides when, in order with what runs and announced as it delivers (issues
    /// 659, 650).
    pub(crate) fn state(&self) -> &Arc<ChannelStateController> {
        &self.state
    }

    /// Has `run` record that the channel is classified `classification` now, which every message of
    /// its history fits into, and announce it (`ChannelStateController::fit`): for the
    /// procedure that reclassified it (`session::procedure::channel::reclassify`). Whether `run`
    /// carried it out - a channel that stopped meanwhile did not.
    pub(crate) async fn fit(&self, classification: Classification) -> bool {
        self.request(ChannelLoopChange::Fit(classification)).carried_out().await
    }

    /// The channel's controller: its document live, through which it is changed and stored - its
    /// name, language, description, use of the workspace and rules of approval, each asked by the
    /// store as it is stored.
    pub fn controller(&self) -> &Arc<ChannelController> {
        &self.channel
    }

    /// The channel as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn channel(&self) -> Arc<Channel> {
        self.channel.load()
    }

    /// `verb` on the channel, as its attributes are now, refused as a
    /// `ChannelError::Forbidden` that names what was refused, not why.
    async fn require(
        &self,
        context: &SecurityContext,
        verb: Verb,
        what: &'static str,
    ) -> Result<()> {
        let attributes = self.security_attributes();
        let channel = self.id;
        Ok(self
            .policies
            .access_policy()
            .require(context, ActionType::entity(Channel::KIND, verb, &attributes), |refused| {
                ChannelError::Forbidden { action: what, channel, refused }
            })
            .await?)
    }

    /// The classification of the channel's contents (issue 133).
    pub fn classification(&self) -> Classification {
        self.channel.classification()
    }

    pub(crate) fn actor(&self, actor_id: ActorId) -> Option<Arc<dyn Actor>> {
        self.actors.get(actor_id).map(|taken_in| taken_in.actor)
    }

    /// Whether an actor of `actor_id` runs in the channel: what another actor asks of it, the
    /// approver whether an agent asking still takes part (issue 567), without being handed the
    /// actor - actors reach each other through the channel alone.
    pub(crate) fn runs(&self, actor_id: ActorId) -> bool {
        self.actors.get(actor_id).is_some()
    }

    /// Whether an actor of `actor_id` runs in the channel and takes part in `thread` (issues 557,
    /// 602): whom a nudge, a request to answer again, a command or a brief there may ask.
    pub(crate) fn runs_in(&self, actor_id: ActorId, thread: ThreadId) -> bool {
        self.actors.get(actor_id).is_some_and(|actor| actor.takes_part_in(thread))
    }

    /// Who takes part in `thread` now (issue 602): the participants whose actors run there, in no
    /// particular order - not its internal actors (issue 420), which take no part. Whom a group
    /// handle said there addresses (`MentionDirectory::resolve`, issue 594).
    pub(crate) fn taking_part_in(&self, thread: ThreadId) -> Vec<ActorId> {
        self.actors.taking_part_in(thread, &self.channel())
    }

    /// The actor of `actor_id` if it is an agent of this channel - whom a request to carry out a
    /// command may name, which its agent holds.
    fn agent_actor(&self, actor_id: ActorId) -> Option<Arc<dyn Actor>> {
        actor_id.as_agent_id().and_then(|_| self.actor(actor_id))
    }

    /// Whether the actor of `actor` taken into the channel has turns of its own (`Actor::turns`):
    /// whose turn may be answered again, to whom a brief may be delegated.
    fn has_turns(&self, actor: ActorId) -> bool {
        self.actor(actor).is_some_and(|actor| actor.turns().is_some())
    }

    /// The turn under way of the participant `actor` in `thread` (issues 235, 602), if it is in one
    /// there that can still be ended, running or set aside - what a request to answer it again
    /// names.
    pub(crate) fn turn_under_way(&self, actor: ActorId, thread: ThreadId) -> Option<TurnId> {
        self.actor(actor)?.turns()?.turn_under_way(thread)
    }

    /// The thread the participant `actor` answers in now (issue 595), if it is in a turn
    /// (`Turns::answering_in`).
    pub(crate) fn answering_in(&self, actor: ActorId) -> Option<ThreadId> {
        self.actor(actor)?.turns()?.answering_in()
    }

    /// The thread the turn `turn` of `author` runs or ran in, if it can be asked for again: under
    /// way (issue 235), or `author`'s last turn, given up for a reason that may be answered again
    /// and with nothing after it in the channel's history (issue 259) - where a request to answer
    /// it again is made (issue 602).
    pub(crate) async fn retryable_turn(&self, author: ActorId, turn: TurnId) -> Option<ThreadId> {
        let threads = self.threads_taken_part_in(author).await;
        let under_way = |thread: &ThreadId| self.turn_under_way(author, *thread) == Some(turn);
        if let Some(thread) = threads.iter().copied().find(under_way) {
            return Some(thread);
        }
        for thread in threads {
            if self.given_up_last(author, turn, thread).await {
                return Some(thread);
            }
        }
        None
    }

    /// Whether `turn` is `author`'s last turn given up in `thread` and may be answered anew after
    /// (issues 259, 602).
    async fn given_up_last(&self, author: ActorId, turn: TurnId, thread: ThreadId) -> bool {
        let given_up = self.state.read(|state| state.history().turn_given_up_last(author, thread));
        given_up.await.is_some_and(|(last, reason)| last == turn && reason.may_be_answered_again())
    }

    /// The actor `user` acts through in this channel, or `None` if they are
    /// not a participant of it.
    ///
    /// Every envelope is built by the actor itself, so this is what decides
    /// whose name a message or an approval carries: there is deliberately no
    /// way to reach "some" user actor (issue 30).
    pub fn user_actor(&self, user: UserId) -> Option<Arc<UserActor>> {
        let actor = self.actor(ActorId::User(user))?;
        let any_actor: Arc<dyn Any + Send + Sync> = actor;
        Arc::downcast::<UserActor>(any_actor).ok()
    }

    /// The actor of `resolved`, taking part in `threads`, built but not yet taken in (`adopt`).
    async fn create_actor(
        &self,
        resolved: &ResolvedParticipant,
        threads: &Arc<ArcSwap<BTreeSet<ThreadId>>>,
    ) -> Result<Box<dyn Actor>> {
        let participant_runtime = self.runtime.participant_runtime(resolved, threads);
        Ok(match resolved.kind().clone() {
            ResolvedKind::User(user) => Box::new(UserActor::new(user, participant_runtime).await?),
            ResolvedKind::Agent(agent, personality) => {
                self.agent_builder.build(agent, personality, participant_runtime).await?
            }
            ResolvedKind::Approver(approver) => {
                Box::new(ApproverActor::new(approver, participant_runtime))
            }
            ResolvedKind::Delegate(thread) => Box::new(self.build_delegate(thread).await?),
        })
    }
}
