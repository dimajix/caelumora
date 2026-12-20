//! The tests of the agents' logic in a running channel, and what only they share: the models,
//! tools, commands and prompt parts of a test, and a channel of alice and an agent run here
//! (`agent_channel`). They move with the agents' logic into a crate of its own (issue 370); what
//! they share with the kernel's tests is `channel::testing`.

mod agent;
mod external_agent;
mod persons_calls;
mod questions;
mod session_operations;

use crate::activity::ActivityProvider;
use crate::library::AgentsLibrary;
use crate::message::testing::RenamingCalls;
use crate::message::{EmitOutProcessor, MessageProcessor, PerceiveInProcessor, ProcessingError};
use crate::prompt::{ContextError, PositionParams, Prompt, PromptPosition, PromptProvider};
use crate::situation::Situation;
use crate::testing::{saying, Scripted};
use crate::tool::{FixedTools, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult};
use crate::turn::Turn;
use anyhow::Result;
use caelumora_api::component::ComponentFacets;
use caelumora_api::component::ComponentKind;
use caelumora_api::component::Params;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider, ModelResult};
use caelumora_api::operation::Operation;
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope, Rejection};
use caelumora_domain::actor::{EventContext, RetryTarget};
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::{AgentId, Branch, HearsDuringTurn, Personality};
use caelumora_domain::approval::Approval;
use caelumora_domain::channel::{Channel, Participant};
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor, ComponentFailPolicy};
use caelumora_domain::config::AppConfig;
use caelumora_domain::context::ModelProfile;
use caelumora_domain::history::Takes;
use caelumora_domain::inquiry::{Asked, Inquiry};
use caelumora_domain::message::{Message, MessageEvent, MessageId};
use caelumora_domain::operation::{
    Access, Accesses, CallVisibility, Invokers, OperationDescription, Parameter, Parameters,
};
use caelumora_domain::question::Questions;
use caelumora_domain::tool::testing::make_tool_description;
use caelumora_domain::user::UserId;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::work::TurnId;
use caelumora_functions::library::FunctionsLibrary;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::session::actor::user::ChannelWatch;
use caelumora_kernel::session::channel::testing::*;
use caelumora_kernel::session::channel::*;
use caelumora_kernel::session::command::help::HelpCommand;
use caelumora_kernel::session::command::CommandExecutor;
use caelumora_kernel::testing::{shown, TestKernel};
use caelumora_security::AllowAllPolicy;
use caelumora_security::{AccessPolicy, ActionType, SecurityContext};
use caelumora_store::Persistence;
use futures::stream;
use futures::stream::BoxStream;
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::convert::Infallible;
use std::future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;
use tokio::sync::broadcast;
use tokio::sync::broadcast::Receiver;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use tokio::time;

