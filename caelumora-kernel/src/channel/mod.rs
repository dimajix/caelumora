//! A running channel: `ChannelLoop`, how it is built, and what it tells of itself and its actors;
//! a thread within it is `thread`'s, what is chosen of a new one `spec`'s, opening and closing one
//! `threads`'.

mod control;
mod delegation;
mod door;
mod history;
mod inbox;
mod participants;
mod participation;
mod resolved;
mod run;
mod spec;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
#[cfg(test)]
mod tests;
mod thread;
mod threads;

pub(crate) use history::history_start;
pub(crate) use participation::Participation;
pub(crate) use resolved::{ResolvedKind, ResolvedParticipant};
pub use spec::ThreadSpec;
pub(crate) use threads::{require_closing, require_opening, require_origin};

use crate::actor::approval::ApproverActor;
use crate::actor::delegate::DelegateActor;
use crate::actor::user::UserActor;
use crate::actor::AgentKinds;
use crate::attachment::AttachmentManager;
use crate::component::BuildContext;
use crate::controller::{ChannelController, ChannelStateController, ControllerManager};
use crate::kernel::{owner_context, ChannelRuntime};
use crate::moderator::Moderator;
use crate::session::SessionError;
use crate::session::SessionLoop;
use anyhow::{Error, Result};
use arc_swap::ArcSwap;
use caelumora_api::actor::Actor;
use caelumora_api::component::{ComponentError, ComponentImpl};
use caelumora_domain::actor::ActorId;
#[cfg(any(test, feature = "test-support"))]
use caelumora_domain::actor::Envelope;
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{Channel, ChannelId, Delegation, Opening, Participant, ThreadId};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::mention::MentionDirectory;
use caelumora_domain::message::MessageId;
use caelumora_domain::question::{QuestionError, QuestionId};
use caelumora_domain::security::{Refused, SecurityAttributes};
use caelumora_domain::session::SessionId;
use caelumora_domain::store::{StoreError, Stored};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::TurnId;
use caelumora_security::{ActionType, Enforcement, Policies, SecurityContext, Verb};
use caelumora_store::history::HistoryStore;
use futures::future;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync;
use std::sync::Arc;
use std::time::Duration;
use thread::Thread;
#[cfg(any(test, feature = "test-support"))]
use tokio::sync::broadcast;
use tokio::sync::{mpsc, oneshot};
use tokio::time;
use tokio_util::task::TaskTracker;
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
    Question { question: QuestionId, channel: ChannelId, reason: QuestionError },
    /// A thread that is not open in the channel - never opened, or closed (issue 557).
    #[error("thread {thread} is not open in channel {channel}")]
    ThreadNotOpen { thread: ThreadId, channel: ChannelId },
    /// A person opens a thread only at the channel's line (issue 557): deeper threads come from
    /// agents alone.
    #[error("a person opens a thread only at the line of channel {channel}")]
    NotAtTheLine { channel: ChannelId },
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
    /// Someone taken into a thread whose circle is closed (issue 602): those it was opened with
    /// take part in it, and nobody else.
    #[error(
        "the circle of thread {thread} of channel {channel} is closed: nobody is taken into it"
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
    /// A brief into a thread quiet after a cancel (issue 557): delegating does not wake it, so that
    /// a giver cannot undo a user's cancel.
    #[error("thread {thread} of channel {channel} is quiet after a cancel")]
    ThreadQuiet { thread: ThreadId, channel: ChannelId },
}

/// Whether `error` of `ResolvedParticipant::resolve` or of building its actor says
/// that the participant cannot be run - its agent's personality, or the
/// component bundles it includes (issue 270), are gone or not the
/// agent's to read - rather than that the store failed.
fn cannot_run(error: &Error) -> bool {
    error.downcast_ref::<StoreError>().is_some_and(StoreError::is_absent_or_refused)
        || error
            .chain()
            .any(|e| e.downcast_ref::<ComponentError>().is_some_and(ComponentError::is_unavailable))
}

/// The actor of a channel's participant, with the participant it was built
/// from, resolved, and what tells when its task has ended.
#[derive(Debug, Clone)]
struct ChannelActor {
    actor: Arc<dyn Actor>,
    /// The same actor as what it is, for one of the kernel's own that the channel reaches so.
    own: Option<OwnActor>,
    participant: ResolvedParticipant,
    /// The threads it takes part in (issues 557, 602): whose moderators may ask it, and what of the
    /// channel is delivered to it - an agent's. Shared with its runtime
    /// (`ParticipantRuntime::threads`), and changed by the channel alone, as it takes the actor
    /// into a further thread or lets it go from one.
    threads: Arc<ArcSwap<BTreeSet<ThreadId>>>,
    /// Tracks the actor's task while `run` runs it, so that whoever stops
    /// the actor can wait for the task to end without going through `run`
    /// (issue 187) - `run`'s `JoinSet` alone owns the task.
    task: TaskTracker,
}

