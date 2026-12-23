//! What the tests of every kind of agent share, behind the feature `test-support` as the kernel's
//! `testing` is.
//!
//! It holds the world of the security suite (`caelumora_kernel::testing::World`) with the agents'
//! body (`world`), a turn's work to read a situation of (`TurnWork`), the detached runtimes, the
//! prompt catalogue with the body's texts, what tests do with an agent's part of a channel, a model
//! of a variant of its own (`Gemma`) to build prompt parts beside (`assert_positions`), and what
//! the tests of an agent in a running channel wait for and give it (`shown_by`,
//! `register_no_secrets`).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use crate::agent_channel::AgentChannel;
use crate::library::AgentBodyLibrary;
use crate::message::{MessageProcessor, PerceiveInProcessor, ProcessingError};
use crate::prompt::{ContextError, PositionParams, Prompt};
use crate::prompt::{PromptPosition, PromptProvider};
use crate::situation::Situation;
use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::component::{ComponentError, ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
#[cfg(test)]
use caelumora_api::library::Library;
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider, ModelResult};
use caelumora_api::runtime::ActorRuntime;
#[cfg(test)]
use caelumora_api::runtime::WorkRuntime;
use caelumora_domain::actor::{ActorEvent, Envelope, Rejection};
use caelumora_domain::actor::{ActorId, EventContext};
use caelumora_domain::agent::{AgentChannelState, AgentId};
use caelumora_domain::channel::testing::bare_channel;
use caelumora_domain::channel::{Channel, ChannelId, ThreadId};
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::ModelProfile;
use caelumora_domain::message::Message;
use caelumora_domain::message::MessageEvent;
use caelumora_domain::operation::OperationDescription;
#[cfg(test)]
use caelumora_domain::prompt_catalogue::PromptTexts;
use caelumora_domain::prompt_catalogue::PromptVariant;
use caelumora_domain::prompt_catalogue::{PromptCatalogue, KERNEL, KERNEL_PROMPTS};
use caelumora_domain::session::testing::bare_session;
use caelumora_domain::session::SessionId;
use caelumora_domain::turn::TurnState;
use caelumora_domain::user::UserId;
use caelumora_domain::work::{TurnId, Work};
use caelumora_kernel::component::testing::built_from;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::kernel::{AgentRuntime, ParticipantRuntime};
use caelumora_kernel::session::channel::{ChannelLoop, STOP_GRACE};
use caelumora_kernel::session::testing::detached_participant_in;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::shown;
use caelumora_kernel::testing::{participant_runtime_in, TestKernel};
#[cfg(test)]
use caelumora_kernel::testing::{Script, ScriptedAgents, World};
use futures::stream::{self, BoxStream};
use futures::StreamExt;
use serde_json::Value;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast::Receiver;
use tokio::task::JoinHandle;
use tokio::time;

/// The world with what every agent is given (`AgentBodyLibrary`) and the kernel's stand-ins for
/// both kinds of agent, whose agents answer nothing (`Script::Hangs`).
#[cfg(test)]
pub(crate) async fn world() -> World {
    let libraries: Vec<Arc<dyn Library>> =
        vec![Arc::new(AgentBodyLibrary), Arc::new(ScriptedAgents(Script::Hangs))];
    World::with(Vec::new(), libraries, |_| Ok(())).await
}

/// A turn of `agent`, of `owner`, in the first channel of `session`, begun in `agent_channel` on
/// the owner's word, read as its work alone (`TurnWork`).
#[cfg(test)]
pub(crate) fn turn_work(
    session: &Arc<SessionLoop>,
    agent: AgentId,
    owner: UserId,
    agent_channel: &mut AgentChannel,
) -> TurnWork {
    let (line, runtime) = begin_owners_turn(session, agent, owner, agent_channel);
    TurnWork::of(agent_channel, line, runtime).expect("a turn was begun")
}