/// That the request of `user` to answer the turn `turn` of `agent` again is rejected by the
/// channel as it admits it, and they are told (`EventRejected`, issue 567): no turn of `agent`'s
/// it can answer again.
async fn retry_of_turn_rejected(channel: &ChannelLoop, user: UserId, agent: AgentId, turn: TurnId) {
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
async fn shown_by(events: &mut Receiver<Envelope>, agent: AgentId, wanted: &str) -> ActorEvent {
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
async fn stop_and_wait(channel: &ChannelLoop, running: JoinHandle<Result<Infallible>>) {
    let stopping = Instant::now();
    channel.stop_all_actors().await;
    assert!(stopping.elapsed() < STOP_GRACE, "the actors ended by themselves");
    assert!(!running.is_finished(), "the channel ran on, without an error");
    running.abort();
    assert!(running.await.is_err_and(|e| e.is_cancelled()), "until it was aborted");
}

/// The channel of `stopped` built again from the stores and running, with
/// what it takes in from then on: as when its session runs again.
async fn run_again(
    stopped: &ChannelLoop,
) -> (Arc<ChannelLoop>, Receiver<Envelope>, JoinHandle<Result<Infallible>>) {
    let restarted = ChannelLoop::new(stopped.restarted_runtime()).await.unwrap();
    let events = restarted.observe();
    let running = tokio::spawn({
        let restarted = Arc::clone(&restarted);
        async move { restarted.run().await }
    });
    (restarted, events, running)
}

/// A model whose answer never comes: what a cancel has to interrupt.
#[derive(Debug)]
pub(super) struct NeverAnswers;

#[async_trait::async_trait]
impl LanguageModelClient for NeverAnswers {
    async fn chat_completion(
        &self,
        _: ActorId,
        _: &[Message],
        _: &[OperationDescription],
    ) -> BoxStream<'static, ModelResult<MessageEvent>> {
        Box::pin(stream::pending())
    }
}

impl ModelProfileProvider for NeverAnswers {
    fn profile(&self) -> ModelProfile {
        Default::default()
    }
}

pub(super) async fn stuck_in_a_model_call() -> Stuck {
    let stuck = with_an_agent(Arc::new(NeverAnswers), Default::default()).await;
    settled(&stuck.helper, ActorState::Planning).await;
    stuck
}

/// A model of a test: its client and its profile from one object, as a
/// model's component gives both (issue 57).
pub(super) trait TestModel: LanguageModelClient + ModelProfileProvider {}

impl<T: LanguageModelClient + ModelProfileProvider> TestModel for T {}

/// A running channel with alice and an agent that talks to `model` and
/// has `components`, after alice said "hello".
async fn with_an_agent(model: Arc<dyn TestModel>, components: ComponentConfig) -> Stuck {
    with_an_agent_under(Arc::new(AllowAllPolicy::new()), model, components).await
}

/// `with_an_agent`, under `access_policy`.
async fn with_an_agent_under(
    access_policy: Arc<dyn AccessPolicy>,
    model: Arc<dyn TestModel>,
    components: ComponentConfig,
) -> Stuck {
    start(agent_channel(access_policy, model, components).await).await
}

/// A channel of alice and an agent that talks to `model` and has
/// `components`, under `access_policy`, built but not running.
pub(super) async fn agent_channel(
    access_policy: Arc<dyn AccessPolicy>,
    model: Arc<dyn TestModel>,
    components: ComponentConfig,
) -> (Arc<ChannelLoop>, SecurityContext, AgentId, UserId) {
    agent_channel_hearing(HearsDuringTurn::default(), access_policy, model, components).await
}

/// A running channel with alice and an agent that talks to `model`, has
/// `components` and hears, between the steps of a turn, as `hears` says
/// (issue 431), after alice said "hello".
async fn with_an_agent_hearing(
    hears: HearsDuringTurn,
    model: Arc<dyn TestModel>,
    components: ComponentConfig,
) -> Stuck {
    start(agent_channel_hearing(hears, Arc::new(AllowAllPolicy::new()), model, components).await)
        .await
}

/// `agent_channel`, of an agent whose personality hears between the
/// steps of a turn as `hears` says (issue 431).
async fn agent_channel_hearing(
    hears: HearsDuringTurn,
    access_policy: Arc<dyn AccessPolicy>,
    model: Arc<dyn TestModel>,
    components: ComponentConfig,
) -> (Arc<ChannelLoop>, SecurityContext, AgentId, UserId) {
    let store = Persistence::in_memory();
    let personality =
        Personality { hears_during_turn: hears, components, ..make_personality("plain") };
    let (context, agent, alice) = alice_and_an_agent(&store, "helper", personality).await;
    let kernel = agent_kernel(store, access_policy, model);
    (channel_of_alice_and(kernel, alice, &[agent]).await, context, agent, alice)
}

/// A kernel keeping everything in `store`, under `access_policy`, whose agents talk to `model` and
/// may have the components of these tests.
pub(super) fn agent_kernel(
    store: Persistence,
    access_policy: Arc<dyn AccessPolicy>,
    model: Arc<dyn TestModel>,
) -> Arc<Kernel> {
    // The model is a component (issue 130): the stand-in is registered as
    // a kind of its own and made every agent's default.
    let components = move |registry: &mut ComponentRegistry| -> Result<(), RegisteredTwice> {
        registry.register(
            ComponentKind::new("test_model")
                .provides::<dyn LanguageModelClient>()
                .provides::<dyn ModelProfileProvider>(),
            move |_descriptor, _context| {
                let mut facets = ComponentFacets::empty();
                let client: Arc<dyn LanguageModelClient> = Arc::clone(&model) as _;
                let profile: Arc<dyn ModelProfileProvider> = Arc::clone(&model) as _;
                facets.insert::<dyn LanguageModelClient>(client);
                facets.insert::<dyn ModelProfileProvider>(profile);
                Ok(facets)
            },
        )?;
        register_no_secrets(registry)?;
        register_asking_tool(registry)?;
        register_marking(registry)?;
        register_activities(registry)?;
        register_first_only(registry)?;
        register_dropping_calls(registry)?;
        register_failing_emit(registry)?;
        register_renaming_calls(registry)?;
        register_whispering_tool(registry)?;
        register_calling_tool(registry)?;
        register_shelf_tools(registry)?;
        Ok(())
    };
    let defaults = ComponentConfig {
        component_nodes: vec![ComponentDescriptor {
            id: "model".to_string(),
            kind: "test_model".to_string(),
            params: Value::Null,
            fail_policy: Default::default(),
        }],
    };
    let config = AppConfig { component_defaults: defaults, ..Default::default() };
    TestKernel {
        store,
        access_policy,
        config,
        components: Box::new(components),
        libraries: vec![&AgentsLibrary, &FunctionsLibrary],
        ..Default::default()
    }
    .build()
}

/// The states `agent` told the users of through `shown`, up to `until`.
async fn told_states(
    shown: &mut ChannelWatch,
    agent: AgentId,
    until: ActorState,
) -> Vec<ActorState> {
    time::timeout(Duration::from_secs(5), async {
        let mut states = Vec::new();
        loop {
            let envelope = shown.recv().await.expect("the channel is running");
            if let (ActorEvent::StateChanged(state), true) =
                (envelope.event, envelope.context.sender_id == ActorId::Agent(agent))
            {
                states.push(state);
                if state == until {
                    break states;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the agent tells of {until:?}"))
}

/// Why the agent `agent` gave its next turn up, as its `TurnGivenUp`
/// says: what its users are told of a failure, else the cause - with
/// the channel, if it was lowered.
async fn turn_given_up(events: &mut Receiver<Envelope>, agent: AgentId) -> String {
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

#[async_trait::async_trait]
impl MessageProcessor for NoSecrets {
    async fn process_messages(&self, input: Vec<Message>) -> Result<Vec<Message>, ProcessingError> {
        Ok(input
            .into_iter()
            .filter(|m| !m.content.as_deref().unwrap_or_default().contains("secret"))
            .collect())
    }
}

impl PerceiveInProcessor for NoSecrets {}

/// A prompt part that changes every time it is asked: how often it was, the first time 1.
#[derive(Debug, Default)]
struct AskedCount {
    asked: AtomicUsize,
}

#[async_trait::async_trait]
impl PromptProvider for AskedCount {
    async fn get_prompt(&self, _: &Situation<'_>) -> Result<Prompt, ContextError> {
        let asked = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        Ok(Prompt::from(format!("[Asked]\n{asked}")))
    }
}

/// A prompt part that holds something only the first time it is asked - for the first call of an
/// external agent `external_channel` builds, the first turn of an agent run here -, at `position`,
/// and its withdrawal (issue 537).
#[derive(Debug)]
struct FirstOnly {
    position: PromptPosition,
    asked: AtomicBool,
}

/// Registers `test_dropping_calls`: emit processors that drop every message calling the tool
/// `dropped` (issue 557).
fn register_dropping_calls(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_dropping_calls").provides::<dyn EmitOutProcessor>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn EmitOutProcessor>(Arc::new(DroppingCalls));
            Ok(facets)
        },
    )
}

/// What drops every message calling the tool `dropped` on its way out of the agent.
#[derive(Debug)]
struct DroppingCalls;

#[async_trait::async_trait]
impl MessageProcessor for DroppingCalls {
    async fn process_messages(&self, input: Vec<Message>) -> Result<Vec<Message>, ProcessingError> {
        let calls_dropped = |m: &Message| m.tool_calls.iter().any(|c| c.function_name == "dropped");
        Ok(input.into_iter().filter(|message| !calls_dropped(message)).collect())
    }
}

impl EmitOutProcessor for DroppingCalls {}

/// Registers `test_renaming_calls`: emit processors that make every call of the tool `draft` one of
/// `whisper` (issue 557).
fn register_renaming_calls(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_renaming_calls").provides::<dyn EmitOutProcessor>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn EmitOutProcessor>(Arc::new(RenamingCalls));
            Ok(facets)
        },
    )
}

/// Registers `test_whispering_tool`: the tool `whisper`, hidden - its call and its result its
/// owner's - (issue 557).
fn register_whispering_tool(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_whispering_tool").provides::<dyn ToolProvider>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(Whispering::tools()));
            Ok(facets)
        },
    )
}

/// Registers `test_calling_tool`: the tool `calling`, which answers which message calls it
/// (`Turn::calling_message`, issue 557).
fn register_calling_tool(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_calling_tool").provides::<dyn ToolProvider>(),
        |_descriptor, _context| {
            let tool = Calling(make_tool_description("calling"));
            let tools = FixedTools::new("calling".to_string(), vec![Arc::new(tool)]);
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools));
            Ok(facets)
        },
    )
}

