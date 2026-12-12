//! The actor of an external agent (issue 179): an agent that runs elsewhere
//! and is reached through its personality's `ExternalAgent` component. It
//! has no turn, no tools, no transcript - the remote agent does all that.
//! What it does here is what every participant does: it is asked, it
//! answers, and it can be cancelled and stopped.
//!
//! It hears what the others say, as every participant does, and takes it in
//! as an agent run here does (issue 206): all of it into its history, with
//! its own answers; what it hears of what others said - their words
//! (`Message::as_heard`, issue 224) - as it passes its perceive processors,
//! into its transcript (issue 196). When it is
//! asked, it gives the remote agent the prompt parts its context provider
//! assembles that it was not given yet - the frame of what was said, such
//! as who is in the channel (issues 204, 214) - and its transcript - which then starts anew, so
//! that it holds what the remote agent has not heard yet, and what was
//! given in each call stays as a branch of it, the context of that call's
//! answer (issue 205) - and publishes what comes back. That is all that is
//! known of it, and all that is kept: in its `AgentChannelState`, as every
//! agent's, with what ties it to the remote side (`RemoteState`, issue
//! 206). What it reads beyond that, its prompt providers read, as for a
//! turn (`Situation`).
//!
//! Every request is a piece of work (`Work`), as a turn is (issues 211,
//! 212): done in the request's contexts, bound by the channel as it was
//! when it began, its answer classified as what it has seen - and given up
//! when the channel was lowered since.

mod exchange;
mod machine;
mod open_tasks;

use self::machine::{Brought, Effect, ExternalMachine};
use super::agent_control::{AgentControl, Signal};
use super::body::AgentBody;
use super::shell::{self, Aborted, Effects};
use crate::command::AgentCommand;
use crate::external::{ExternalAgent, ExternalAgentResult, ExternalStream};
use crate::message::PerceiveInProcessor;
use crate::prompt::external_context::EXTERNAL_CONTEXT_KIND;
use crate::prompt::ContextProvider;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Turns};
use caelumora_api::command::CommandProvider;
use caelumora_api::component::ComponentImpl;
use caelumora_api::model::ModelProfileProvider;
use caelumora_api::runtime::{ActorRuntime, WorkRuntime};
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::context::{KnowledgeRef, PromptPart};
use caelumora_domain::history::Heard;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::text::shortened;
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use futures::stream::{self, BoxStream};
use futures::StreamExt;
use std::future::Future;
use std::sync::Arc;
use tracing::{info, warn};

#[derive(Debug)]
pub(crate) struct ExternalAgentActor {
    /// What it is in the channel, as every agent is (issue 355): who it is, in whose name it acts,
    /// its state there, how it hears, its commands - what they stage is in its transcript, given to
    /// the remote agent with its next call. Its context provider gives the remote agent what it is
    /// given besides what was said - the frame of it, such as who is in the channel (issues 204,
    /// 214) -, by default `external_context`.
    body: AgentBody,
    /// Where its machine publishes what it is, and where `cancel`, `stop` and `end` leave their
    /// signals for it (issue 667).
    control: AgentControl,
    /// The remote agent: exactly one (issue 179).
    remote: ComponentImpl<dyn ExternalAgent>,
}

impl ExternalAgentActor {
    /// The facets it asks its components for (issue 337) - its commands
    /// through its body.
    pub(crate) const COMPONENT_FACETS: &[TypeKey] = &[
        TypeKey::of::<dyn ExternalAgent>(),
        TypeKey::of::<dyn ModelProfileProvider>(),
        TypeKey::of::<dyn PerceiveInProcessor>(),
        TypeKey::of::<dyn ContextProvider>(),
        TypeKey::of::<dyn CommandProvider<dyn AgentCommand>>(),
    ];

    /// The one thread it takes part in (`one_thread`), whose branch of its transcript all its work
    /// reads and extends (issue 602): its remote agent keeps one conversation, so an external agent
    /// keeps to one thread.
    fn thread(&self) -> ThreadId {
        one_thread(&*self.body.runtime)
    }