impl ChannelActor {
    /// Whether it takes part in `thread` (issue 602): whether the thread's moderator may ask it,
    /// and what happens there is delivered to it.
    fn takes_part_in(&self, thread: ThreadId) -> bool {
        self.threads.load().contains(&thread)
    }
}

/// An actor of the kernel's own that the channel reaches as what it is (issue 643): the user's,
/// through which a person acts (`ChannelLoop::user_actor`, issue 30), and a thread's delegate
/// (`ChannelLoop::delegate_of`).
#[derive(Debug, Clone)]
enum OwnActor {
    User(Arc<UserActor>),
    Delegate(Arc<DelegateActor>),
}

/// The actors of a channel's participants.
type Actors = HashMap<ActorId, ChannelActor>;

/// How long an actor that stops or leaves gets to end its task by itself
/// before it is aborted (issues 75, 377). An agent's tool under way is
/// interrupted rather than waited for (issue 161); this is for whatever
/// else hangs.
pub const STOP_GRACE: Duration = Duration::from_secs(5);

/// How long letting a participant go waits for its actor to end (issue 171): past `STOP_GRACE`,
/// after which that actor's task is aborted, by as long as the abort takes to reach it. Past it, a
/// procedure that waits at a key is logged (issue 593).
pub(crate) const LEAVE_GRACE: Duration = Duration::from_secs(STOP_GRACE.as_secs() + 1);

/// Waits until the tasks `tasks` track have ended, at most `STOP_GRACE`,
/// and returns whether they did (issue 187). An actor whose task never
/// started has nothing tracked, and is not waited for.
async fn stopped(tasks: &[TaskTracker]) -> bool {
    for task in tasks {
        task.close();
    }
    time::timeout(STOP_GRACE, future::join_all(tasks.iter().map(TaskTracker::wait))).await.is_ok()
}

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
/// brief handed to the delegate -, or nothing, if `run` ended with the change under way or before
/// it was handed in, or the channel is gone, or a brief was not taken (issue 598: a thread no
/// longer open, delegated otherwise, its delegation let go). A change handed in before `run` starts
/// waits for it.
#[derive(Debug)]
pub(crate) struct Answer(oneshot::Receiver<()>);

impl Answer {
    /// Waits for the answer: whether `run` carried the change out.
    pub(crate) async fn carried_out(self) -> bool {
        self.0.await.is_ok()
    }

    /// The answer to a change carried out already, without `run`.
    fn given() -> Self {
        let (carried_out, answer) = oneshot::channel();
        let _ = carried_out.send(());
        Answer(answer)
    }
}

/// A change of what a running channel runs - its actors (issue 46), its threads (issue 557) -,
/// carried out by `run`, which owns the actors' tasks.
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
    controllers: Arc<ControllerManager>,
    participation: Arc<Participation>,
    /// What the attachments of a message are claimed from (issue 282).
    attachments: Arc<AttachmentManager>,
    /// What builds the actors of its agents, as their kind says (issue 370).
    agent_kinds: Arc<AgentKinds>,
    /// The actors of the participants and of the channel's internal actors
    /// (issue 420), each with what it was built from - what its context in
    /// the channel follows from; replaced as a whole
    /// when someone joins or leaves (issue 46), so that every reader sees
    /// one set. Filled as the channel is built, and changed by `run` alone
    /// once it runs (issue 659), as are `threads` and `mentions`.
    actors: ArcSwap<Actors>,
    /// Its open threads (issue 557), each with a moderator of its own: what an event's thread
    /// decides of it is what the channel delivers. Its line, and the threads opened since
    /// (`threads`), each with the actors that take part in it (issue 602); replaced as a whole
    /// when one is opened or closed, as `actors` is.
    threads: ArcSwap<HashMap<ThreadId, Arc<Thread>>>,
    mentions: ArcSwap<MentionDirectory>,
    /// The users taking part who may read the context of each agent (issue 628), with the turn of
    /// the agent they were asked in: at the first piece of that turn's answer that streamed
    /// reasoning that is the owner's - whom such pieces are given with that reasoning. Asked anew
    /// in each turn, so that a right withdrawn holds from the next one on, and a user who joins
    /// during a turn is given it from the next one on.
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
    /// Every event the channel took in, for tests that watch what happens
    /// in it beyond what a user is told; nobody follows a channel this way
    /// otherwise - a user follows their actor (issue 220).
    #[cfg(any(test, feature = "test-support"))]
    observed: broadcast::Sender<Envelope>,
}