/// Begins a turn of `agent`, of `owner`, in the first channel of `session` on `agent_channel`, on
/// the owner's word, with the rights the kernel builds for the agent: its thread and the runtime
/// of the agent's actor.
pub fn begin_owners_turn(
    session: &Arc<SessionLoop>,
    agent: AgentId,
    owner: UserId,
    agent_channel: &mut AgentChannel,
) -> (ThreadId, Arc<dyn ActorRuntime>) {
    let channel = &session.channels()[0];
    let line = ThreadId::line(channel.id());
    agent_channel.begin_turn(
        line,
        Work::new(
            EventContext::new(session.id(), channel.id(), ActorId::User(owner), String::new()),
            None,
            channel.classification(),
            Default::default(),
        ),
    );
    (line, agent_runtime(participant_runtime_in(channel, ActorId::Agent(agent))))
}

/// The work of a turn under way on an agent's state in its channel, as the kernel serves it to the
/// agent: what a test reads the situation of, for what a component every agent has gives in it,
/// without the turn's own handle.
#[cfg(test)]
pub(crate) struct TurnWork {
    work: Work,
    thread: ThreadId,
    state: AgentChannelState,
    work_runtime: Arc<dyn WorkRuntime>,
    runtime: Arc<dyn ActorRuntime>,
}

#[cfg(test)]
impl TurnWork {
    /// The work of the turn under way in `thread` of `agent_channel`, of the agent of `runtime`;
    /// `None` between turns there.
    pub fn of(
        agent_channel: &AgentChannel,
        thread: ThreadId,
        runtime: Arc<dyn ActorRuntime>,
    ) -> Option<Self> {
        let state = agent_channel.state().clone();
        let work = state.turn(thread)?.work.clone();
        let work_runtime = runtime.work(&work);
        Some(Self { work, thread, state, work_runtime, runtime })
    }

    /// The work of a turn begun on `agent_channel` with a default context, as `under_way`.
    pub fn begun(agent_id: AgentId, agent_channel: &mut AgentChannel) -> Self {
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        Self::under_way(agent_id, agent_channel)
    }

    /// The work of the turn a test began on `agent_channel`, in `ThreadId::default()`, of the
    /// agent `agent_id` called "agent" in a channel of no running session
    /// (`detached_actor_runtime`).
    ///
    /// # Panics
    /// If no turn is under way.
    pub fn under_way(agent_id: AgentId, agent_channel: &AgentChannel) -> Self {
        Self::of(agent_channel, ThreadId::default(), detached_actor_runtime(agent_id))
            .expect("a turn is under way")
    }

    /// Its situation, as the agent's components read it.
    pub fn situation(&self) -> Situation<'_> {
        let (work, state) = (&self.work, &self.state);
        Situation::in_state(work, &*self.work_runtime, self.thread, state, &*self.runtime)
    }
}

/// The runtime of the agent `agent` in a channel of no running session, never attached, with a
/// state of its own (`agent_runtime`): of the participant `detached_participant` makes.
pub fn detached_actor_runtime(agent: AgentId) -> Arc<dyn ActorRuntime> {
    agent_runtime(detached_participant(agent))
}

/// The runtime of the participant `agent` in a channel of no running session, never attached, as
/// the kernel's (`caelumora_kernel::session::testing`), with what every agent is given
/// (`AgentBodyLibrary`), and so its texts: of `detached_participant_of`.
pub(crate) fn detached_participant(agent: AgentId) -> ParticipantRuntime {
    let kernel =
        TestKernel { libraries: vec![Arc::new(AgentBodyLibrary)], ..Default::default() }.build();
    detached_participant_of(kernel, agent)
}