    /// The actor of the external agent of `actor_runtime` (issue 516), built from its
    /// personality, in its channel.
    ///
    /// # Errors
    /// If its personality provides no `ExternalAgent` - or more than one -
    /// or its answers, as the component classifies them, may not be
    /// published in the channel; whatever its state store reports.
    pub(crate) async fn new(actor_runtime: Arc<dyn ActorRuntime>) -> Result<Self> {
        let channel = actor_runtime.channel_id();
        let channel_classification = actor_runtime.channel_classification();
        // Its context provider is, unless it configures one, not a turn's.
        let defaults = ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new(
                EXTERNAL_CONTEXT_KIND,
                EXTERNAL_CONTEXT_KIND,
            )],
        };
        // It resumes no answer: the remote agent's tasks are followed again
        // (`follow_open_tasks`), and it starts idle - it keeps no turn of its own in its state, and
        // never sleeps (issue 602).
        let resume = |_: &mut AgentChannelState| {};
        let (body, components) =
            AgentBody::build(Self::COMPONENT_FACETS, &defaults, actor_runtime, resume).await?;
        let remote = components.one::<dyn ExternalAgent>().await?;

        // Answers that may never enter the channel would each be dropped
        // there in silence: refused here instead, once - and once more with
        // every request, should the channel have been lowered since.
        let classification =
            remote.classification().unwrap_or_else(|| channel_classification.clone());
        // What it brings in itself - classified as its component declares,
        // else as the channel - has to enter the channel: asked here, and
        // before every exchange, as the channel may have been lowered since
        // (issue 212).
        if !body.runtime.own_work().may_publish(&classification, &channel_classification) {
            return Err(anyhow!(
                "the answers of external agent {} are classified {}, which may not be published in channel {} ({})",
                body.agent_id(), classification, channel, channel_classification
            ));
        }

        let thread = one_thread(&*body.runtime);
        let control =
            AgentControl::new(ExternalMachine::resuming(&*body.state.lock().await, thread));
        Ok(Self {
            // A change of a message it was given is told by a notice (issue 236).
            body: body.handing_over(tell),
            control,
            remote,
        })
    }

    /// The prompt parts its context provider assembles for `work`, served as `work_runtime`
    /// (issues 204, 214, 644), with the knowledge they hold.
    ///
    /// # Errors
    /// If its context provider cannot assemble them.
    async fn context(
        &self,
        state: &AgentChannelState,
        work: &Work,
        work_runtime: &dyn WorkRuntime,
    ) -> Result<(Vec<PromptPart>, Vec<KnowledgeRef>)> {
        let situation = self.body.situation(work, work_runtime, self.thread(), state);
        self.body.current_context(&situation, state).await
    }
}

/// The one thread an external agent takes part in (issue 602): it keeps to one, as its remote
/// agent keeps one conversation, as its kind is registered (`Threads::One`); its channel's line if,
/// gone, it takes part in none.
fn one_thread(runtime: &dyn ActorRuntime) -> ThreadId {
    runtime.threads().first().copied().unwrap_or_else(|| ThreadId::line(runtime.channel_id()))
}

/// Tells the remote agent of `change`, a modification or revocation the
/// transcript of `state` did not take (issue 236, handed over by `take_in`
/// where it came): of a message it was given - one the transcript holds on
/// a branch no head reaches, in the conversation the remote agent
/// keeps - by a notice (`notice`) appended to the transcript, to be given
/// with the next call as any message is; or, if a notice of the message
/// was not given yet, by modifying that one, so that it is told once, of
/// the message as it stands then. Nothing for a message never given or
/// taken back where it was given, or while the remote agent keeps no
/// conversation: then it is given everything anew. In its one thread (`one_thread`, issue 602).
///
/// What the remote agent was given of the message is read from the store
/// (`ActorRuntime::transcript_message`, issue 380): it lies on a branch no
/// head reaches any more, which the actor does not hold, and every branch
/// given is stored before the next change is taken in. A store that cannot
/// be read is logged, and nothing is told.
fn tell<'a>(
    runtime: &'a dyn ActorRuntime,
    state: &'a mut AgentChannelState,
    change: TranscriptEntry,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let Some(id) = change.changed().filter(|_| state.remote.conversation.is_some()) else {
            return;
        };
        match runtime.transcript_message(id).await {
            Ok(was) => give_notice(state, one_thread(runtime), change, was),
            Err(e) => warn!("External agent cannot read message {} as it was given, to tell of its change: {:#}", id, e),
        }
    })
}