impl ChannelLoop {
    /// The facets it asks its components for (issue 337).
    pub const COMPONENT_FACETS: &[TypeKey] = &[TypeKey::of::<dyn Moderator>()];

    /// Builds the channel `runtime` holds the controller of, and its actors,
    /// whose runtimes `runtime` creates and which reach the channel through
    /// it once it exists.
    pub async fn new(runtime: ChannelRuntime) -> Result<Arc<Self>> {
        let channel_controller = Arc::clone(runtime.channel_controller());
        let channel = channel_controller.load();
        let id = channel.id;
        let session_id = channel.session_id;
        let history_store = Arc::clone(runtime.history_store());
        let controllers = runtime.controller_manager();
        // What of its state cannot be read keeps it from being built, as what it is.
        let unreadable = |cause: StoreError| -> Error {
            match cause {
                StoreError::Unreadable { .. } => {
                    Error::new(ChannelError::HistoryUnreadable { channel: id, cause })
                }
                cause => Error::new(cause),
            }
        };
        let state = controllers.channel_state_controller(&channel_controller).await;
        let state = state.map_err(unreadable)?;
        let named = |participant| controllers.named(participant);
        state.reconcile_stored(named).await.map_err(unreadable)?;

        let (requests_tx, requests_rx) = mpsc::unbounded_channel();
        let channel_loop = Arc::new(Self {
            id,
            session_id,
            channel: channel_controller,
            policies: runtime.policies().clone(),
            controllers: Arc::clone(runtime.controller_manager()),
            participation: Arc::clone(runtime.participation()),
            attachments: Arc::clone(runtime.attachment_manager()),
            agent_kinds: Arc::clone(runtime.agent_kinds()),
            runtime,
            actors: ArcSwap::from_pointee(HashMap::new()),
            threads: ArcSwap::from_pointee(HashMap::new()),
            mentions: ArcSwap::from_pointee(MentionDirectory::default()),
            context_readers: ArcSwap::from_pointee(HashMap::new()),
            requests_tx,
            requests_rx: sync::Mutex::new(Some(requests_rx)),
            state,
            history_store,
            #[cfg(any(test, feature = "test-support"))]
            observed: broadcast::channel(128).0,
        });
        channel_loop.runtime.attach(&channel_loop);
        channel_loop.reconcile().await?;
        Ok(channel_loop)
    }

    /// Brings what runs in line with what should be as the channel is built (reconciling, issues
    /// 590, 659) - the leaves its history missed recorded already, as its state was taken over
    /// (`ChannelStateController::reconcile_stored`) -, in this order: its threads
    /// (`build_threads`), which everything after takes part in (issue 557); its own machinery,
    /// which holds no membership - its internal actors (issue 420), in its line, and the delegates
    /// of what is still delegated (`start_delegates`, issue 557); then each participant's actor in
    /// the threads of its open memberships (issues 557, 602), which go on, nothing recorded. A
    /// participant without one - listed while its join was not recorded, a store having failed in
    /// between - joins the line as its actor starts, in the kernel's name, so that whom the channel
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
                self.start_member(resolved, open).await?;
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
        let controllers = runtime.controller_manager();
        let security_context =
            owner_context(controllers, owner, channel.session_id, channel.id).await?;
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

    /// `participant` with what its actor is built from
    /// (`ResolvedParticipant::resolve`).
    async fn resolve(&self, participant: &Participant) -> Result<Option<ResolvedParticipant>> {
        ResolvedParticipant::resolve(&self.controllers, participant, self.session_id, Some(self.id))
            .await
    }

    /// The session the channel belongs to (issues 123, 361), given it with
    /// its runtime; `None` once it is gone, or for a channel of none, in
    /// tests.
    pub(crate) fn session_loop(&self) -> Option<Arc<SessionLoop>> {
        self.runtime.session_loop()
    }