/// Registers `test_shelf_tools`: the tools `look`, which reads the shelf, and `put`, which writes
/// it, as they say (`Tool::accesses`, issue 667) - each telling how many looks ran with it, on the
/// one shelf they share.
fn register_shelf_tools(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_shelf_tools").provides::<dyn ToolProvider>(),
        |_descriptor, _context| {
            let shelf = Arc::new(Shelf::default());
            let described = |name: &str, access: Access| OperationDescription {
                accesses: Accesses::Declared(vec![access]),
                ..make_tool_description(name)
            };
            let look = Looking {
                description: described("look", Access::read("shelf://**")),
                shelf: Arc::clone(&shelf),
            };
            let put = Putting { description: described("put", Access::write("shelf://**")), shelf };
            let tools: Vec<Arc<dyn Tool>> = vec![Arc::new(look), Arc::new(put)];
            let mut facets = ComponentFacets::empty();
            facets
                .insert::<dyn ToolProvider>(Arc::new(FixedTools::new("shelf".to_string(), tools)));
            Ok(facets)
        },
    )
}

/// The looks at the shelf that run now, and the most that ran at once.
#[derive(Debug, Default)]
struct Shelf {
    looking: AtomicUsize,
    most: AtomicUsize,
}

/// The tool `look` on a shelf: it waits a little for another look to run beside it, and answers
/// how many ran at once at most.
#[derive(Debug)]
struct Looking {
    description: OperationDescription,
    shelf: Arc<Shelf>,
}