/// The runtime of the participant `agent` in a channel of no running session of `kernel`, never
/// attached, as the kernel's (`caelumora_kernel::session::testing`). The channel is, on purpose,
/// the one a default `EventContext` names - unlike a channel the tests record a history for, whose
/// line a default context never names -, so that its line is the thread a test of a default work
/// fills (`ThreadId::default()`), the thread its agent takes part in (`ActorRuntime::threads`).
pub fn detached_participant_of(kernel: Arc<Kernel>, agent: AgentId) -> ParticipantRuntime {
    let session = bare_session(SessionId::new());
    let channel = Channel { id: ChannelId::default(), ..bare_channel(session.id) };
    detached_participant_in(kernel, session, channel, ActorId::Agent(agent))
}

/// The runtime of the agent `runtime` is made for, as `AgentRuntime::in_test` makes it.
pub fn agent_runtime(runtime: ParticipantRuntime) -> Arc<dyn ActorRuntime> {
    Arc::new(AgentRuntime::in_test(runtime))
}

/// A piece of work for `initiator`, read from its channel at `classification`: what a test binds
/// an agent's runtime to (`ActorRuntime::work`) where it acts in a work's name without a turn.
pub fn work_for(initiator: ActorId, classification: Classification) -> Work {
    let event_context = EventContext { initiator_id: initiator, ..EventContext::default() };
    Work { event_context, classification, ..Work::default() }
}

/// The prompt catalogue with the kernel's texts and the body's, as the kernel and
/// `AgentBodyLibrary` add them - for what resolves a context in a test.
#[cfg(test)]
pub(crate) fn catalogue() -> Arc<PromptCatalogue> {
    catalogue_of(&[])
}

/// Its texts as a model of the default variant is given them - for a
/// provider a test makes itself.
#[cfg(test)]
pub(crate) fn prompts() -> PromptTexts {
    PromptTexts::new(catalogue(), None)
}

/// The prompt catalogue with the kernel's texts, the body's and `more`, each its namespace and its
/// texts, as the kernel and the libraries add them.
pub fn catalogue_of(more: &[(&str, &str)]) -> Arc<PromptCatalogue> {
    let mut catalogue = PromptCatalogue::new();
    // The texts are compiled in; that they can be read is what this tests too.
    let body = [(KERNEL, KERNEL_PROMPTS), (crate::NAMESPACE, crate::PROMPTS)];
    for (namespace, texts) in body.iter().chain(more) {
        catalogue
            .add(namespace, texts)
            .unwrap_or_else(|e| panic!("the texts of '{namespace}' cannot be read: {e}"));
    }
    Arc::new(catalogue)
}

/// What tests do with an agent's part of a channel, under names of their own.
impl AgentChannel {
    /// Takes in `heard` as heard and perceived alike (`AgentChannel::perceive`), the last of it
    /// where the agent stands: a transcript for a turn to work on. Nothing heard, nothing changes,
    /// as for the intake.
    pub fn record_heard(&mut self, thread: ThreadId, heard: Vec<Message>) {
        let Some(last) = heard.last().map(|message| message.id) else { return };
        self.perceive(thread, last, heard);
    }

    /// Begins a turn in `thread` that does `work` (`AgentChannel::begin_turn`): a turn for a
    /// component to work in. Returns its id.
    pub fn record_turn_begun(&mut self, thread: ThreadId, work: Work) -> TurnId {
        self.begin_turn(thread, work)
    }

    /// Records `message` as said in `thread` (`AgentChannel::said`), without telling the channel:
    /// a transcript for a component to work on.
    pub fn record_said(&mut self, thread: ThreadId, message: Message) -> Message {
        self.said(thread, message)
    }

    /// Takes the turn under way in `thread` over (`AgentChannel::finish_turn`), and returns it.
    pub fn record_turn_finished(&mut self, thread: ThreadId) -> Option<TurnState> {
        self.finish_turn(thread)
    }

    /// Sets up on its state what no rule records - a stored window, an end of a turn alone, what
    /// its calls used -: as if its state had been loaded changed by `change`, with nothing to
    /// tell.
    pub fn reload_with(&mut self, change: impl FnOnce(&mut AgentChannelState)) {
        let mut state = self.state().clone();
        change(&mut state);
        *self = Self::new(state);
    }
}

