//! What the tests of a running channel share (issue 370): those of the kernel, which run scripted
//! agents (`testing::ScriptedAgents`), and those of the agents' logic, which run real ones - a
//! channel of alice and her agent, started, and what is waited for in it. Behind the feature
//! `test-support`, as `crate::testing` is.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

#[cfg(test)]
mod listener;

#[cfg(test)]
pub(crate) use listener::{Listener, Told};

use crate::kernel::{ChannelRuntime, Kernel, ParticipantRuntime};
use crate::lock::KernelExecutor;
use crate::session::channel::invocations::AdmittedInvocation;
use crate::session::channel::thread::Thread;
use crate::session::channel::{
    build_channel, ChannelLoop, Ending, ResolvedParticipant, ThreadSpec,
};
use crate::session::command::help::HelpCommand;
use crate::session::command::{
    agent, participant, ChannelCommand, CommandExecutor, CommandProvider,
};
use crate::session::procedure::channel::{reclassify, Reclassify};
use crate::session::procedure::in_session::ChannelAt;
use crate::session::procedure::participant::{
    let_go_from_channel, Exit, LetGo, TakeIn, TakeIntoThread,
};
use crate::session::procedure::thread;
use crate::session::view::AgentContextView;
use crate::session::{SessionController, SessionError};
use crate::testing::shown;
use anyhow::{Error, Result};
use arc_swap::ArcSwap;
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Turns};
use caelumora_api::command::CommandError;
use caelumora_api::component::ComponentImpl;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope, EventContext, EventId};
use caelumora_domain::agent::{AgentChannelState, AgentId, Personality};
use caelumora_domain::approval::{ApprovalStrategy, Approver};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::testing::{founded, make_channel};
#[cfg(test)]
use caelumora_domain::channel::ChannelId;
use caelumora_domain::channel::{
    Channel, Circle, Delegation, HistoryAccess, InternalActor, Opening, Participant, ThreadId,
    ThreadOrigin, ThreadState,
};
use caelumora_domain::component::ComponentFailPolicy;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::ContentId;
use caelumora_domain::history::testing::{envelopes_of, messages_of};
use caelumora_domain::history::{Attended, Audience, History, Reader, Recorded, Takes};
use caelumora_domain::lock::Key;
use caelumora_domain::message::Message;
use caelumora_domain::message::MessageId;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::testing::bare_session;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::StoreResult;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::TurnId;
use caelumora_entity::compensation::CompensationLog;
use caelumora_locks::testing::TestLocks;
use caelumora_locks::{Conflict, Locks, Procedure};
use caelumora_security::{AccessPolicy, ActionType, Policies, SecurityContext};
use caelumora_store::testing::record_users;
use caelumora_store::testing::stored_agent;
use caelumora_store::{EntityStores, Persistence};
use futures::future::BoxFuture;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;
use std::future::Future;
use std::mem;
use std::sync;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::sync::broadcast::Receiver;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time;

/// An actor that sends the envelopes it is given as it starts, as they are written - in whatever
/// name, with whatever hops - and waits: what no actor of the kernel can, which builds its
/// envelopes itself (`Answering`). For the tests of what the channel does with such envelopes
/// (issue 372): in place of a delegate (`forge_delegate`, issue 557) or an agent (`forge_agent`,
/// issue 649). It answers in no turns of its own, unless made to send what an agent's turn sends
/// (`with_turns`).
#[derive(Debug)]
pub(crate) struct Forger {
    id: ActorId,
    envelopes: sync::Mutex<Vec<Envelope>>,
    /// Whether it has turns of its own (`Actor::turns`).
    has_turns: bool,
}

impl Forger {
    /// One that sends `envelopes` as `id`, of no turns of its own.
    pub fn sending(id: ActorId, envelopes: Vec<Envelope>) -> Arc<Self> {
        Arc::new(Self { id, envelopes: sync::Mutex::new(envelopes), has_turns: false })
    }

    /// One that sends `envelopes` as `id` and answers in turns of its own, as an agent: the steps
    /// and the end of a turn among them.
    pub fn with_turns(id: ActorId, envelopes: Vec<Envelope>) -> Arc<Self> {
        Arc::new(Self { id, envelopes: sync::Mutex::new(envelopes), has_turns: true })
    }
}

#[async_trait::async_trait]
impl Actor for Forger {
    fn id(&self) -> ActorId {
        self.id
    }
    fn name(&self) -> Name {
        Name::new("talker").expect("a name")
    }
    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |_| true
    }
    async fn run(&self, mut rx: Box<dyn EventReceiver>, tx: Box<dyn EventSender>) -> Result<()> {
        let envelopes = mem::take(&mut *self.envelopes.lock().unwrap());
        for envelope in envelopes {
            let _ = tx.send(envelope).await;
        }
        while rx.recv().await.is_some() {}
        Ok(())
    }
    fn turns(&self) -> Option<&dyn Turns> {
        self.has_turns.then_some(self)
    }
    fn stop(&self) {}
    fn end(&self) {}
}