impl Operation for Looking {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait::async_trait]
impl Tool for Looking {
    async fn execute(
        &self,
        _invocation: &Invocation<'_>,
        _turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let shelf = &self.shelf;
        let now = shelf.looking.fetch_add(1, Ordering::SeqCst) + 1;
        shelf.most.fetch_max(now, Ordering::SeqCst);
        for _ in 0..200 {
            if shelf.most.load(Ordering::SeqCst) >= 2 {
                break;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
        shelf.looking.fetch_sub(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "together": shelf.most.load(Ordering::SeqCst) }).into())
    }
}

/// The tool `put` on a shelf: it answers how many looks ran as it began.
#[derive(Debug)]
struct Putting {
    description: OperationDescription,
    shelf: Arc<Shelf>,
}

impl Operation for Putting {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait::async_trait]
impl Tool for Putting {
    async fn execute(
        &self,
        _invocation: &Invocation<'_>,
        _turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let looking = self.shelf.looking.load(Ordering::SeqCst);
        Ok(serde_json::json!({ "looking": looking }).into())
    }
}

/// The tool `calling`, which answers the message of the turn that calls it.
#[derive(Debug)]
struct Calling(OperationDescription);

impl Operation for Calling {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait::async_trait]
impl Tool for Calling {
    async fn execute(
        &self,
        _invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        Ok(serde_json::json!({ "calling": turn.calling_message() }).into())
    }
}

