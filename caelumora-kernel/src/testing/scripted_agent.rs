//! An agent whose answers are scripted: an actor of a kind of agent, registered in place of those
//! of the agents' plugins (`ScriptedAgents`), with nothing of an agent's logic - no model, no
//! tools, no turn - for the tests of what a channel, a session and the views do with an agent among
//! their participants. It tells where it stands, begins and ends its answers as an agent does, and
//! keeps what it hears.

use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::actor::{
    agent_factory, Actor, AgentFactory, AgentKind, Answering, Threads, Turns,
};
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::agent::PersonalityKind;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::TurnId;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

/// What a scripted agent does when it is asked to respond.
#[derive(Debug, Clone)]
pub enum Script {
    /// Answers every request at once with this text, in a turn of its own.
    Answers(String),
    /// Defers the answer to every request (issue 591) - ends its turn without it, marked so - and
    /// then answers with this text at once, ending the same turn again, as an external agent does
    /// whose remote task outlived the request.
    Defers(String),
    /// Begins a turn and stays in it until it is cancelled, asked for
    /// again, stopped or leaves: what a cancel, a retry, a stop or leaving
    /// has to end.
    Hangs,
}

/// Scripted agents in place of those of the agents' plugins, as a plugin of the agent side: every
/// agent, of either kind, is a `ScriptedAgent` that follows the script.
#[derive(Debug, Clone)]
pub struct ScriptedAgents(pub Script);

impl Plugin for ScriptedAgents {
    fn name(&self) -> &'static str {
        "scripted_agents"
    }

    /// Registers the services `scripted_internal_agents` and `scripted_external_agents`, which
    /// bring the kinds.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kinds = [
            ("scripted_internal_agents", PersonalityKind::Internal),
            ("scripted_external_agents", PersonalityKind::External),
        ];
        for (name, kind) in kinds {
            let script = self.0.clone();
            let factory = agent_factory(move |runtime, _| {
                let script = script.clone();
                async move { Ok(Box::new(ScriptedAgent::new(runtime, script)) as Box<dyn Actor>) }
            });
            builder.service(agent_kind(name, kind, Threads::Several, factory))?;
        }
        Ok(())
    }
}

/// The service `name` of a plugin of the agent side, which brings the kind of agent `kind` of no
/// facets and no defaults, its agents taking part in as many threads as `threads` says, their actor
/// built by `factory`.
pub(crate) fn agent_kind(
    name: &'static str,
    kind: PersonalityKind,
    threads: Threads,
    factory: AgentFactory,
) -> ServiceDecl {
    let defaults = ComponentConfig::default();
    let kind = AgentKind { kind, facets: &[], defaults, threads, factory };
    ServiceDecl::given(name).offers(Arc::new(kind), Reach::AGENT_SIDE)
}

/// Why a scripted agent was interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Cancel,
    Retry,
    Stop,
    Leave,
}

/// An agent whose answers are scripted.
#[derive(Debug)]
pub struct ScriptedAgent {
    id: ActorId,
    runtime: Arc<dyn ActorRuntime>,
    script: Script,
    state: Mutex<ActorState>,
    /// The turn under way, if one is, with the thread of the request it answers.
    turn: Mutex<Option<(ThreadId, TurnId)>>,
    /// Everything it was given, in order.
    heard: Mutex<Vec<Envelope>>,
    /// Whether it was woken (`wakeup`).
    woken: AtomicBool,
    /// What `cancel`, `retry_turn`, `stop` and `end` asked for, taken by `run`.
    interrupt: Mutex<Option<Interrupt>>,
    interrupted: Notify,
}

impl ScriptedAgent {
    pub(crate) fn new(runtime: Arc<dyn ActorRuntime>, script: Script) -> Self {
        Self {
            id: ActorId::Agent(runtime.agent().id),
            runtime,
            script,
            state: Mutex::new(ActorState::Idle),
            turn: Mutex::new(None),
            heard: Mutex::new(Vec::new()),
            woken: AtomicBool::new(false),
            interrupt: Mutex::new(None),
            interrupted: Notify::new(),
        }
    }

    /// Everything it was given so far, in order.
    pub fn heard(&self) -> Vec<Envelope> {
        self.heard.lock().map(|heard| heard.clone()).unwrap_or_default()
    }

    /// Whether it was woken (`Turns::wakeup`) since it was built.
    pub fn woken(&self) -> bool {
        self.woken.load(Ordering::SeqCst)
    }