/// Turns it never takes: what it sends of a turn is forged, and nothing is done to it.
impl Turns for Forger {
    fn state(&self) -> ActorState {
        ActorState::Idle
    }
    fn wakeup(&self) {}
    fn cancel(&self, _: Option<ThreadId>) -> bool {
        false
    }
    fn interrupt_tool_call(&self, _: TurnId, _: &str, _: String) -> bool {
        false
    }
    fn turn_under_way(&self, _: ThreadId) -> Option<TurnId> {
        None
    }
    fn answering_in(&self) -> Option<ThreadId> {
        None
    }
    fn retry_turn(&self, _: TurnId) -> bool {
        false
    }
}

/// Decides by a rule over the action alone, to refuse one thing and
/// allow the rest.
#[derive(Debug)]
pub struct Policy(pub fn(ActionType<'_>) -> bool);

#[async_trait::async_trait]
impl AccessPolicy for Policy {
    async fn check(&self, _context: &SecurityContext, action: ActionType<'_>) -> bool {
        (self.0)(action)
    }
}

/// Where a test gives a brief from (issue 690): `thread`, at a message of its own carrying the
/// call that gives it.
pub fn given_from(thread: ThreadId) -> ThreadOrigin {
    ThreadOrigin { thread, message: MessageId::new() }
}

/// The `CommandError` `error` is, which a test expects it to be.
pub fn as_command_error(error: &Error) -> &CommandError {
    error.downcast_ref().unwrap_or_else(|| panic!("expected a CommandError, got {error:#}"))
}

/// A running channel with alice and her agent, as `start` leaves it after
/// alice said "hello": the channel, alice's context, the agent and its
/// actor, what the channel takes in from then on (`ChannelLoop::observe`)
/// and its running task.
pub struct Stuck {
    pub channel: Arc<ChannelLoop>,
    pub context: SecurityContext,
    pub agent: AgentId,
    pub helper: Arc<dyn Actor>,
    pub events: broadcast::Receiver<Envelope>,
    pub running: JoinHandle<Result<Infallible>>,
}

/// Alice and her agent `name` of `personality`, stored in `store`: her context, the agent and her.
pub async fn alice_and_an_agent(
    store: &Persistence,
    name: &str,
    personality: Personality,
) -> (SecurityContext, AgentId, UserId) {
    let stores = EntityStores::open(store, &Policies::permitting_all()).unwrap();
    let alice = make_user("alice");
    record_users(&stores, &[&alice]).await;
    let context = SecurityContext::new(ActorId::User(alice.id));
    let agent = stored_agent(&stores, name, personality, context.initiator_id).await;
    (context, agent.id, alice.id)
}

/// An executor of the built-in commands a channel of a test runs - `/help`, the groups
/// `participant` and `agent` -, under `kernel`'s policy.
pub(crate) fn builtin_commands(kernel: &Kernel) -> CommandExecutor {
    let builtin = |id: &str, commands: Vec<Arc<dyn ChannelCommand>>| ComponentImpl {
        id: id.to_string(),
        fail_policy: ComponentFailPolicy::FailOpen,
        facet: Arc::new(commands) as Arc<dyn CommandProvider>,
    };
    CommandExecutor::new(
        Arc::clone(kernel.access_policy()),
        vec![
            builtin("help", vec![Arc::new(HelpCommand::new())]),
            builtin("participant", participant::commands()),
            builtin("agent", agent::commands(kernel.agent_manager())),
        ],
    )
    .unwrap()
}

/// The channel of `alice` and `agents`, with its approver and the built-in commands
/// (`builtin_commands`), in `kernel`, built but not running.
pub async fn channel_of_alice_and(
    kernel: Arc<Kernel>,
    alice: UserId,
    agents: &[AgentId],
) -> Arc<ChannelLoop> {
    let participants = agents.iter().map(|agent| Participant::Agent(*agent));
    let mut channel = Channel {
        participants: [Participant::User(alice)].into_iter().chain(participants).collect(),
        internal_actors: vec![InternalActor::Approver(Approver::new(ApprovalStrategy::Any))],
        security_attributes: SecurityAttributes::owned_by(ActorId::User(alice)),
        ..make_channel(SessionId::new(), "main")
    };
    // Stored, so that leaving it can be stored too, with its participants'
    // joins (issue 420).
    kernel.entity_stores().channels.create(&SecurityContext::system(), &mut channel).await.unwrap();
    kernel.state_store().put(channel.id, &mut founded(&channel)).await.unwrap();
    let commands = Arc::new(builtin_commands(&kernel));
    let session =
        kernel.session_manager().session_controller(bare_session(channel.session_id)).await;
    let channel = kernel.session_manager().channel_controller(channel).await;
    build_channel(ChannelRuntime::new(kernel, commands, session, channel, Weak::new()))
        .await
        .unwrap()
}

/// Waits for `actor` to reach `wanted`.
pub async fn settled(actor: &Arc<dyn Actor>, wanted: ActorState) {
    let state = || actor.turns().expect("an agent's turns").state();
    time::timeout(Duration::from_secs(5), async {
        while state() != wanted {
            time::sleep(Duration::from_millis(10)).await
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the agent does not reach {wanted:?}, it is {:?}", state()));
}

/// Runs `built` and has alice say "hello".
pub async fn start(
    (channel, context, agent, alice): (Arc<ChannelLoop>, SecurityContext, AgentId, UserId),
) -> Stuck {
    let events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });
    channel
        .user_actor(alice)
        .unwrap()
        .send_message(None, Some("hello".to_string()), None, Vec::new())
        .await
        .unwrap();
    let helper = channel.actor(ActorId::Agent(agent)).unwrap();
    Stuck { channel, context, agent, helper, events, running }
}

/// What `agent` answered next.
pub async fn answered(events: &mut Receiver<Envelope>, agent: AgentId) -> Vec<Message> {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id == ActorId::Agent(agent) {
                if let ActorEvent::TurnFinished { messages, .. } = envelope.event {
                    break messages;
                }
            }
        }
    })
    .await
    .expect("the agent answers")
}