/// A model whose profile names the variant `gemma4`, never asked.
#[derive(Debug)]
pub struct Gemma;

#[async_trait]
impl LanguageModelClient for Gemma {
    async fn chat_completion(
        &self,
        _: ActorId,
        _: &[Message],
        _: &[OperationDescription],
    ) -> BoxStream<'static, ModelResult<MessageEvent>> {
        stream::empty().boxed()
    }
}

impl ModelProfileProvider for Gemma {
    fn profile(&self) -> ModelProfile {
        ModelProfile {
            prompt_texts: Some(PromptVariant::new("gemma4").unwrap()),
            ..ModelProfile::default()
        }
    }
}

/// Registers with `registry` the model `Gemma` as the component kind `gemma`.
///
/// # Errors
/// `RegisteredTwice` if `gemma` is registered already.
pub fn with_gemma(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("gemma")
            .provides::<dyn LanguageModelClient>()
            .provides::<dyn ModelProfileProvider>(),
        |_, _| {
            let model = Arc::new(Gemma);
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn LanguageModelClient>(Arc::<Gemma>::clone(&model));
            facets.insert::<dyn ModelProfileProvider>(model);
            Ok(facets)
        },
    )
}

/// Asserts that each of `kinds`, built by `kernel` beside a model of the kind `gemma`
/// (`with_gemma`), takes its position from its params: its default where they name none, the one
/// they name, and none for a position there is not.
///
/// # Panics
/// If one of them does not.
pub async fn assert_positions(kernel: &Kernel, kinds: &[(&str, PromptPosition)]) {
    let positioned = |kind: &str, params: Value| ComponentConfig {
        component_nodes: vec![
            ComponentDescriptor::new("model", "gemma"),
            ComponentDescriptor { params, ..ComponentDescriptor::new("part", kind) },
        ],
    };
    let position = async |kind: &str, params: Value| {
        let part = built_from::<dyn PromptProvider>(kernel, &positioned(kind, params)).await?;
        Ok::<_, ComponentError>(part.position())
    };
    for &(kind, default) in kinds {
        assert_eq!(position(kind, Value::Null).await.unwrap(), default, "{kind}: its default");
        let end = serde_json::json!({ "position": "end" });
        assert_eq!(
            position(kind, end).await.unwrap(),
            PromptPosition::End,
            "{kind}: as configured"
        );
        let middle = serde_json::json!({ "position": "middle" });
        assert!(position(kind, middle).await.is_err(), "{kind}: no position");
    }
}

/// That the request of `user` to answer the turn `turn` of `agent` again is rejected by the
/// channel as it admits it, and they are told (`EventRejected`, issue 567): no turn of `agent`'s
/// it can answer again.
pub async fn retry_of_turn_rejected(
    channel: &ChannelLoop,
    user: UserId,
    agent: AgentId,
    turn: TurnId,
) {
    let actor = channel.user_actor(user).expect("they take part");
    let mut theirs = actor.watch();
    actor.request_retry_of_turn(ActorId::Agent(agent), turn).await.expect("on its way");
    let ActorEvent::EventRejected { rejected, reason, .. } =
        shown(&mut theirs, "EventRejected").await
    else {
        unreachable!()
    };
    assert_eq!((rejected.as_str(), reason), ("RetryRequested", Rejection::Invalid));
}