    /// Answers `request` as the script says. Returns whether it was told to
    /// stop or leave meanwhile. Stopped, it keeps its turn as an agent
    /// does, and says nothing more of it (issue 377).
    async fn respond(&self, request: &Envelope, output: &dyn EventSender) -> bool {
        let answering = Answering::to(request, self.id, self.name());
        let turn_id = TurnId::new();
        self.set_turn(Some((request.context.thread_id, turn_id)));
        self.go_to(ActorState::Planning, output).await;
        answering.send_all(vec![ActorEvent::ResponseStarted { turn_id }], output).await;
        let (events, ended) = match &self.script {
            Script::Answers(text) => {
                let message = self.message(text, turn_id);
                (
                    vec![
                        ActorEvent::CompleteMessageGenerated(message.clone()),
                        ActorEvent::TurnFinished {
                            turn_id,
                            messages: vec![message],
                            deferred: false,
                        },
                    ],
                    false,
                )
            }
            Script::Defers(text) => {
                let message = self.message(text, turn_id);
                let deferred =
                    ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: true };
                answering.send_all(vec![deferred], output).await;
                self.set_turn(None);
                self.go_to(ActorState::Idle, output).await;
                let answer = vec![
                    ActorEvent::CompleteMessageGenerated(message.clone()),
                    ActorEvent::TurnFinished { turn_id, messages: vec![message], deferred: false },
                ];
                answering.send_all(answer, output).await;
                return false;
            }
            Script::Hangs => match self.interrupted().await {
                Interrupt::Cancel => (
                    vec![ActorEvent::TurnFinished {
                        turn_id,
                        messages: Vec::new(),
                        deferred: false,
                    }],
                    false,
                ),
                Interrupt::Retry => (
                    vec![ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Retried }],
                    false,
                ),
                Interrupt::Stop => return true,
                Interrupt::Leave => {
                    (vec![ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Left }], true)
                }
            },
        };
        self.set_turn(None);
        answering.send_all(events, output).await;
        self.go_to(ActorState::Idle, output).await;
        ended
    }

    /// Its message saying `text`, of the turn `turn_id`, classified as its
    /// channel is now.
    fn message(&self, text: &str, turn_id: TurnId) -> Message {
        Message {
            role: MessageRole::Assistant,
            content: Some(text.to_string()),
            id: MessageId::new(),
            sender_id: self.id,
            sender_name: self.name().to_string(),
            turn_id: Some(turn_id),
            ..Message::new(self.runtime.channel_classification())
        }
    }

    /// Waits for the next interrupt and takes it.
    async fn interrupted(&self) -> Interrupt {
        loop {
            if let Some(interrupt) = self.take_interrupt() {
                return interrupt;
            }
            self.interrupted.notified().await;
        }
    }

    fn take_interrupt(&self) -> Option<Interrupt> {
        self.interrupt.lock().ok().and_then(|mut interrupt| interrupt.take())
    }

    fn ask(&self, interrupt: Interrupt) {
        if let Ok(mut asked) = self.interrupt.lock() {
            *asked = Some(interrupt);
        }
        self.interrupted.notify_one();
    }

    /// The turn it answers in, with the thread of the request it answers.
    fn answering(&self) -> Option<(ThreadId, TurnId)> {
        self.turn.lock().ok().and_then(|turn| *turn)
    }

    fn set_turn(&self, turn: Option<(ThreadId, TurnId)>) {
        if let Ok(mut current) = self.turn.lock() {
            *current = turn;
        }
    }

    async fn go_to(&self, state: ActorState, output: &dyn EventSender) {
        if let Ok(mut current) = self.state.lock() {
            *current = state;
        }
        let runtime = &self.runtime;
        let (session, channel) = (runtime.session_id(), runtime.channel_id());
        // In the thread of its turn, else in the line: where it stands is its own.
        let thread = self.answering().map_or(ThreadId::line(channel), |(thread, _)| thread);
        Answering::own(session, channel, thread, self.id, self.name())
            .send_all(vec![ActorEvent::StateChanged(state)], output)
            .await;
    }
}

#[async_trait]
impl Actor for ScriptedAgent {
    fn id(&self) -> ActorId {
        self.id
    }

    /// Its name as it is now, as an agent's actor tells it.
    fn name(&self) -> Name {
        self.runtime.agent().name.name.clone()
    }

    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |_| true
    }

    fn turns(&self) -> Option<&dyn Turns> {
        Some(self)
    }

    async fn run(&self, mut rx: Box<dyn EventReceiver>, tx: Box<dyn EventSender>) -> Result<()> {
        loop {
            let received = tokio::select! {
                received = rx.recv() => received,
                () = self.interrupted.notified() => {
                    // Outside a turn, only a stop or leaving ends anything.
                    if matches!(self.take_interrupt(), Some(Interrupt::Stop | Interrupt::Leave)) {
                        break;
                    }
                    continue;
                }
            };
            let Some(envelope) = received else { break };
            if let Ok(mut heard) = self.heard.lock() {
                heard.push(envelope.clone());
            }
            if matches!(envelope.event, ActorEvent::ResponseRequested { .. })
                && self.respond(&envelope, &*tx).await
            {
                break;
            }
        }
        Ok(())
    }

    fn stop(&self) {
        self.ask(Interrupt::Stop);
    }

    fn end(&self) {
        self.ask(Interrupt::Leave);
    }
}

impl Turns for ScriptedAgent {
    fn state(&self) -> ActorState {
        self.state.lock().map(|state| *state).unwrap_or(ActorState::Idle)
    }

    fn wakeup(&self) {
        self.woken.store(true, Ordering::SeqCst);
    }

    fn cancel(&self, thread: Option<ThreadId>) -> bool {
        let there = |(there, _)| thread.is_none_or(|thread| thread == there);
        let under_way = self.answering().is_some_and(there);
        if under_way {
            self.ask(Interrupt::Cancel);
        }
        under_way
    }

    fn turn_under_way(&self, thread: ThreadId) -> Option<TurnId> {
        self.answering().filter(|(there, _)| *there == thread).map(|(_, turn)| turn)
    }

    fn answering_in(&self) -> Option<ThreadId> {
        self.answering().map(|(thread, _)| thread)
    }

    fn retry_turn(&self, turn: TurnId) -> bool {
        let under_way = self.answering().map(|(_, under_way)| under_way) == Some(turn);
        if under_way {
            self.ask(Interrupt::Retry);
        }
        under_way
    }

    fn interrupt_tool_call(&self, _turn: TurnId, _call: &str, _by: String) -> bool {
        false
    }
}
