//! The world of the tests of the agents' logic (issue 370): the world of the security suite
//! (`caelumora_kernel::testing::World`) with the agents' libraries and the models of a test, and
//! what those tests share - a turn to work in, the models, a call an agent makes in a workspace.
//! Behind the feature `test-support`, as the kernel's `testing` is.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use crate::activity::{self, ActivityProvider};
use crate::agent_channel::AgentChannel;
use crate::library::body::AgentBodyLibrary;
use crate::library::internal::{self, InternalAgentLibrary};
use crate::prompt;
#[cfg(test)]
use crate::situation::Situation;
use crate::telling::Telling;
use crate::tool::{Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult};
use crate::turn::{TurnChanges, TurnUnderWay};
use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::library::{Library, LibraryBuilder};
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider, ModelResult};
use caelumora_api::runtime::ActorRuntime;
#[cfg(test)]
use caelumora_api::runtime::WorkRuntime;
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope, EventContext};
use caelumora_domain::agent::{AgentChannelState, AgentId, BranchReplacement, Personality};
use caelumora_domain::approval::ApprovalStrategy;
use caelumora_domain::channel::testing::bare_channel;
use caelumora_domain::channel::{Channel, ChannelId, ThreadId};
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::context::{KnowledgeRef, ModelProfile, PromptPart};
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageEvent, MessageId, MessageRole};
use caelumora_domain::operation::{Invoker, OperationDescription};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptTexts, KERNEL, KERNEL_PROMPTS};
use caelumora_domain::question::GivenAnswers;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::Grant;
use caelumora_domain::session::testing::bare_session;
use caelumora_domain::session::SessionId;
use caelumora_domain::testing::eventually;
use caelumora_domain::tool::testing::make_tool_call;
use caelumora_domain::tool::{ToolCall, ToolCallResult};
use caelumora_domain::turn::{GivenUpReason, StagedChange, TurnState};
use caelumora_domain::user::UserId;
use caelumora_domain::work::{TurnId, Work};
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::kernel::{AgentRuntime, ParticipantRuntime};
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::session::testing::detached_participant_in;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::TestKernel;
use caelumora_kernel::testing::{
    participant_runtime_in, test_registry as runtime_registry, with_unasked_language_model, Checks,
    World,
};
use caelumora_kernel::workspace::testing::WithWorkspace;
use caelumora_kernel::workspace::WorkspaceSpec;
use futures::stream;
use futures::stream::BoxStream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::timeout;

/// The world with the agents whose model runs here (`InternalAgents`) and nothing else.
pub async fn world() -> World {
    World::with(Vec::new(), vec![Arc::new(InternalAgents)], |_| Ok(())).await
}

/// A turn of `agent`, of `owner`, in the first channel of `session`,
/// begun in `agent_channel` - for what a component does in a turn.
pub fn turn<'a>(
    session: &Arc<SessionLoop>,
    agent: AgentId,
    owner: UserId,
    agent_channel: &'a mut AgentChannel,
) -> TurnUnderWay<'a> {
    let (line, runtime) = begin_owners_turn(session, agent, owner, agent_channel);
    TurnUnderWay::of(agent_channel, line, runtime).expect("a turn was begun")
}

/// The same turn as `turn`, read as its work alone (`TurnWork`).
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