/// Tells the remote agent of `state` in `thread` of `change` (`tell`), which
/// it was given the message of as `was` - `None`: never.
fn give_notice(
    state: &mut AgentChannelState,
    thread: ThreadId,
    change: TranscriptEntry,
    was: Option<Message>,
) {
    if state.remote.conversation.is_none() {
        return;
    }
    let (id, now, at) = match change {
        TranscriptEntry::Modified { message } => {
            (message.id, Some(message.clone()), message.timestamp)
        }
        TranscriptEntry::Revoked { message, at } => (message, None, at),
        _ => return,
    };
    let Some(was) = was.filter(|was| was.revoked.is_none()) else { return };
    let mut told = notice(&was, now.as_ref(), at);
    match state.transcript.messages(thread).into_iter().find(|m| m.notice_of == Some(id)) {
        Some(pending) => {
            told.id = pending.id;
            state.modify(told);
        }
        None => {
            state.transcript.push(thread, told);
        }
    }
}

/// How much of the message it tells of a notice names it by (issue 236).
const NOTICE_QUOTE: usize = 200;

/// The notice to the remote agent that the message it was given as `was`
/// reads as `now` from `at` on - `None`: was taken back then (issue 236). A
/// message of its own (`Message::notice_of`), in the name and role of the
/// message's sender, so that it is marked as every message is and names
/// nobody itself; it names the message by what it said, shortened, and is
/// classified as what it quotes and what it says together - without the
/// quote where the two have no audience in common. Worded so that it only
/// tells: the remote agent decides what to make of it, and a filter may
/// take an instruction to disregard something for an injection.
fn notice(was: &Message, now: Option<&Message>, at: DateTime<Utc>) -> Message {
    let said = was.content.as_deref().unwrap_or_default();
    let quoted = shortened(said, NOTICE_QUOTE, "…");
    let (content, classification) = match now {
        Some(now) => {
            let reads = now.content.as_deref().unwrap_or_default();
            match was.classification.join(&now.classification) {
                Some(both) => (
                    format!("[changed an earlier message \"{quoted}\"; it now reads:] {reads}"),
                    both,
                ),
                None => (
                    format!("[changed an earlier message; it now reads:] {reads}"),
                    now.classification.clone(),
                ),
            }
        }
        None => (
            format!("[took back an earlier message \"{quoted}\"; it no longer stands.]"),
            was.classification.clone(),
        ),
    };
    Message {
        id: MessageId::new(),
        timestamp: at,
        sender_id: was.sender_id,
        sender_name: was.sender_name.clone(),
        role: was.role,
        content: Some(content),
        notice_of: Some(was.id),
        ..Message::new(classification)
    }
}

#[async_trait]
impl Actor for ExternalAgentActor {
    fn id(&self) -> ActorId {
        self.body.id()
    }

    fn name(&self) -> Name {
        self.body.name()
    }