/// The tool `whisper`, hidden, which answers "psst".
#[derive(Debug)]
struct Whispering {
    description: OperationDescription,
}

impl Whispering {
    /// The tool `whisper`, in a set of its own.
    fn tools() -> FixedTools {
        let description = OperationDescription {
            visibility: CallVisibility::HIDDEN,
            ..make_tool_description("whisper")
        };
        FixedTools::new("whispers".to_string(), vec![Arc::new(Self { description })])
    }
}

impl Operation for Whispering {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait::async_trait]
impl Tool for Whispering {
    async fn execute(
        &self,
        _invocation: &Invocation<'_>,
        _turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        Ok(serde_json::json!("psst").into())
    }
}

/// Registers `test_failing_emit`: emit processors that fail, to be given a fail policy (issue 557).
fn register_failing_emit(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_failing_emit").provides::<dyn EmitOutProcessor>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn EmitOutProcessor>(Arc::new(FailingEmit));
            Ok(facets)
        },
    )
}

/// What fails at every message on its way out of the agent.
#[derive(Debug)]
struct FailingEmit;

#[async_trait::async_trait]
impl MessageProcessor for FailingEmit {
    async fn process_messages(&self, _: Vec<Message>) -> Result<Vec<Message>, ProcessingError> {
        Err(ProcessingError::Failed("the filter is broken".to_string()))
    }
}

impl EmitOutProcessor for FailingEmit {}

/// Registers `FirstOnly` as the kind `test_first_only`, at the position its
/// parameters name, else at the start.
fn register_first_only(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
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

#[async_trait::async_trait]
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
/// A tool that asks the agent's owner one question before it runs - its
/// questions `sensitive` as its parameter says - and gives what it was
/// answered, or of sensitive answers only how many there were.
#[derive(Debug)]
struct Asking {
    description: OperationDescription,
    sensitive: bool,
}

impl Asking {
    /// The tool `asking`, in a set of its own.
    fn tools(sensitive: bool) -> FixedTools {
        let description = OperationDescription {
            instructions: Some("asks first".to_string()),
            ..make_tool_description("asking")
        };
        FixedTools::new("asks first".to_string(), vec![Arc::new(Self { description, sensitive })])
    }
}

impl Operation for Asking {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait::async_trait]
impl Tool for Asking {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        _turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let answers = invocation
            .answers
            .ok_or_else(|| ToolError::ExecutionFailed("no answers".to_string()))?;
        if self.sensitive {
            return Ok(serde_json::json!({ "received": answers.responses.len() }).into());
        }
        Ok(serde_json::json!({
            "answered_by": answers.answered_by_name,
            "responses": answers.responses,
        })
        .into())
    }
    fn questions(&self, _arguments: &Value) -> ToolResult<Option<Questions>> {
        use caelumora_domain::question::{Addressee, Question};
        Ok(Some(Questions {
            questions: vec![Question {
                header: "Secret".to_string(),
                question: "What is it?".to_string(),
                choices: Vec::new(),
                multi_select: false,
            }],
            ask: vec![Addressee::Owner],
            sensitive: self.sensitive,
        }))
    }
}