/// Begins the turn of `turn` on `agent_channel`, on the owner's word, with the rights the kernel
/// builds for the agent: its thread and the runtime of the agent's actor.
fn begin_owners_turn(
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

/// What `provider` offers in a turn that reaches no channel (issue 290) -
/// for a provider whose offer does not depend on the place -, as the tools are described.
pub async fn offered_anywhere(
    provider: &dyn ToolProvider,
) -> Result<Vec<OperationDescription>, String> {
    let mut agent_channel = AgentChannel::default();
    agent_channel.begin_turn(
        ThreadId::default(),
        Work::new(Default::default(), None, Default::default(), Default::default()),
    );
    let Some(turn) = TurnUnderWay::of(
        &mut agent_channel,
        ThreadId::default(),
        detached_actor_runtime(AgentId::new()),
    ) else {
        return Err("no turn was begun".to_string());
    };
    let offered = provider.offered(&turn.situation()).await?;
    Ok(offered.iter().map(|tool| tool.description().clone()).collect())
}

/// What the tool `name` of `provider` gives for a call with `params`, in a turn that reaches no
/// channel, as `offered_anywhere` offers it: for a test of what a tool answers whatever the place,
/// such as a remote one's.
///
/// # Panics
/// If `provider` has no tool of that name.
pub async fn executed_anywhere(
    provider: &dyn ToolProvider,
    name: &str,
    params: Value,
) -> ToolResult<ToolOutput> {
    let mut agent_channel = AgentChannel::default();
    agent_channel.begin_turn(
        ThreadId::default(),
        Work::new(Default::default(), None, Default::default(), Default::default()),
    );
    let runtime = detached_actor_runtime(AgentId::new());
    let turn = TurnUnderWay::of(&mut agent_channel, ThreadId::default(), runtime)
        .expect("a turn was begun");
    tool_named(provider, name).execute(&Invocation::by_model(&params), &turn.view()).await
}

/// The tools `provider` has now, as they are described: for a test of what a component gives.
pub fn described_tools(provider: &dyn ToolProvider) -> Vec<OperationDescription> {
    provider.tools().iter().map(|tool| tool.description().clone()).collect()
}

/// The tool named `name` among the tools `provider` has now, as a call finds it (issue 584): for
/// a test that runs, asks or describes one tool of a component.
///
/// # Panics
/// If `provider` has no tool of that name.
pub fn tool_named(provider: &dyn ToolProvider, name: &str) -> Arc<dyn Tool> {
    provider
        .tools()
        .into_iter()
        .find(|tool| tool.description().is_tool_named(name))
        .unwrap_or_else(|| panic!("no tool '{name}'"))
}

/// What is asked in `world` when the agent of `owner`, with a component of `kind`,
/// asked by bob, makes the call its model makes - the kind "once",
/// registered with the world (`register_scripted`, `calling`) - in the
/// session's workspace, where the files `present` lie already - until
/// `done` says the call arrived, given where the storages keep their
/// files (`files`) and where the workspace's lie.
pub async fn asked_for_a_call(
    world: &World,
    kind: &str,
    present: &[&str],
    done: impl Fn(&Path, &Path) -> bool,
    owner: UserId,
) -> Checks {
    let mut working = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", ONCE_MODEL_KIND),
                ComponentDescriptor {
                    params: json!({ "requires_approval": false }),
                    ..ComponentDescriptor::new("workspace", kind)
                },
            ],
        },
        ..world.personality("working", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut working)
        .await
        .unwrap();
    let helper = world.agent("helper", owner, &working).await;
    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[helper], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let main = Arc::clone(&session.channels()[0]);

    let place = world.files.path().join("shell").join(docs.id.to_string());
    for file in present {
        fs::create_dir_all(place.join(file).parent().unwrap()).unwrap();
        fs::write(place.join(file), "present").unwrap();
    }
    let (_, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .unwrap()
                .send_message(None, Some("@helper do it".to_string()), None, Vec::new())
                .await
                .expect("sent");
            eventually(Duration::from_secs(5), "the call reached the workspace", async || {
                done(world.files.path(), &place).then_some(())
            })
            .await;
        })
        .await;
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
    asked
}

/// The runtime of the agent `agent` in a channel of no running session, never attached, with a
/// state of its own (`agent_runtime`): of the participant `detached_participant` makes.
pub fn detached_actor_runtime(agent: AgentId) -> Arc<dyn ActorRuntime> {
    agent_runtime(detached_participant(agent))
}