/// What the channel shows next of `wanted`'s kind from `agent`.
pub async fn shown_by(events: &mut Receiver<Envelope>, agent: AgentId, wanted: &str) -> ActorEvent {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id == ActorId::Agent(agent)
                && envelope.event.kind() == wanted
            {
                break envelope.event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the agent sends {wanted}"))
}

/// Stops the actors of `channel` (issue 377) and then the channel, as its session's stop does: they
/// end their tasks by themselves, within the grace, and its task, which runs until then, is aborted
/// (issue 593).
pub async fn stop_and_wait(channel: &ChannelLoop, running: JoinHandle<Result<Infallible>>) {
    let stopping = Instant::now();
    channel.stop_all_actors().await;
    assert!(stopping.elapsed() < STOP_GRACE, "the actors ended by themselves");
    assert!(!running.is_finished(), "the channel ran on, without an error");
    running.abort();
    assert!(running.await.is_err_and(|e| e.is_cancelled()), "until it was aborted");
}

/// The channel of `stopped` built again from the stores and running, with
/// what it takes in from then on: as when its session runs again.
pub async fn run_again(
    stopped: &ChannelLoop,
) -> (Arc<ChannelLoop>, Receiver<Envelope>, JoinHandle<Result<Infallible>>) {
    let restarted = stopped.restarted().await.unwrap();
    let events = restarted.observe();
    let running = tokio::spawn({
        let restarted = Arc::clone(&restarted);
        async move { restarted.run().await }
    });
    (restarted, events, running)
}

/// Why the agent `agent` gave its next turn up, as its `TurnGivenUp`
/// says: what its users are told of a failure, else the cause - with
/// the channel, if it was lowered.
pub async fn turn_given_up(events: &mut Receiver<Envelope>, agent: AgentId) -> String {
    use caelumora_domain::turn::GivenUpReason;
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            if let ActorEvent::TurnGivenUp { reason, .. } = envelope.event {
                let cause = reason.cause();
                break match reason {
                    GivenUpReason::Failed { message } => message,
                    GivenUpReason::Lowered { channel } => format!("{cause} to {channel}"),
                    GivenUpReason::Left
                    | GivenUpReason::Retried
                    | GivenUpReason::CallLimit { .. } => cause.to_string(),
                };
            }
        }
    })
    .await
    .expect("the turn is given up")
}

/// Lets nothing through that mentions a secret.
#[derive(Debug)]
struct NoSecrets;

#[async_trait]
impl MessageProcessor for NoSecrets {
    async fn process_messages(&self, input: Vec<Message>) -> Result<Vec<Message>, ProcessingError> {
        Ok(input
            .into_iter()
            .filter(|m| !m.content.as_deref().unwrap_or_default().contains("secret"))
            .collect())
    }
}

impl PerceiveInProcessor for NoSecrets {}

/// A prompt part that holds something only the first time it is asked - for the first call of an
/// external agent `external_channel` builds, the first turn of an agent run here -, at `position`,
/// and its withdrawal (issue 537).
#[derive(Debug)]
struct FirstOnly {
    position: PromptPosition,
    asked: AtomicBool,
}

/// Registers `FirstOnly` as the kind `test_first_only`, at the position its
/// parameters name, else at the start.
pub fn register_first_only(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_first_only")
            .params::<PositionParams>()
            .provides::<dyn PromptProvider>(),
        |descriptor, _context| {
            let position = PositionParams::position_of(&descriptor.params, PromptPosition::Start)?;
            let mut facets = ComponentFacets::empty();
            let first_only = FirstOnly { position, asked: AtomicBool::new(false) };
            facets.insert::<dyn PromptProvider>(Arc::new(first_only));
            Ok(facets)
        },
    )
}

#[async_trait]
impl PromptProvider for FirstOnly {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, _: &Situation<'_>) -> Result<Prompt, ContextError> {
        let first = !self.asked.swap(true, Ordering::Relaxed);
        Ok(Prompt::from(if first { "[Rules]\nBe brief.".to_string() } else { String::new() }))
    }

    fn withdrawn(&self) -> Result<Option<String>, ContextError> {
        Ok(Some("[Rules]\nNo longer.".to_string()))
    }
}

/// Registers `NoSecrets` as the kind `test_no_secrets`.
pub fn register_no_secrets(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_no_secrets").provides::<dyn PerceiveInProcessor>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn PerceiveInProcessor>(Arc::new(NoSecrets));
            Ok(facets)
        },
    )
}