/// A component whose agent carries out `mark [text]` on a person's word (issues 269, 645), also by
/// its short form `/mk` (issue 560): a tool a person may invoke, never offered to the model, which
/// answers "Marked." - with `fail`, it fails.
#[derive(Debug)]
struct Marking(OperationDescription);

impl Marking {
    fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("mk")],
            summary: Some("Marks.".to_string()),
            parameters: Parameters::new([Parameter::optional("text")]),
            invokers: Invokers::Person,
            ..OperationDescription::new(OperationName::fixed("mark"))
        })
    }
}

impl Operation for Marking {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait::async_trait]
impl Tool for Marking {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        _turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        if invocation.arguments["text"] == "fail" {
            return Err(ToolError::ExecutionFailed("it was told to".to_string()));
        }
        Ok(Value::String("Marked.".to_string()).into())
    }
}

fn register_marking(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_marking").provides::<dyn ToolProvider>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            let marking: Vec<Arc<dyn Tool>> = vec![Arc::new(Marking::new())];
            let tools = FixedTools::new("Marking.".to_string(), marking);
            facets.insert::<dyn ToolProvider>(Arc::new(tools));
            Ok(facets)
        },
    )
}

/// An activity that is always due and changes nothing (issue 464), done as `test_tidying`, named
/// by its component's id: its own operation (issue 645), whose value tells it was done.
#[derive(Debug)]
struct Tidying {
    name: String,
    description: OperationDescription,
}

impl Tidying {
    /// The activity, named `name`.
    fn new(name: String) -> Self {
        let description = OperationDescription {
            summary: Some("Tidies up.".to_string()),
            ..OperationDescription::new(OperationName::fixed("tidy"))
        };
        Self { name, description }
    }
}

impl Operation for Tidying {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait::async_trait]
impl Tool for Tidying {
    async fn execute(&self, _: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        Ok(Value::String(format!("{} done", self.name)).into())
    }
}

impl ActivityProvider for Tidying {
    fn activity(&self) -> &str {
        &self.name
    }

    fn is_due(&self, _: &Situation<'_>, _: &Branch<'_>) -> bool {
        true
    }
}

/// An activity that is always due and never done (issue 464), done as `test_hanging`: what a stop
/// has to interrupt.
#[derive(Debug)]
struct Hanging(OperationDescription);

impl Hanging {
    /// The activity, whose operation never ends.
    fn new() -> Self {
        let description = OperationDescription {
            summary: Some("Never ends.".to_string()),
            ..OperationDescription::new(OperationName::fixed("hang"))
        };
        Self(description)
    }
}

impl Operation for Hanging {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait::async_trait]
impl Tool for Hanging {
    async fn execute(&self, _: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        future::pending().await
    }
}

impl ActivityProvider for Hanging {
    fn activity(&self) -> &str {
        "hanging"
    }

    fn is_due(&self, _: &Situation<'_>, _: &Branch<'_>) -> bool {
        true
    }
}

/// Registers `Tidying` as the kind `test_tidying` and `Hanging` as
/// `test_hanging`.
fn register_activities(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_tidying").provides::<dyn ActivityProvider>(),
        |descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ActivityProvider>(Arc::new(Tidying::new(descriptor.id.clone())));
            Ok(facets)
        },
    )?;
    registry.register(
        ComponentKind::new("test_hanging").provides::<dyn ActivityProvider>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ActivityProvider>(Arc::new(Hanging::new()));
            Ok(facets)
        },
    )?;
    Ok(())
}

/// What reaches `watch` of a person's call an agent carried out (issue 645), in its turn of its
/// own: the message carrying the call, the one carrying its result, and the states the agent told
/// of meanwhile - until the turn's end.
async fn call_events(watch: &mut ChannelWatch) -> (Message, Message, Vec<ActorState>) {
    time::timeout(Duration::from_secs(5), async {
        let mut call = None;
        let mut result = None;
        let mut states = Vec::new();
        loop {
            let envelope = watch.recv().await.expect("the channel is running");
            match envelope.event {
                ActorEvent::CompleteMessageGenerated(message) if !message.tool_calls.is_empty() => {
                    call = Some(message)
                }
                ActorEvent::CompleteMessageGenerated(message)
                    if !message.tool_results.is_empty() =>
                {
                    result = Some(message)
                }
                ActorEvent::StateChanged(state) => states.push(state),
                ActorEvent::TurnFinished { .. } => {
                    break (call.expect("the call said"), result.expect("its result"), states)
                }
                _ => {}
            }
        }
    })
    .await
    .expect("the call is carried out")
}