/// The runtime of the participant `agent` in a channel of no running session, never attached, as
/// the kernel's (`caelumora_kernel::session::testing`), with the agents whose model runs here
/// (`InternalAgents`), and so their texts. The channel is, on purpose, the one a default
/// `EventContext` names - unlike a channel the tests record a history for, whose line a default
/// context never names -, so that its line is the thread a test of a default work fills
/// (`ThreadId::default()`), the thread its agent takes part in (`ActorRuntime::threads`).
pub fn detached_participant(agent: AgentId) -> ParticipantRuntime {
    let session = bare_session(SessionId::new());
    let channel = Channel { id: ChannelId::default(), ..bare_channel(session.id) };
    detached_participant_in(
        TestKernel { libraries: vec![Arc::new(InternalAgents)], ..Default::default() }.build(),
        session,
        channel,
        ActorId::Agent(agent),
    )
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

/// The prompt catalogue with the kernel's texts and the agents', as the kernel and `InternalAgents`
/// add them - for what resolves a context in a test.
pub fn catalogue() -> Arc<PromptCatalogue> {
    catalogue_of(&[])
}

/// Its texts as a model of the default variant is given them - for a
/// provider a test makes itself.
pub fn prompts() -> PromptTexts {
    PromptTexts::new(catalogue(), None)
}

/// The prompt catalogue with the kernel's texts, the agents' and a library's `texts` under
/// `namespace`, as the kernel and the libraries add them - for what a library's test makes itself.
pub fn catalogue_with(namespace: &str, texts: &str) -> Arc<PromptCatalogue> {
    catalogue_of(&[(namespace, texts)])
}

/// The prompt catalogue with the kernel's texts, the agents' and `more`, each its namespace and its
/// texts.
fn catalogue_of(more: &[(&str, &str)]) -> Arc<PromptCatalogue> {
    let mut catalogue = PromptCatalogue::new();
    // The texts are compiled in; that they can be read is what this tests too.
    let agents = [(prompt::NAMESPACE, prompt::PROMPTS), (crate::NAMESPACE, crate::PROMPTS)];
    for (namespace, texts) in [(KERNEL, KERNEL_PROMPTS)].iter().chain(&agents).chain(more) {
        catalogue
            .add(namespace, texts)
            .unwrap_or_else(|e| panic!("the texts of '{namespace}' cannot be read: {e}"));
    }
    Arc::new(catalogue)
}

/// Their texts as a model of the default variant is given them.
pub fn prompts_with(namespace: &str, texts: &str) -> PromptTexts {
    PromptTexts::new(catalogue_with(namespace, texts), None)
}

/// The component kinds a test of the agents builds components with that has no kernel: the
/// kernel's (`testing::test_registry`) and an agent's (`with_agent_kinds`), built by
/// `component::testing::builder_of`.
pub fn test_registry() -> ComponentRegistry {
    let mut registry = runtime_registry();
    with_agent_kinds(&mut registry);
    registry
}

/// Registers with `registry` the kinds of the components of an agent whose model runs here (those
/// `InternalAgents` registers) and a model that is not to be asked as the default
/// (`with_unasked_language_model`) - for tests that build components without a kernel, with the
/// model a test's kernel gives its agents.
pub fn with_agent_kinds(registry: &mut ComponentRegistry) {
    prompt::register_all(&mut registry.library_components()).expect("registered once");
    internal::register_components(&mut registry.library_components()).expect("registered once");
    with_unasked_language_model(registry).expect("registered once");
}

/// The agents whose model runs here, as a program registers them: what every agent is given
/// (`AgentBodyLibrary`) and their kind (`InternalAgentLibrary`).
#[derive(Debug, Default)]
pub struct InternalAgents;

impl Library for InternalAgents {
    fn name(&self) -> &'static str {
        "internal_agents"
    }

    fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
        AgentBodyLibrary.register(library)?;
        InternalAgentLibrary.register(library)
    }
}

/// What a scripted model answers to one call, made of the messages it is called with - what an
/// answer that names what the conversation gave it is built from (issue 598: the thread a tool
/// returned).
pub type Answer = Box<dyn Fn(&[Message]) -> Message + Send>;