    fn describe(&self) -> ActorDescription {
        self.body.describe()
    }

    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |event| {
            matches!(
                event.event,
                ActorEvent::ResponseRequested { .. }
                    | ActorEvent::GivenToRead { .. }
                    | ActorEvent::CompleteMessageGenerated(_)
                    | ActorEvent::MessageModified(_)
                    | ActorEvent::MessageRevoked { .. }
                    | ActorEvent::MessageReclassified { .. }
                    | ActorEvent::RetryRequested { .. }
                    | ActorEvent::CommandRequested { .. }
                    | ActorEvent::ParticipantJoined { .. }
                    | ActorEvent::ParticipantLeft { .. }
            )
        }
    }

    fn components(&self) -> ComponentConfig {
        self.body.components()
    }

    fn commands(&self) -> Vec<OperationDescription> {
        self.body.commands()
    }

    async fn heard(&self) -> Option<Heard> {
        Some(self.body.state.lock().await.heard.clone())
    }

    fn turns(&self) -> Option<&dyn Turns> {
        Some(self)
    }

    /// Its machine (`ExternalMachine`, issue 667), driven by the shell (`shell::run`), which runs
    /// its effects here (`Effects`) and takes the signals its control holds (`AgentControl`) first.
    async fn run(&self, rx: Box<dyn EventReceiver>, output: Box<dyn EventSender>) -> Result<()> {
        let mut state = self
            .body
            .state
            .try_lock()
            .map_err(|_| anyhow!("ExternalAgentActor {} already running", self.id()))?;
        info!("ExternalAgentActor {} is starting", self.id());
        let stale = self.body.stale_threads(&state).await;
        let declared = self.remote.classification();
        let thread = self.thread();
        let mut machine =
            ExternalMachine::new(&self.body, declared, &self.control, &mut state, thread);
        let first = machine.start(&stale);
        shell::run(machine, first, self, &self.body, &self.control, rx, &*output).await;
        info!("ExternalAgentActor {} has finished", self.id());
        Ok(())
    }

    fn stop(&self) {
        info!("Stopping external agent {} {}: its channel stops", self.id(), self.name());
        // The answer under way is left to its remote task, and `run` ends.
        self.control.signal(Signal::Stop);
    }

    fn end(&self) {
        info!("Stopping external agent {} {}: it left the channel", self.id(), self.name());
        // The answer under way ends too, and so does `run`.
        self.control.signal(Signal::End);
    }
}

/// Its turns are answers of its remote side, which it follows: where it stands and the thread it
/// answers in are its own, and so is ending them; what runs within them is the remote side's.
impl Turns for ExternalAgentActor {
    fn state(&self) -> ActorState {
        self.control.standing()
    }

    /// Nothing: its machine takes no wakeup.
    fn wakeup(&self) {}

    /// Ends its answer under way and the open tasks that work between requests (issue 591), in
    /// `thread` or in every one.
    fn cancel(&self, thread: Option<ThreadId>) -> bool {
        info!("Cancelling external agent {} {}", self.id(), self.name());
        self.control.signal(Signal::Cancel(thread))
    }

    /// None interrupted: the tool calls of its answer are its remote side's.
    fn interrupt_tool_call(&self, _turn: TurnId, _call: &str, _by: String) -> bool {
        false
    }

    /// None: its answers are its remote side's, which keeps no turn here to be ended by its id.
    fn turn_under_way(&self, _thread: ThreadId) -> Option<TurnId> {
        None
    }

    fn answering_in(&self) -> Option<ThreadId> {
        self.control.answering_in()
    }

    /// None given up: it cannot answer anew - its answer is its remote side's.
    fn retry_turn(&self, _turn: TurnId) -> bool {
        false
    }
}