/// What `test_asking_tool` is configured with: whether its questions are sensitive.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AskingParams {
    #[serde(default)]
    sensitive: bool,
}

impl Params for AskingParams {}

fn register_asking_tool(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_asking_tool")
            .params::<AskingParams>()
            .provides::<dyn ToolProvider>(),
        |descriptor, _context| {
            let AskingParams { sensitive } = AskingParams::read(&descriptor.params)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(Asking::tools(sensitive)));
            Ok(facets)
        },
    )
}

fn register_no_secrets(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_no_secrets").provides::<dyn PerceiveInProcessor>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn PerceiveInProcessor>(Arc::new(NoSecrets));
            Ok(facets)
        },
    )
}

/// Until `model` was asked `calls` times.
async fn asked(model: &Gated, calls: usize) {
    time::timeout(Duration::from_secs(5), async {
        while model.seen.lock().unwrap().len() < calls {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the model is asked {calls} times"));
}

/// A model that answers each call with the next of its answers only once
/// `gate` lets it, and remembers the contents each call was given.
#[derive(Debug)]
struct Gated {
    answers: Mutex<VecDeque<Message>>,
    gate: Arc<Semaphore>,
    seen: Mutex<Vec<Vec<String>>>,
}

impl Gated {
    /// A gated model that gives `answers`, the first `permits` of them at once.
    fn new(answers: impl IntoIterator<Item = Message>, permits: usize) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            gate: Arc::new(Semaphore::new(permits)),
            seen: Default::default(),
        }
    }

    /// A gated model that says `answers`, the first `permits` of them at once.
    fn saying(answers: &[&str], permits: usize) -> Self {
        Self::new(answers.iter().map(|answer| saying(answer)), permits)
    }
}

#[async_trait::async_trait]
impl LanguageModelClient for Gated {
    async fn chat_completion(
        &self,
        _: ActorId,
        messages: &[Message],
        _: &[OperationDescription],
    ) -> BoxStream<'static, ModelResult<MessageEvent>> {
        self.seen.lock().unwrap().push(messages.iter().filter_map(|m| m.content.clone()).collect());
        let Some(answer) = self.answers.lock().unwrap().pop_front() else {
            return Box::pin(stream::pending());
        };
        let gate = Arc::clone(&self.gate);
        Box::pin(stream::once(async move {
            gate.acquire().await.unwrap().forget();
            Ok(MessageEvent::Complete(answer))
        }))
    }
}

impl ModelProfileProvider for Gated {
    fn profile(&self) -> ModelProfile {
        Default::default()
    }
}

/// The approval the approver asks the users for, from `events`.
async fn approval_requested(events: &mut broadcast::Receiver<Envelope>) -> Asked<Approval> {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if let ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), .. } =
                envelope.event
            {
                if matches!(envelope.context.sender_id, ActorId::Approver(_)) {
                    break approval;
                }
            }
        }
    })
    .await
    .expect("the users are asked")
}

/// Until `text` is said in `channel`, as `alice` sees it - read from the
/// store, since the channel holds a window of its history alone -: what
/// she sees said then.
async fn until_said(channel: &ChannelLoop, alice: UserId, text: &str) -> Vec<Message> {
    time::timeout(Duration::from_secs(10), async {
        loop {
            let said = channel.visible_messages(ActorId::User(alice), Takes::Channel).await;
            if said.iter().any(|m| m.content.as_deref() == Some(text)) {
                break said;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{text:?} is said in the channel"))
}