/// A model that gives the answers it was given, one per call, and then
/// none: a call after the last is never answered. The reasoning of an
/// answer streams before it, as a part of its own, as a reasoning model's
/// does.
pub struct Scripted(Mutex<VecDeque<Answer>>);

impl Scripted {
    /// A model that gives `answers` as they are.
    pub fn new(answers: impl IntoIterator<Item = Message>) -> Self {
        let answers =
            answers.into_iter().map(|answer| -> Answer { Box::new(move |_| answer.clone()) });
        Self::answering(answers)
    }

    /// A model that gives each of `answers` made of what it is called with.
    pub fn answering(answers: impl IntoIterator<Item = Answer>) -> Self {
        Self(Mutex::new(answers.into_iter().collect()))
    }

    /// How many answers it has left to give.
    pub fn left(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl fmt::Debug for Scripted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scripted").field("left", &self.left()).finish()
    }
}

#[async_trait]
impl LanguageModelClient for Scripted {
    async fn chat_completion(
        &self,
        _: ActorId,
        messages: &[Message],
        _: &[OperationDescription],
    ) -> BoxStream<'static, ModelResult<MessageEvent>> {
        let Some(answer) = self.0.lock().unwrap().pop_front().map(|answer| answer(messages)) else {
            return stream::pending().boxed();
        };
        let reasoning = answer.reasoning.clone().map(|reasoning| {
            let part = Message {
                content: None,
                reasoning: Some(reasoning),
                tool_calls: Vec::new(),
                tool_results: Vec::new(),
                attachments: Vec::new(),
                ..answer.clone()
            };
            Ok(MessageEvent::Partial(part))
        });
        stream::iter(reasoning.into_iter().chain([Ok(MessageEvent::Complete(answer))])).boxed()
    }
}

impl ModelProfileProvider for Scripted {
    fn profile(&self) -> ModelProfile {
        Default::default()
    }
}

/// What the agent `agent` told of its activities on `events` - its state
/// `Busy`, an activity begun, one ended with what it said - until its turn
/// ended, and how it ended: its answer, or why it was given up - failed,
/// what its users were told.
pub async fn activities_until_the_turn_ends(
    events: &mut broadcast::Receiver<Envelope>,
    agent: AgentId,
) -> (Vec<String>, Result<Vec<Message>, String>) {
    let mut told = Vec::new();
    let ended = timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                ActorEvent::StateChanged(ActorState::Busy) => told.push("busy".to_string()),
                ActorEvent::ActivityStarted { activity, .. } => {
                    told.push(format!("started {activity}"))
                }
                ActorEvent::ActivityFinished { output, .. } => {
                    told.push(format!("finished: {output}"))
                }
                ActorEvent::TurnFinished { messages, .. } => break Ok(messages),
                ActorEvent::TurnGivenUp { reason: GivenUpReason::Failed { message }, .. } => {
                    break Err(message)
                }
                ActorEvent::TurnGivenUp { reason, .. } => break Err(reason.cause().to_string()),
                _ => {}
            }
        }
    })
    .await
    .expect("the turn ends");
    (told, ended)
}

/// The kind of the model `asked_for_a_call` gives its agent.
pub const ONCE_MODEL_KIND: &str = "once";

/// What a model answers to call `function` with `arguments`.
pub fn calling(function: &str, arguments: Value) -> Message {
    Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments,
            ..make_tool_call(function)
        }],
        content: None,
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    }
}

/// What a model answers to say `text`.
pub fn saying(text: &str) -> Message {
    Message {
        role: MessageRole::Assistant,
        content: Some(text.to_string()),
        ..make_message(MessageId::new())
    }
}

/// What of `asked` - the questions a test recorded - is about invoking agents' operations (issues
/// 269, 645).
pub fn about_invoking_operations(asked: &Checks) -> Vec<String> {
    asked.lines().into_iter().filter(|line| line.contains("InvokeOperation")).collect()
}