/// The actor runs its machine's effects: what reaches its remote agent, its context provider and
/// its commands.
impl<'m> Effects<ExternalMachine<'m>> for ExternalAgentActor {
    fn run<'a>(
        &'a self,
        effect: Effect,
        aborted: Aborted,
        _: &'a dyn EventSender,
    ) -> BoxStream<'a, Brought> {
        match effect {
            Effect::Gather { state, work, work_runtime } => {
                let gathered = async move {
                    tokio::select! {
                        biased;
                        _ = aborted.broken_off() => Brought::Interrupted,
                        gathered = self.context(&state, &work, &*work_runtime) => {
                            Brought::Gathered(gathered)
                        }
                    }
                };
                stream::once(gathered).boxed()
            }
            Effect::Send { work_runtime, conversation, outbound } => {
                let secrets = work_runtime.secrets();
                let sent = async move {
                    self.remote.send(secrets, conversation.as_ref(), *outbound).await
                };
                streamed(sent, aborted)
            }
            Effect::Follow { work_runtime, task } => {
                let secrets = work_runtime.secrets();
                let resumed = async move { self.remote.resume(secrets, &task).await };
                streamed(resumed, aborted)
            }
            Effect::Cancel { work_runtime, task } => {
                let cancelled = async move {
                    // Not broken off: kept until it ends.
                    let _kept = aborted;
                    let secrets = work_runtime.secrets();
                    if let Err(e) = self.remote.cancel(secrets, &task).await {
                        warn!("External agent {} cannot cancel its task: {:#}", self.id(), e);
                    }
                    Brought::Cancelled
                };
                stream::once(cancelled).boxed()
            }
            Effect::Command { request, mut state } => {
                let carried_out = async move {
                    // Not broken off: kept until it ends.
                    let _kept = aborted;
                    Brought::CommandDone(self.body.execute_command(&mut state, &request).await)
                };
                stream::once(carried_out).boxed()
            }
        }
    }
}