/// The user `context` acts for.
pub fn alice_of(context: &SecurityContext) -> UserId {
    match context.initiator_id {
        ActorId::User(user) => user,
        other => panic!("{other} is no user"),
    }
}

/// What the tests make of a participant past its own API: an approver, to look an actor up by.
#[cfg(test)]
impl ResolvedParticipant {
    /// An approver of channel `channel_id` of session `session_id` - in
    /// tests, as the participant of an actor of whatever kind the channel
    /// only looks up.
    pub fn approver(session_id: SessionId, channel_id: ChannelId) -> Self {
        Self::internal(
            &InternalActor::Approver(Approver::new(ApprovalStrategy::default())),
            session_id,
            channel_id,
        )
    }
}

/// What the tests of a channel read of it and do to it past what its
/// users may (issue 370): its internals, behind the feature `test-support`
/// alone, under names of their own - the channel's API is not widened by
/// them.
impl ChannelLoop {
    /// Keeps that the person `by` was admitted to invoke `operation` of the agent `agent` with
    /// `arguments` by the request `request` (issue 645), as its door keeps a request it admitted
    /// (`AdmittedInvocations`): what the call an agent's work makes for that request is checked
    /// against - for a test of a person's call without the request that leads to it.
    pub fn admit_invocation(
        &self,
        request: EventId,
        by: UserId,
        agent: ActorId,
        operation: OperationDescription,
        arguments: Value,
    ) {
        let admitted = AdmittedInvocation { request, by, agent, operation, arguments };
        self.invocations.admit(admitted);
    }

    /// A thread at the line, delegated into as `delegation` says, whose delegate is forged
    /// (issue 557): an actor in its place that sends what `envelopes` makes for the thread as it
    /// is written (`Forger`) - what the channel admits of a delegate, tested without one. The
    /// thread is held and kept in the channel's state at once, as the channel builds it as it
    /// starts, opened by nobody and announced nowhere. Returns the thread.
    pub async fn forge_delegate(
        &self,
        delegation: Delegation,
        envelopes: impl FnOnce(ThreadId) -> Vec<Envelope>,
    ) -> ThreadId {
        let thread = ThreadId::new();
        let origin = ThreadOrigin { thread: ThreadId::line(self.id), message: MessageId::new() };
        let opening =
            Opening { origin, by: ActorId::System, circle: Circle::Closed, owned: Vec::new() };
        let held = ThreadState {
            opening: Some(opening.clone()),
            closed: false,
            delegation: Some(delegation),
        };
        self.state.keep_thread(thread, held).await;
        let moderator = self.moderator().await.expect("a moderator");
        let opened = Arc::new(Thread::new(moderator, Some(opening)));
        self.threads.rcu(|threads| {
            let mut threads = HashMap::clone(threads);
            threads.insert(thread, Arc::clone(&opened));
            threads
        });
        let delegate = ActorId::Delegate(thread);
        let resolved = ResolvedParticipant::delegate(thread, self.session_id, self.id);
        let forger = Forger::sending(delegate, envelopes(thread));
        let threads = Arc::new(ArcSwap::from_pointee(BTreeSet::from([thread])));
        self.adopt(forger, resolved, threads, None, None).await;
        thread
    }