/// That `asked` asked for an agent's call on the workspace: all of it in one context (issue 255) -
/// the call and the workspace with alice's rights, its owner's, asked by bob - and the workspace
/// through the channel as the agent reads every other place, with its owner's clearance (issue
/// 142): its files reached through the session, its access list asked (`GetWorkspace`, issue 23),
/// its flow both ways, before anything is sent to the storage.
pub fn asked_as_a_call_on_the_workspace(asked: &Checks) {
    let asked = asked.lines();
    let calling: Vec<&String> = asked.iter().filter(|line| line.contains("CallTool")).collect();
    assert!(
        !calling.is_empty()
            && calling.iter().all(|line| *line == "alice as helper, asked by bob: CallTool yes"),
        "the call as its owner, asked by bob: {asked:?}"
    );
    let agents: Vec<&String> = asked.iter().filter(|line| line.contains("as helper")).collect();
    assert!(
        agents.iter().all(
            |line| line.starts_with("alice as helper, asked by bob:") && line.ends_with(" yes")
        ),
        "one context for all the turn does: {asked:?}"
    );
    assert!(
        agents.contains(&&"alice as helper, asked by bob: GetSession(alice's) yes".to_string()),
        "its files through the session: {asked:?}"
    );
    let listed: Vec<&String> =
        agents.iter().copied().filter(|line| line.contains("Workspace")).collect();
    assert!(listed.iter().any(|line| line.contains("GetWorkspace")), "its list asked: {asked:?}");
    assert!(
        listed.iter().all(|line| line.ends_with("Workspace(alice's) yes")),
        "and only of the workspace attached: {asked:?}"
    );
    assert!(
        agents.iter().filter(|line| line.contains("Publish")).count() >= 4,
        "the flow both ways, for the workspace and its files: {asked:?}"
    );
}

/// A model component of the kind `kind` that gives `answers`, one per call
/// (`Scripted`), registered with `registry`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_scripted(
    registry: &mut ComponentRegistry,
    kind: &str,
    answers: Vec<Message>,
) -> Result<(), RegisteredTwice> {
    register_model(registry, kind, Scripted::new(answers))
}

/// A model component of the kind `kind` that gives each of `answers` made of what it is called
/// with, one per call (`Scripted::answering`), registered with `registry`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_answering(
    registry: &mut ComponentRegistry,
    kind: &str,
    answers: Vec<Answer>,
) -> Result<(), RegisteredTwice> {
    register_model(registry, kind, Scripted::answering(answers))
}

/// `model`, as a model component of the kind `kind`, registered with `registry`.
fn register_model(
    registry: &mut ComponentRegistry,
    kind: &str,
    model: Scripted,
) -> Result<(), RegisteredTwice> {
    let model = Arc::new(model);
    registry.register(
        ComponentKind::new(kind)
            .provides::<dyn LanguageModelClient>()
            .provides::<dyn ModelProfileProvider>(),
        move |_, _| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn LanguageModelClient>(Arc::<Scripted>::clone(&model));
            facets.insert::<dyn ModelProfileProvider>(Arc::<Scripted>::clone(&model));
            Ok(facets)
        },
    )?;
    Ok(())
}

/// How tests invoke a tool themselves, past the `ToolExecutor`, which makes an invocation of a
/// call it admitted.
impl<'a> Invocation<'a> {
    /// A call its model invoked with `arguments`, asking nothing.
    pub fn by_model(arguments: &'a Value) -> Self {
        Self { arguments, answers: None, invoker: Invoker::Model }
    }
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

/// What tests of other crates do with a turn, under names of their own -
/// the turn's API is not widened by them.
impl TurnUnderWay<'_> {
    /// Records `message` as said in the turn (`TurnUnderWay::said`), without telling the channel:
    /// a transcript for a component to work on.
    pub fn record_said(&mut self, message: Message) -> Message {
        self.said(message)
    }