/// What the remote agent sends once `call` reached it: `Reached`, then each event, then `Ended` -
/// or `Failed`, if the call failed. Broken off as `aborted` tells, once the call reached it, it
/// brings `Interrupted`, its last.
fn streamed<'a>(
    call: impl Future<Output = ExternalAgentResult<ExternalStream>> + Send + 'a,
    aborted: Aborted,
) -> BoxStream<'a, Brought> {
    let broken_off = Box::pin(aborted.broken_off());
    let reached = async move {
        match call.await {
            Err(e) => (Brought::Failed(e), None),
            Ok(stream) => (Brought::Reached, Some((stream, broken_off))),
        }
    };
    stream::once(reached)
        .flat_map(|(first, rest)| {
            let rest = stream::unfold(rest, |rest| async move {
                let (mut stream, mut broken_off) = rest?;
                tokio::select! {
                    biased;
                    _ = &mut broken_off => Some((Brought::Interrupted, None)),
                    next = stream.next() => match next {
                        Some(event) => Some((Brought::Event(event), Some((stream, broken_off)))),
                        None => Some((Brought::Ended, None)),
                    },
                }
            });
            stream::once(async move { first }).chain(rest)
        })
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageRole;
    use caelumora_domain::user::UserId;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::transcript::{TranscriptStore, Transcripts};
    use caelumora_store::StateStore;

    fn said(sender: ActorId, name: &str, text: &str) -> Message {
        Message {
            content: Some(text.to_string()),
            sender_id: sender,
            sender_name: name.to_string(),
            ..make_message(MessageId::new())
        }
    }

    /// Tells of `change` as `tell` does, reading what the remote agent was
    /// given of the message from `store`, which `state` is put into first,
    /// as the actor stores it before it takes a change in.
    async fn tell_from(
        store: &Arc<MemoryStore>,
        state: &mut AgentChannelState,
        change: TranscriptEntry,
    ) {
        let agent = AgentId::default();
        let channel = ChannelId::default();
        let states: &dyn StateStore = &**store;
        states.put((agent, channel), state).await.expect("put");
        state.keep_window();
        let transcripts = Transcripts::over(Arc::<MemoryStore>::clone(store));
        let was = match change.changed() {
            Some(id) => transcripts.message(agent, channel, id).await.expect("read"),
            None => None,
        };
        give_notice(state, ThreadId::default(), change, was);
    }

    #[tokio::test]
    async fn a_change_of_a_message_given_is_told_by_a_notice_once_until_it_is_given() {
        use caelumora_domain::external_agent::ConversationId;
        let alice = ActorId::User(UserId::new());
        let (first, second) = (said(alice, "alice", "first"), said(alice, "alice", "second"));
        let at = Utc::now();
        let modified = |text: &str| TranscriptEntry::Modified {
            message: Message { content: Some(text.to_string()), timestamp: at, ..first.clone() },
        };
        let told = |state: &AgentChannelState| {
            state
                .transcript
                .messages(ThreadId::default())
                .into_iter()
                .map(|m| (m.notice_of, m.content.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        let store = Arc::new(MemoryStore::new());
        let mut state = AgentChannelState::default();
        state.transcript.extend(ThreadId::default(), vec![first.clone(), second.clone()]);
        state.transcript.start_anew(ThreadId::default());

        tell_from(&store, &mut state, modified("first, corrected")).await;
        assert!(
            state.transcript.messages(ThreadId::default()).is_empty(),
            "no conversation that holds it: nothing to tell"
        );

        state.remote.conversation = Some(ConversationId("c-1".to_string()));
        for change in [
            modified("first, corrected"),
            TranscriptEntry::Revoked { message: second.id, at },
            modified("first, corrected again"),
            TranscriptEntry::Revoked { message: MessageId::new(), at },
        ] {
            tell_from(&store, &mut state, change).await;
        }
        assert_eq!(
            told(&state),
            [
                (
                    Some(first.id),
                    "[changed an earlier message \"first\"; it now reads:] first, corrected again"
                        .to_string()
                ),
                (
                    Some(second.id),
                    "[took back an earlier message \"second\"; it no longer stands.]".to_string()
                ),
            ],
            "each once, where it was first told, as it stands; nothing of what it never held"
        );
        let notice = &state.transcript.messages(ThreadId::default())[0];
        assert_ne!(notice.id, first.id, "an id of its own");
        assert_eq!(
            (notice.sender_id, notice.role, notice.sender_name.as_str()),
            (alice, MessageRole::User, "alice"),
            "in the name of the message's sender"
        );

        state.transcript.start_anew(ThreadId::default());
        tell_from(&store, &mut state, modified("once more")).await;
        assert_eq!(
            told(&state),
            [(
                Some(first.id),
                "[changed an earlier message \"first\"; it now reads:] once more".to_string()
            )],
            "after a call, a notice of its own, naming it as it was first given"
        );

        let mut revoked = AgentChannelState::default();
        revoked.remote.conversation = Some(ConversationId("c-1".to_string()));
        revoked.transcript.push(ThreadId::default(), first.clone());
        revoked.record_change(TranscriptEntry::Revoked { message: first.id, at });
        revoked.transcript.start_anew(ThreadId::default());
        tell_from(&Arc::new(MemoryStore::new()), &mut revoked, modified("again")).await;
        assert!(
            revoked.transcript.messages(ThreadId::default()).is_empty(),
            "taken back where it was given"
        );
    }

    #[test]
    fn a_notice_names_the_message_by_what_it_said_shortened_and_is_classified_as_both() {
        use caelumora_domain::confidentiality::{Compartment, Confidentiality};
        let alice = ActorId::User(UserId::new());
        let at = Utc::now();
        let long = said(alice, "alice", &"ä".repeat(NOTICE_QUOTE + 1));
        let told = notice(&long, None, at).content.unwrap_or_default();
        assert!(told.contains(&format!("\"{}…\"", "ä".repeat(NOTICE_QUOTE))), "{told}");

        let hello = said(alice, "alice", "hello");
        let confidential = Classification::general(Confidentiality::Confidential);
        let raised = Message { classification: confidential.clone(), ..hello.clone() };
        assert_eq!(
            notice(&hello, Some(&raised), at).classification,
            confidential,
            "what it says and what it quotes"
        );
        let of = |compartment: &str| {
            Classification::new(Confidentiality::Internal, [Compartment::new(compartment)])
                .expect("a classification")
        };
        let was = Message { classification: of("hr"), ..hello.clone() };
        let now = Message { classification: of("sales"), ..hello };
        let apart = notice(&was, Some(&now), at);
        assert_eq!(
            (apart.content.as_deref(), apart.classification),
            (Some("[changed an earlier message; it now reads:] hello"), of("sales")),
            "no audience in common: without the quote"
        );
    }
}