    /// The agent `agent` taken into the channel's line with its actor forged (issue 649): an actor
    /// in its place, with turns of its own, that sends `envelopes` as they are written
    /// (`Forger`) - what the channel admits of an agent, tested without one that would send it.
    /// Resolved as the channel resolves an agent, so that its envelopes are admitted in its own
    /// context; listed in no document.
    pub async fn forge_agent(&self, agent: AgentId, envelopes: Vec<Envelope>) {
        let participant = Participant::Agent(agent);
        let resolved =
            self.resolve(&participant).await.expect("resolved").expect("an agent that exists");
        let forger = Forger::with_turns(ActorId::Agent(agent), envelopes);
        let threads = Arc::new(ArcSwap::from_pointee(BTreeSet::from([ThreadId::line(self.id)])));
        self.adopt(forger, resolved, threads, None, None).await;
    }

    /// Every event the channel takes in from now on (see `observed`).
    pub fn observe(&self) -> broadcast::Receiver<Envelope> {
        self.observed.subscribe()
    }

    /// The context of an event made for the channel by nobody in particular: in its session, in
    /// it and in its line (issue 557) - what a test sets the sender and the rest of in.
    pub fn event_context(&self) -> EventContext {
        EventContext::new(self.session_id, self.id, ActorId::None, String::new())
    }

    /// The actor of `actor` in the channel (`ChannelLoop::actor`).
    pub fn actor_of(&self, actor: ActorId) -> Option<Arc<dyn Actor>> {
        self.actor(actor)
    }

    /// The messages of the history it holds in memory, as they stand: what
    /// a test of the channel looks at.
    pub(crate) async fn history(&self) -> Vec<Message> {
        self.state.read(|state| messages_of(state.history())).await
    }

    /// What `read` makes of the history the channel holds in memory, as it was recorded: its
    /// entries with their senders and recipients, where it begins and ends.
    pub async fn reading_history<R>(&self, read: impl FnOnce(&History) -> R) -> R {
        self.state.read(|state| read(state.history())).await
    }

    /// The whole history, whoever may see it (`ChannelLoop::history`).
    pub async fn whole_history(&self) -> Vec<Message> {
        self.history().await
    }

    /// Records `messages` as said in the channel - in its history, in its line (issue 557),
    /// stored and announced, one after the other, by its state (`ChannelStateController::record`) -
    /// without routing them: what an actor that starts reads from there (issue 223).
    pub async fn record_said(&self, messages: Vec<Message>) {
        for message in messages {
            let sender = message.sender_id;
            let context =
                EventContext { sender_id: sender, initiator_id: sender, ..self.event_context() };
            let said = Envelope::new(context, ActorEvent::CompleteMessageGenerated(message));
            let recorded = Recorded::of(&said, sender, Audience::Everybody).expect("it is said");
            self.state.record(recorded).await.expect("the message is recorded");
        }
    }