    /// Carries out a call of `tool` its model invoked with `params` and `answers` in the turn as
    /// its `ToolExecutor` does once the call may run: on the turn's view, what it changes of the
    /// turn taken over where it succeeds (`TurnUnderWay::take_changes`, issue 667) - for a test of
    /// what a tool does in a turn, past the executor's checks.
    ///
    /// # Errors
    /// What the tool fails with.
    pub async fn call(
        &mut self,
        tool: &dyn Tool,
        params: &Value,
        answers: Option<&GivenAnswers>,
    ) -> ToolResult<ToolOutput> {
        self.invoke(tool, &Invocation { answers, ..Invocation::by_model(params) }).await
    }

    /// Carries out `invocation` of `tool` in the turn as `call` does - invoked by whom it says, a
    /// person's call too (issue 645).
    ///
    /// # Errors
    /// What the tool fails with.
    pub async fn invoke(
        &mut self,
        tool: &dyn Tool,
        invocation: &Invocation<'_>,
    ) -> ToolResult<ToolOutput> {
        let output = tool.execute(invocation, &self.view()).await?;
        self.take_changes(output.changes.clone())
            .map_err(|e| ToolError::ExecutionFailed(format!("{e:#}")))?;
        Ok(output)
    }

    /// Carries out `activity` in the turn as the agent's actor does once it is due: its operation
    /// invoked by the agent on the turn's view and branch (`activity::carry_out`), what it brought
    /// taken over (`TurnUnderWay::take_activity_output`, issue 645) - for a test of what an
    /// activity does in a turn. What came of it, in words for the channel.
    ///
    /// # Errors
    /// What its operation fails with, or taking over what it brought.
    pub async fn carry_out_activity(
        &mut self,
        activity: &dyn ActivityProvider,
    ) -> ToolResult<String> {
        let done = activity::carry_out(activity, self).await?;
        self.take_activity_output(activity.activity(), done)
    }

    /// Records `change` as staged in the turn, as the output of a step that succeeded stages it
    /// (`TurnUnderWay::take_changes`).
    ///
    /// # Errors
    /// If it cannot be kept with the turn.
    pub fn record_staged<C: StagedChange>(&mut self, change: &C) -> serde_json::Result<()> {
        let mut changes = TurnChanges::default();
        changes.stage(change)?;
        self.take_changes(changes).expect("nothing to replace");
        Ok(())
    }

    /// Records `message` as given to the agent in the turn (`TurnUnderWay::given`), as the
    /// knowledge `knowledge` if it is: a transcript for a component to work on.
    pub fn record_given(&mut self, message: Message, knowledge: Option<KnowledgeRef>) {
        self.given(message, knowledge);
    }

    /// Sets what the turn's `ContextProvider` assembled (`TurnUnderWay::set_context`).
    pub fn record_context(&mut self, parts: Vec<PromptPart>, knowledge: Vec<KnowledgeRef>) {
        self.set_context(parts, knowledge);
    }

    /// Writes `replacement` as the actor writes what a step replaces of the turn's branch: by the
    /// one path every step's changes take (`TurnUnderWay::take_changes`, issue 645).
    ///
    /// # Errors
    /// As `TurnUnderWay::take_changes`: if `replacement` cannot be written.
    pub fn record_compacted(&mut self, replacement: BranchReplacement) -> Result<()> {
        let mut changes = TurnChanges::default();
        changes.replace(replacement);
        self.take_changes(changes)
    }

    /// Takes the turn over as its actor does once it completes (`TurnUnderWay::commit`), its last
    /// events sent nowhere: what has the kernel commit what a test staged on it (issue 518).
    pub async fn take_over(self) {
        self.commit(false, &mut Telling::default()).staged.commit().await;
    }
}

/// How the tests of this crate begin a turn, or take up one they began, past its own API.
#[cfg(test)]
impl<'a> TurnUnderWay<'a> {
    /// A turn begun on `agent_channel` with a default context, no
    /// tools and the default profile, as `under_way` - what a test needs to
    /// work in one.
    pub(crate) fn begun(agent_id: AgentId, agent_channel: &'a mut AgentChannel) -> Self {
        agent_channel.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        Self::under_way(agent_id, agent_channel)
    }