    /// Hands `actor` to `run` to take into the channel and start (`ChannelLoopChange::Start`, given
    /// `from` and `joined` as it says): it takes part in `threads` (issues 557, 602), reached as
    /// what it is by `own` where it is one of the kernel's own (`OwnActor`). The one way
    /// an actor enters the channel - when the channel is built and when a participant joins (issue
    /// 91). Taken in at once while `run` has not run - as the channel is built, or as it is to
    /// start -, by `run` from then on alone (issue 659). What `run` answers once it started it
    /// (issue 593).
    async fn adopt(
        &self,
        actor: Arc<dyn Actor>,
        own: Option<OwnActor>,
        resolved: ResolvedParticipant,
        threads: Arc<ArcSwap<BTreeSet<ThreadId>>>,
        from: Option<Position>,
        joined: Option<SecurityContext>,
    ) -> Answer {
        let task = TaskTracker::new();
        let adopted = ChannelActor { actor, own, participant: resolved, threads, task };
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
                self.build_mentions(renamed.as_ref().map(|(id, name)| (*id, name)));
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

    /// Whether `actor` is the one of its id taken into the channel.
    fn is_taken_in(&self, actor: &Arc<dyn Actor>) -> bool {
        self.actors.load().get(&actor.id()).is_some_and(|it| Arc::ptr_eq(&it.actor, actor))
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
        self.actors.rcu(|actors| {
            let mut actors = HashMap::clone(actors);
            actors.insert(id, adopted.clone());
            actors
        });
        self.store_mentions(None);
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
    /// part where, and the threads, are recorded by `run`, as `run` decides when, in order with
    /// what runs (issue 659); fitting the history into a new classification, which waits for
    /// nothing that runs, a procedure records (`procedure::channel::reclassify`), and the loop
    /// follows it by ending its turns.
    pub(crate) fn state(&self) -> &Arc<ChannelStateController> {
        &self.state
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
        self.actors.load().get(&actor_id).map(|a| Arc::clone(&a.actor))
    }

    /// Whether an actor of `actor_id` runs in the channel: what another actor asks of it, the
    /// approver whether an agent asking still takes part (issue 567), without being handed the
    /// actor - actors reach each other through the channel alone.
    pub(crate) fn runs(&self, actor_id: ActorId) -> bool {
        self.actors.load().contains_key(&actor_id)
    }

    /// Whether an actor of `actor_id` runs in the channel and takes part in `thread` (issues 557,
    /// 602): whom a nudge, a request to answer again, a command or a brief there may ask.
    pub(crate) fn runs_in(&self, actor_id: ActorId, thread: ThreadId) -> bool {
        let actors = self.actors.load();
        actors.get(&actor_id).is_some_and(|actor| actor.takes_part_in(thread))
    }

    /// Who takes part in `thread` now (issue 602): the participants whose actors run there, in no
    /// particular order - not its internal actors (issue 420), which take no part. Whom a group
    /// handle said there addresses (`MentionDirectory::resolve`, issue 594).
    pub(crate) fn taking_part_in(&self, thread: ThreadId) -> Vec<ActorId> {
        let channel = self.channel();
        self.actors
            .load()
            .values()
            .filter(|running| running.takes_part_in(thread))
            .map(|running| running.actor.id())
            .filter(|id| !channel.is_internal(*id))
            .collect()
    }

    /// The actor of `actor_id` if it is an agent of this channel - whom a
    /// request to answer again or to carry out a command may name.
    fn agent_actor(&self, actor_id: ActorId) -> Option<Arc<dyn Actor>> {
        actor_id.as_agent_id().and_then(|_| self.actor(actor_id))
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
        match &self.actors.load().get(&ActorId::User(user))?.own {
            Some(OwnActor::User(actor)) => Some(Arc::clone(actor)),
            _ => None,
        }
    }

    /// The actor of `resolved`, taking part in `threads`, built but not yet taken in (`adopt`),
    /// and the same actor as what it is if it is one of the kernel's own the channel reaches so.
    async fn create_actor(
        &self,
        resolved: &ResolvedParticipant,
        threads: &Arc<ArcSwap<BTreeSet<ThreadId>>>,
    ) -> Result<(Arc<dyn Actor>, Option<OwnActor>)> {
        let participant_runtime = self.runtime.participant_runtime(resolved, threads);
        Ok(match resolved.kind().clone() {
            ResolvedKind::User(user) => {
                let actor = Arc::new(UserActor::new(user, participant_runtime).await?);
                (Arc::<UserActor>::clone(&actor), Some(OwnActor::User(actor)))
            }
            ResolvedKind::Agent(agent, personality) => {
                let actor = self.agent_kinds.build(agent, personality, participant_runtime).await?;
                (Arc::from(actor), None)
            }
            ResolvedKind::Approver(approver) => {
                (Arc::new(ApproverActor::new(approver, participant_runtime)), None)
            }
            ResolvedKind::Delegate(thread) => {
                let actor = Arc::new(self.build_delegate(thread).await?);
                (Arc::<DelegateActor>::clone(&actor), Some(OwnActor::Delegate(actor)))
            }
        })
    }
}