    /// Has `user` say `text`, with the attachments `attachments` they uploaded for it, and waits
    /// until the channel recorded it in its history: the id of the message.
    ///
    /// # Panics
    /// If `user` takes no part, or the message is not sent, not shown to them or not recorded
    /// within five seconds.
    pub async fn say_as(&self, user: UserId, text: &str, attachments: Vec<ContentId>) -> MessageId {
        let actor = self.user_actor(user).expect("the user takes part");
        let mut watch = actor.watch();
        actor.send_message(None, Some(text.to_string()), None, attachments).await.expect("sent");
        let ActorEvent::CompleteMessageGenerated(said) =
            shown(&mut watch, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        // Shown as it is let in, recorded right after.
        time::timeout(Duration::from_secs(5), async {
            while !self
                .visible_messages(ActorId::User(user), Takes::Channel)
                .await
                .iter()
                .any(|m| m.id == said.id)
            {
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("in the history");
        said.id
    }

    /// Runs the channel until the stored state of `agent` fulfils `done` -
    /// what it takes in as it starts, read from the history behind its inbox
    /// (issue 223) -, then stops it; that state.
    ///
    /// # Panics
    /// If it does not within five seconds.
    pub async fn run_until(
        self: &Arc<Self>,
        agent: AgentId,
        done: impl Fn(&AgentChannelState) -> bool,
    ) -> AgentChannelState {
        let running = tokio::spawn({
            let channel = Arc::clone(self);
            async move { channel.run().await }
        });
        let state = time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(state) = self.stored_agent_channel_state(agent).await {
                    if done(&state) {
                        break state;
                    }
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the agent's state comes to stand so");
        running.abort();
        state
    }

    /// The messages `participant`, taking in the channel as `takes` says, sees of the history, read
    /// from the store as a view reads them (issues 379, 417).
    pub async fn visible_messages(&self, participant: ActorId, takes: Takes) -> Vec<Message> {
        self.visible_events(participant, takes)
            .await
            .iter()
            .filter_map(ActorEvent::said)
            .cloned()
            .collect()
    }

    /// The events `participant`, taking in the channel as `takes` says, sees of the history, as
    /// `visible_messages` reads them: who joined or left among them (issue 408).
    pub async fn visible_events(&self, participant: ActorId, takes: Takes) -> Vec<ActorEvent> {
        self.history_store
            .page(
                self.id,
                &Reader::participant(participant, takes),
                Position::START,
                None,
                10_000,
                None,
            )
            .await
            .expect("the history is read")
            .events()
            .cloned()
            .collect()
    }

    /// Where `participant` was given what went to every participant (`HistoryStore::attendance`,
    /// issues 417, 557).
    pub async fn attendance(&self, participant: ActorId) -> Vec<Attended> {
        self.history_store.attendance(self.id, participant).await.expect("the history is read")
    }

    /// The items of the whole history, each in the envelope it came in, its messages folded as
    /// they stand (`envelopes_of`).
    pub async fn history_entries(&self) -> Vec<Envelope> {
        self.state.read(|state| envelopes_of(state.history())).await
    }

    /// The thread the message saying `text` was said in, once the history holds it (issue 595) - at
    /// most five seconds, after which the test fails.
    pub async fn thread_said_in(&self, text: &str) -> ThreadId {
        let saying =
            |event: &ActorEvent| event.said().is_some_and(|m| m.content.as_deref() == Some(text));
        time::timeout(Duration::from_secs(5), async {
            loop {
                let found = self
                    .state
                    .read(|state| {
                        let mut nodes = state.history().from(Position::START);
                        nodes
                            .find(|node| saying(node.entry.event()))
                            .and_then(|node| node.entry.thread())
                    })
                    .await;
                if let Some(thread) = found {
                    return thread;
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("said")
    }

    /// The entries of the whole history once `done` holds of them, waited for as `run` records -
    /// at most five seconds, after which the test fails.
    pub async fn history_once(&self, done: impl Fn(&[Envelope]) -> bool) -> Vec<Envelope> {
        time::timeout(Duration::from_secs(5), async {
            loop {
                let entries = self.history_entries().await;
                if done(&entries) {
                    return entries;
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("recorded as wanted")
    }

    /// The last entry of the history as it was recorded, unfolded, in the envelope it came in.
    pub async fn last_history_entry(&self) -> Option<Envelope> {
        self.state
            .read(|state| state.history().last().map(|node| node.entry.delivered_at(node.seq)))
            .await
    }

    /// The message `id` of the history (`ChannelLoop::message`).
    pub async fn message_of(&self, id: MessageId) -> Option<Message> {
        self.message(id).await
    }

    /// `participant`, whom the channel lists, resolved, as a procedure resolves whom it takes in.
    pub(crate) async fn resolved(&self, participant: ActorId) -> ResolvedParticipant {
        let listed =
            self.channel().participants.iter().find(|p| p.actor_id() == participant).cloned();
        let listed = listed.expect("listed");
        self.resolve(&listed).await.expect("read").expect("resolved")
    }

    /// A thread at a message of the line that is not in its history, opened on behalf of `context`
    /// as `run` opens one - recorded by the channel's state, taken in by the channel -, also before
    /// `run` runs: nobody is drawn into it as it is opened, and whom the state lets in may be taken
    /// into it before `run` takes them in (issue 659).
    #[cfg(test)]
    pub(crate) async fn opened_as_run_opens(&self, context: &SecurityContext) -> ThreadId {
        let thread = ThreadId::new();
        let origin = ThreadOrigin { thread: ThreadId::line(self.id), message: MessageId::new() };
        let opening = ThreadSpec::new(origin).opening(context.caller_id);
        let moderator = self.moderator().await.expect("a moderator");
        self.take_in_thread(thread, &Arc::new(Thread::new(moderator, Some(opening.clone()))));
        let announcing =
            self.directory.answering(&self.channel(), context, ThreadId::line(self.id)).await;
        assert!(self.state.open(thread, opening, &announcing).await.stored.is_ok(), "opened");
        thread
    }

    /// What `user`, taking part there, says in `thread`, once the history holds it: a message a
    /// person opens a thread at (issue 595, `channel::require_origin`).
    pub async fn said_by(&self, user: UserId, thread: ThreadId) -> MessageId {
        let actor = self.user_actor(user).expect("takes part");
        let text = format!("said by {user} in {thread}");
        actor.send_message(Some(thread), Some(text.clone()), None, Vec::new()).await.expect("said");
        let said = |item: &Envelope| {
            item.event.said().filter(|m| m.content.as_deref() == Some(text.as_str())).map(|m| m.id)
        };
        time::timeout(Duration::from_secs(5), async {
            loop {
                let found = self.history_entries().await.iter().find_map(said);
                // In the store, too, which what is asked of an origin reads.
                if let Some(id) = found {
                    if self.said_in(id).await.is_some() {
                        break id;
                    }
                }
                time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("in the history")
    }

    /// The channel's line, at a message `user`, taking part there, says in it (`said_by`): where
    /// a test opens a thread (issue 595).
    pub async fn at_the_line(&self, user: UserId) -> ThreadOrigin {
        let line = ThreadId::line(self.id);
        ThreadOrigin { thread: line, message: self.said_by(user, line).await }
    }

    /// The controller of the channel's session, as its actors read it
    /// (`ChannelRuntime::session_controller`): what a test changes of the
    /// session where the channel runs without its session's loop.
    pub fn session_controller_of(&self) -> Arc<SessionController> {
        Arc::clone(self.runtime.session_controller())
    }

    /// The turn under way of the participant `actor` in the channel's line
    /// (`ChannelLoop::turn_under_way`).
    pub fn turn_of(&self, actor: ActorId) -> Option<TurnId> {
        self.turn_in(actor, ThreadId::line(self.id))
    }

    /// The turn under way of the participant `actor` in `thread`, running or set aside (issue
    /// 602, `ChannelLoop::turn_under_way`).
    pub fn turn_in(&self, actor: ActorId, thread: ThreadId) -> Option<TurnId> {
        self.turn_under_way(actor, thread)
    }

    /// Stops every actor, as stopping the channel with its session does
    /// (`ChannelLoop::end_actors`).
    pub async fn stop_all_actors(&self) {
        self.end_actors(Ending::Stop).await;
    }

    /// Has every actor leave, as deleting the channel does (`ChannelLoop::end_actors`).
    pub async fn leave_all_actors(&self) {
        self.end_actors(Ending::Leave).await;
    }

    /// The state of `agent` in this channel, as stored; the default, nothing begun, if none is.
    ///
    /// # Errors
    /// Whatever the `StateStore` reports.
    pub async fn stored_agent_channel_state(
        &self,
        agent: AgentId,
    ) -> StoreResult<AgentChannelState> {
        let states = self.runtime.kernel().state_store();
        states.get((agent, self.id)).await.map(Option::unwrap_or_default)
    }

    /// What `agent` saw in the channel, as a viewer who may read it is shown
    /// it: its state and its transcript as stored, and the channel's history
    /// as it saw it (`AgentContextView`).
    pub async fn agent_context(&self, agent: AgentId) -> AgentContextView {
        let state = self.stored_agent_channel_state(agent).await.expect("the state is read");
        AgentContextView::of(
            agent,
            self.id,
            state,
            Arc::clone(&self.history_store),
            Arc::clone(self.runtime.transcript_store()),
            Arc::clone(self.runtime.prompts()),
        )
    }

    /// `channel` of `session`, built but not running, in no session
    /// (`ChannelRuntime::outside_a_session`).
    ///
    /// # Errors
    /// As `build_channel`.
    pub async fn outside_a_session(
        kernel: Arc<Kernel>,
        session: Session,
        channel: Channel,
    ) -> Result<Arc<Self>> {
        build_channel(ChannelRuntime::outside_a_session(kernel, session, channel)).await
    }

    /// This channel built again, as after a restart (`ChannelRuntime::restarted`).
    ///
    /// # Errors
    /// As `build_channel`.
    pub async fn restarted(&self) -> Result<Arc<Self>> {
        build_channel(self.runtime.restarted()).await
    }

    /// The runtime of `actor` in this channel, attached to it, as its turns act through it - for
    /// tests, where no actor runs: the participant's, acting in its context as the controllers
    /// hold it (issue 516), or, for an actor that takes no part, one in its own name without roles.
    pub(crate) fn new_participant_runtime(&self, actor: ActorId) -> ParticipantRuntime {
        match self.actors.get(actor) {
            Some(taking_part) => {
                self.runtime.participant_runtime(&taking_part.participant, &taking_part.threads)
            }
            None => self.runtime.new_participant_runtime(actor),
        }
    }
}

/// What the tests do to a channel as the entry points do (issue 593) - add a participant to it or
/// let one go from it, reclassify it, open and close its threads -: in its session by the procedure
/// (`TakeIn`, `LetGo`, `channel::Reclassify`, `thread::Open`, `thread::Close`), failing as the
/// building blocks fail (`SessionError::untyped`); a channel of no session, which no procedure
/// reaches, by its building block under a hold of the channel (`Holding`).
impl ChannelLoop {
    /// Removes `participant` from the channel on behalf of `context`, as `LetGo::removed` does.
    ///
    /// # Errors
    /// As `session::procedure::participant::let_go_from_channel`.
    pub async fn remove_participant(
        self: &Arc<Self>,
        context: &SecurityContext,
        participant: ActorId,
    ) -> Result<()> {
        self.let_go_by(context, participant, Exit::removing(context, participant)).await
    }

    /// Takes `participant` out of the channel by their own act, as `LetGo::leaving` does.
    ///
    /// # Errors
    /// As `session::procedure::participant::let_go_from_channel`.
    pub async fn leave(
        self: &Arc<Self>,
        context: &SecurityContext,
        participant: ActorId,
    ) -> Result<()> {
        self.let_go_by(context, participant, Exit::Leaving).await
    }

    /// Lets `participant` go from the channel on behalf of `context` by the way `exit` says: in its
    /// session by `LetGo`; in a channel of no session under a hold of the channel, as
    /// `session::procedure::participant::let_go_from_channel` lets one go.
    async fn let_go_by(
        self: &Arc<Self>,
        context: &SecurityContext,
        participant: ActorId,
        exit: Exit,
    ) -> Result<()> {
        if let Some(session) = self.session_loop() {
            let (id, from) = (session.id(), Some(self.id));
            let letting_go = match exit {
                Exit::Removed => LetGo::removed(context, id, participant, from),
                Exit::Leaving => LetGo::leaving(context, id, participant, from),
            };
            return session.procedures().run(letting_go).await.map_err(SessionError::untyped);
        }
        let (channel, context) = (Arc::clone(self), context.clone());
        let kernel = Arc::clone(self.runtime.kernel());
        self.holding(async move {
            let channel = ChannelAt::Running(channel);
            let letting_go = let_go_from_channel(&kernel, &channel, &context, participant, exit);
            letting_go.await.map_err(SessionError::untyped)
        })
        .await
    }

    /// Gives the channel `classification` on behalf of `context` by the procedure that does it
    /// (`channel::Reclassify`), as an entry point does.
    ///
    /// # Errors
    /// As `session::procedure::channel::reclassify`.
    pub async fn reclassify_by_procedure(
        self: &Arc<Self>,
        context: &SecurityContext,
        classification: Classification,
    ) -> Result<()> {
        if let Some(session) = self.session_loop() {
            let reclassifying = Reclassify::new(context, session.id(), self.id, classification);
            return session.procedures().run(reclassifying).await.map_err(SessionError::untyped);
        }
        let (channel, context) = (Arc::clone(self), context.clone());
        let kernel = Arc::clone(self.runtime.kernel());
        let key = Key::Channel(self.session_id, self.id);
        self.holding(async move {
            let held = TestLocks::default();
            let locks = held.holding(key);
            let locked = locks.locked(key)?;
            let channel = ChannelAt::Running(channel);
            let reclassifying = reclassify(&kernel, &locked, &channel, &context, classification);
            reclassifying.await.map_err(SessionError::untyped)
        })
        .await
    }

    /// Adds `participant` to the channel on behalf of `context`, seeing as much of its history as
    /// `history` grants, as `TakeIn::added` does with the channel named.
    ///
    /// # Errors
    /// As `TakeIn::added`; if the channel belongs to no session.
    pub async fn add_participant(
        self: &Arc<Self>,
        context: &SecurityContext,
        participant: ActorId,
        history: HistoryAccess,
    ) -> Result<()> {
        let session = self
            .session_loop()
            .ok_or_else(|| Error::msg("a channel of no session takes nobody in"))?;
        let into = Some((self.id, history));
        let adding = TakeIn::added(context, session.id(), participant, into);
        session.procedures().run(adding).await.map_err(SessionError::untyped)
    }

    /// Opens a thread of the channel as `spec` says on behalf of `context`, by the procedure that
    /// does it (`thread::Open`), as an entry point does; in a channel of no session without
    /// founders.
    ///
    /// # Errors
    /// As `thread::Open`; if a channel of no session is to take founders in, else as
    /// `ChannelLoop::open_thread`.
    pub async fn open_thread_by_procedure(
        self: &Arc<Self>,
        context: &SecurityContext,
        spec: ThreadSpec,
    ) -> Result<ThreadId> {
        if let Some(session) = self.session_loop() {
            let opening = thread::Open::new(context, session.id(), self.id, spec);
            return session.procedures().run(opening).await.map_err(SessionError::untyped);
        }
        // A channel of no session takes nobody in: its threads are opened without founders.
        anyhow::ensure!(spec.founders.is_empty(), "a channel of no session takes no founders in");
        let (channel, context) = (Arc::clone(self), context.clone());
        let opened = ThreadId::new();
        let key = Key::Thread(self.session_id, self.id, opened);
        // Waited for where `run` ran: a channel in a test may not run, and is not waited for then.
        let opening = async move {
            let held = TestLocks::default();
            let locks = held.holding(key);
            let opening = channel.open_thread(&locks.locked(key)?, &context, opened, &spec).await?;
            let answer = CompensationLog::default().keep("opening a thread", opening);
            if channel.has_run() {
                answer.carried_out().await;
            }
            Ok(())
        };
        self.holding(opening).await?;
        Ok(opened)
    }

    /// Takes `participant` into `thread` on behalf of `context` by the procedure that does it
    /// (`TakeIntoThread::added`), as an entry point does; in a channel of no session by the
    /// channel's building block under a hold of the channel.
    ///
    /// # Errors
    /// As `TakeIntoThread`, else as `ChannelLoop::take_into_thread`.
    pub async fn take_into_thread_by_procedure(
        self: &Arc<Self>,
        context: &SecurityContext,
        thread: ThreadId,
        participant: ActorId,
    ) -> Result<()> {
        if let Some(session) = self.session_loop() {
            let taking_in =
                TakeIntoThread::added(context, session.id(), self.id, thread, participant);
            return session.procedures().run(taking_in).await.map_err(SessionError::untyped);
        }
        let (channel, context) = (Arc::clone(self), context.clone());
        self.holding(async move {
            let resolved = channel.resolved(participant).await;
            channel.take_into_thread(&resolved, thread, &context).await?.carried_out().await;
            Ok(())
        })
        .await
    }

    /// Closes `thread` on behalf of `context` by the procedure that does it (`thread::Close`), as
    /// an entry point does.
    ///
    /// # Errors
    /// As `ChannelLoop::close_thread`.
    pub async fn close_thread_by_procedure(
        self: &Arc<Self>,
        context: &SecurityContext,
        thread: ThreadId,
    ) -> Result<bool> {
        if let Some(session) = self.session_loop() {
            let closing = thread::Close::new(context, session.id(), self.id, thread);
            return session.procedures().run(closing).await.map_err(SessionError::untyped);
        }
        let (channel, context) = (Arc::clone(self), context.clone());
        let (closed_tx, closed_rx) = oneshot::channel();
        let key = Key::Thread(self.session_id, self.id, thread);
        self.holding(async move {
            let held = TestLocks::default();
            let locks = held.holding(key);
            let closed = channel.close_thread(&locks.locked(key)?, &context, thread).await?;
            let _ = closed_tx.send(closed);
            Ok(())
        })
        .await?;
        Ok(closed_rx.await.unwrap_or(false))
    }

    /// Ends the turns in `thread`, in every thread if `None`, as a procedure that holds the channel
    /// does (`cancel_actors`), by the proof of a table of the test's own. Returns the names of the
    /// actors whose turn it ended.
    pub fn cancel_actors_held(&self, thread: Option<ThreadId>) -> Vec<String> {
        let key = Key::Channel(self.session_id, self.id);
        let held = TestLocks::default();
        let locks = held.holding(key);
        self.cancel_actors(&locks.locked(key).unwrap(), thread).unwrap()
    }

    /// Carries `change` out under a hold of the channel, for a channel of no session.
    async fn holding(
        &self,
        change: impl Future<Output = Result<()>> + Send + 'static,
    ) -> Result<()> {
        let key = Key::Channel(self.session_id, self.id);
        under_hold(self.runtime.kernel().procedures(), key, change).await
    }
}

/// Carries `change` out through `procedures`, holding `key` exclusively: for a test that changes an
/// object no procedure of the entry points reaches - a channel of no session, a session loop that
/// runs in no manager (issue 593).
///
/// # Errors
/// What `change` fails with.
pub(crate) async fn under_hold(
    procedures: &KernelExecutor,
    key: Key,
    change: impl Future<Output = Result<()>> + Send + 'static,
) -> Result<()> {
    let change = sync::Mutex::new(Box::pin(change) as BoxFuture<'static, Result<()>>);
    procedures.run(Holding { key, change }).await
}

/// A change of a test, carried out holding `key` exclusively.
struct Holding {
    key: Key,
    /// Behind a lock, since a procedure is `Sync` and a boxed future only `Send`.
    change: sync::Mutex<BoxFuture<'static, Result<()>>>,
}

#[async_trait]
impl Procedure for Holding {
    type Plan = ();
    type Output = ();
    type Error = Error;
    type Context = Kernel;

    async fn enumerate(&self, _: &Kernel, locks: &mut Locks<'_>) -> Result<(), Conflict> {
        locks.exclusive(self.key)
    }

    async fn carry_out(
        self,
        (): (),
        _: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), Error> {
        self.change.into_inner().unwrap_or_else(sync::PoisonError::into_inner).await
    }
}