    /// The turn a test began on `agent_channel`, in `ThreadId::default()`, of the agent
    /// `agent_id` called "agent", with a state of its own, in a channel of no running session
    /// (`detached_actor_runtime`).
    ///
    /// # Panics
    /// If no turn is under way.
    pub(crate) fn under_way(agent_id: AgentId, agent_channel: &'a mut AgentChannel) -> Self {
        Self::of(agent_channel, ThreadId::default(), detached_actor_runtime(agent_id))
            .expect("a turn is under way")
    }
}

/// A turn of the agent of `with` in its channel, begun in `agent_channel`: where a
/// test of a tool on the workspace calls it.
pub fn workspace_turn<'a>(
    with: &WithWorkspace,
    agent_channel: &'a mut AgentChannel,
) -> TurnUnderWay<'a> {
    let channel = &with.session.channels()[0];
    // On the owner's word; with the rights the kernel builds for the agent, a participant of the
    // channel (issue 516).
    let asked_by = with.context.initiator_id;
    let line = ThreadId::line(channel.id());
    agent_channel.begin_turn(
        line,
        Work::new(
            EventContext::new(with.session.id(), channel.id(), asked_by, String::new()),
            None,
            channel.classification(),
            Default::default(),
        ),
    );
    let runtime = agent_runtime(participant_runtime_in(channel, ActorId::Agent(with.agent)));
    TurnUnderWay::of(agent_channel, line, runtime).expect("a turn was begun")
}

/// What a model answers to invoke an operation once (issue 645): its call of `operation` with
/// `arguments`, then a word that ends the turn.
pub fn calling_once(operation: &str, arguments: Value) -> Vec<Answer> {
    let call = calling(operation, arguments);
    let said = saying("done");
    vec![Box::new(move |_| call.clone()), Box::new(move |_| said.clone())]
}

/// A world whose model "operating" answers `answers`, and a session of alice's with bob and an
/// agent "helper" of `owner`'s whose personality offers its model the session's operations
/// `operations` (`session_operations`, issue 645), the channel's approver deciding by `strategy` -
/// `None`, a channel without one: the world, the session, its channel and the agent.
pub async fn offered_operations(
    owner: fn(&World) -> UserId,
    operations: &[&str],
    answers: Vec<Answer>,
    strategy: Option<ApprovalStrategy>,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    use crate::tool::session_operations::SESSION_OPERATIONS_KIND;
    let world = World::with(Vec::new(), vec![Arc::new(InternalAgents)], |registry| {
        register_answering(registry, "operating", answers)
    })
    .await;
    let offered = ComponentDescriptor {
        params: serde_json::json!({ "operations": operations }),
        ..ComponentDescriptor::new("operations", SESSION_OPERATIONS_KIND)
    };
    let mut operating = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "operating"), offered],
        },
        ..world.personality("operating", None, &[]).await
    };
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.update(&World::system(), &mut operating).await.unwrap();
    let helper = world.agent("helper", owner(&world), &operating).await;
    let session = world.shared_session_deciding_by(&[helper], strategy).await;
    let main = Arc::clone(&session.channels()[0]);
    (world, session, main, helper)
}

/// Has alice address her channel's agent "helper", so that its model acts.
pub async fn asking_helper(main: &ChannelLoop, world: &World) {
    let alice = main.user_actor(world.alice).expect("alice takes part");
    let asked = alice.send_message(None, Some("@helper go".to_string()), None, Vec::new()).await;
    asked.expect("said");
}

/// The result of the call of `tool` that the history of `main` records, with the classification of
/// the message that carries it, once it does.
pub async fn operation_result(main: &ChannelLoop, tool: &str) -> (ToolCallResult, Classification) {
    let carried = |envelope: &Envelope| match &envelope.event {
        ActorEvent::CompleteMessageGenerated(message) => message
            .tool_results
            .iter()
            .find(|result| result.tool_name == tool)
            .map(|result| (result.clone(), message.classification.clone())),
        _ => None,
    };
    let entries = main.history_once(|entries| entries.iter().any(|e| carried(e).is_some())).await;
    entries.iter().find_map(carried).expect("recorded")
}
