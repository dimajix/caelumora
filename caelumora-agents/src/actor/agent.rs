//! The actor of an agent run here (issue 667): its machine (`AgentMachine`), driven by the shell
//! (`shell::run`), and the steps it runs for it (`Effects`) - preparing a turn, a model call
//! (`ModelCall`), an activity, a tool's call, a command.

use super::agent_control::{AgentControl, Published, Signal};
use super::body::AgentBody;
use super::doing::Doing;
use super::machine::{AgentMachine, Step, StepEnd};
use super::model_call::ModelCall;
use super::shell::{self, Aborted, Effects};
use crate::activity::ActivityProvider;
use crate::command::AgentCommand;
use crate::message::{EmitOutProcessor, PerceiveInProcessor};
use crate::prompt::ContextProvider;
use crate::tool::Interruption;
use crate::tool::{unrun_result, ToolExecutor, ToolProvider};
use crate::turn::{Turn, TurnSnapshot};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Turns};
use caelumora_api::command::CommandProvider;
use caelumora_api::component::ComponentImpl;
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider};
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::course::Unrun;
use caelumora_domain::history::Heard;
use caelumora_domain::question::Answers;
use caelumora_domain::tool::{ToolCall, ToolResultStatus, ToolSet};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use futures::stream::{self, BoxStream};
use futures::StreamExt;
use std::future::Future;
use std::sync::Arc;
use tracing::{debug, info, warn};

#[derive(Debug)]
pub(crate) struct AgentActor {
    /// What it is in the channel, as every agent is (issue 355): who it is,
    /// in whose name it acts, its state there, how it hears, its commands,
    /// and where it stands (issue 363).
    body: AgentBody,

    // Components
    /// How it asks its model, what the model produces made its own (issue 686).
    model_call: ModelCall,
    /// What it does of its own accord before a model call - compacting its
    /// context -, in the order of its components (issue 464).
    activities: Vec<ComponentImpl<dyn ActivityProvider>>,
    /// Runs the agent's tool calls with the tools of its components, behind the kernel's permission
    /// checks (issues 127, 280) - shared with its model call, which admits the calls the model
    /// makes.
    tool_executor: Arc<ToolExecutor>,
    /// What controls it from outside its task: what it publishes of itself, and the signals the
    /// methods of `Actor` and `Turns` leave for it (issue 667).
    control: AgentControl,
}

impl AgentActor {
    /// The facets it asks its components for (issue 337) - its commands
    /// through its body.
    pub(crate) const COMPONENT_FACETS: &[TypeKey] = &[
        TypeKey::of::<dyn ContextProvider>(),
        TypeKey::of::<dyn LanguageModelClient>(),
        TypeKey::of::<dyn ModelProfileProvider>(),
        TypeKey::of::<dyn ActivityProvider>(),
        TypeKey::of::<dyn PerceiveInProcessor>(),
        TypeKey::of::<dyn EmitOutProcessor>(),
        TypeKey::of::<dyn ToolProvider>(),
        TypeKey::of::<dyn CommandProvider<dyn AgentCommand>>(),
    ];

    /// The actor of the agent of `actor_runtime` (issue 516), built from its personality, in
    /// its channel.
    pub(crate) async fn new(actor_runtime: Arc<dyn ActorRuntime>) -> Result<Self> {
        let channel_id = actor_runtime.channel_id();
        let agent_id = actor_runtime.agent().id;
        // A turn stored under way is resumed (issue 75).
        let prompts = Arc::clone(actor_runtime.prompts());
        let resume = |state: &mut AgentChannelState| {
            // In the variant each turn was begun with.
            let left_open = state.prepare_resume(|turn, status| {
                let texts = turn.work.context.frame.profile.texts(&prompts);
                match status {
                    ToolResultStatus::Interrupted => unrun_result(&texts, &Unrun::CutOff),
                    _ => unrun_result(&texts, &Unrun::NotExecuted),
                }
            });
            if left_open > 0 {
                warn!(
                    "Agent {} in channel {}: {} approved tool calls had no result when it stopped; the model is told",
                    agent_id, channel_id, left_open
                );
            }
        };
        let (body, components) = AgentBody::build(
            Self::COMPONENT_FACETS,
            &ComponentConfig::default(),
            actor_runtime,
            resume,
        )
        .await?;
        let model_client = components.one::<dyn LanguageModelClient>().await?;
        let activities = components.get_all::<dyn ActivityProvider>()?;
        let emit_out_processors = components.get_all::<dyn EmitOutProcessor>()?;
        let tool_executor = Arc::new(ToolExecutor::new(
            components.get_all::<dyn ToolProvider>()?,
            Arc::clone(&body.runtime),
        )?);
        let model_call = ModelCall::new(
            model_client,
            emit_out_processors,
            Arc::clone(&tool_executor),
            Arc::clone(&body.runtime),
        );

        let state = body.state.lock().await;
        let control = AgentControl::new(Published::of(&Doing::resuming(&state), &state));
        drop(state);
        Ok(AgentActor { body, model_call, activities, tool_executor, control })
    }

    /// Runs `step`, with what it reads copied into it (`Step`), and returns how it ended (issue
    /// 667): what takes long or reaches out - the tools a turn is offered and its context, a model
    /// call, an activity, a tool's call, a command. It changes nothing of the agent's state: what
    /// it brings, the machine takes over (`AgentMachine::step_ended`). `aborted` tells it how it is
    /// broken off, if the machine asks (`Moved::abort`); preparing a turn and carrying out a
    /// command are not.
    async fn run_step(&self, step: Step, aborted: Aborted, output: &dyn EventSender) -> StepEnd {
        let aborted = aborted.broken_off();
        let ran = match step {
            Step::Prepare { thread, mut state } => self.prepare(&mut state, thread).await,
            Step::CallModel { request, turn } => {
                self.model_call.run(request, turn, aborted, output).await
            }
            Step::CarryOut { activity, thread, mut state } => {
                self.carry_out(&mut state, thread, activity, aborted).await
            }
            Step::Command { request, mut state } => {
                Ok(StepEnd::CommandDone(self.body.execute_command(&mut state, &request).await))
            }
            Step::RunCall { call, answers, turn, .. } => {
                Ok(self.run_call(&call, answers.as_ref(), turn, aborted).await)
            }
        };
        ran.unwrap_or_else(StepEnd::Failed)
    }

    /// Runs `call` of the turn's tool step with the `answers` to its questions,
    /// reading `turn` as it stood when the call started, behind the kernel's permission checks
    /// (`ToolExecutor`). The turn's end, a stop or a user interrupting it alone (issue 276) breaks
    /// it off (`aborted`): it ends with a result all the same (`Interruption`).
    async fn run_call(
        &self,
        call: &ToolCall,
        answers: Option<&Answers>,
        turn: Arc<TurnSnapshot>,
        aborted: impl Future<Output = Interruption>,
    ) -> StepEnd {
        let turn = Turn::new(turn, &*self.body.runtime);
        let (result, changes) = self.tool_executor.execute(call, answers, &turn, aborted).await;
        StepEnd::CallDone { result, changes }
    }

    /// Prepares the new turn under way in `thread` of `state`, a copy of the agent's: the tools its
    /// providers offer for its work, as judged for whoever asked, in the channel as the turn begins
    /// (issue 290), and its context, assembled as it is once they are offered (`ContextProvider`).
    /// Fails without a channel, which happens only while it is being torn down, or where a context
    /// provider that fails closed fails: the turn never starts.
    async fn prepare(&self, state: &mut AgentChannelState, thread: ThreadId) -> Result<StepEnd> {
        let turn = self.body.turn_under_way(state, Some(thread))?;
        let situation = turn.situation();
        let tool_sets = self.tool_executor.tool_sets(&situation).await;
        let offered = situation.offered(&tool_sets);
        let assembled = self.body.current_context(&offered, turn.agent_channel_state()).await;
        let (parts, knowledge) = assembled?;
        Ok(StepEnd::Prepared { tool_sets, parts, knowledge })
    }

    /// Carries out the activity at `activity` for the turn under way in `thread` of `state`, a copy
    /// of the agent's (issue 284). The turn's end breaks it off (`aborted`), as it breaks off a
    /// model call, and a stop leaves it to be carried out again as the turn resumes.
    async fn carry_out(
        &self,
        state: &mut AgentChannelState,
        thread: ThreadId,
        activity: usize,
        aborted: impl Future<Output = Interruption>,
    ) -> Result<StepEnd> {
        let turn = self.body.turn_under_way(state, Some(thread))?;
        let component = &self.activities[activity];
        let (view, branch) = (turn.view(), turn.branch());
        tokio::select! {
            biased;
            _ = aborted => {
                info!(
                    "Interrupting agent {} {}, {}",
                    self.id(),
                    turn.agent_name(),
                    component.activity()
                );
                Ok(StepEnd::Interrupted)
            }
            carried_out = component.carry_out(&view, &branch) => {
                let output = carried_out.with_context(|| {
                    format!("component '{}' failed at {}", component.id, component.activity())
                })?;
                Ok(StepEnd::ActivityDone { activity, output })
            }
        }
    }
}

/// The actor runs its machine's steps: one step of a turn at a time, the calls of a tool step at
/// once where they do not conflict.
impl<'m> Effects<AgentMachine<'m>> for AgentActor {
    fn run<'a>(
        &'a self,
        step: Step,
        aborted: Aborted,
        output: &'a dyn EventSender,
    ) -> BoxStream<'a, StepEnd> {
        stream::once(self.run_step(step, aborted, output)).boxed()
    }
}

#[async_trait]
impl Actor for AgentActor {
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
                ActorEvent::ApprovalGranted(_)
                    | ActorEvent::ApprovalDenied(_)
                    | ActorEvent::ApprovalTimedOut(_)
                    | ActorEvent::QuestionAnswered { .. }
                    | ActorEvent::QuestionDeclined { .. }
                    | ActorEvent::CompleteMessageGenerated(_)
                    | ActorEvent::MessageModified(_)
                    | ActorEvent::MessageRevoked { .. }
                    | ActorEvent::MessageReclassified { .. }
                    | ActorEvent::RetryRequested { .. }
                    | ActorEvent::ResponseRequested { .. }
                    | ActorEvent::GivenToRead { .. }
                    | ActorEvent::CommandRequested { .. }
                    | ActorEvent::ParticipantJoined { .. }
                    | ActorEvent::ParticipantLeft { .. }
            )
        }
    }

    fn components(&self) -> ComponentConfig {
        self.body.components()
    }

    fn commands(&self) -> Vec<CommandDescription> {
        self.body.commands()
    }

    async fn heard(&self) -> Option<Heard> {
        Some(self.body.state.lock().await.heard.clone())
    }

    fn turns(&self) -> Option<&dyn Turns> {
        Some(self)
    }

    /// Its machine (`AgentMachine`, issue 667), driven by the shell (`shell::run`), which runs its
    /// steps here (`Effects`) and takes the signals its control holds (`AgentControl`) first.
    async fn run(&self, rx: Box<dyn EventReceiver>, output: Box<dyn EventSender>) -> Result<()> {
        let mut state = self
            .body
            .state
            .try_lock()
            .map_err(|_| anyhow!("AgentActor {} already running", self.id()))?;

        info!("AgentActor {} is starting", self.id());
        let stale = self.body.stale_threads(&state).await;
        let mut machine =
            AgentMachine::new(&self.body, &self.activities, &self.control, &mut state);
        let first = machine.start(&stale);
        shell::run(machine, first, self, &self.body, &self.control, rx, &*output).await;
        info!("AgentActor {} has finished", self.id());
        Ok(())
    }

    async fn tool_sets(&self) -> Vec<ToolSet> {
        // As a turn would be offered them now, in the agent's own name: who
        // will ask is not known yet. Its state is the one stored - the run
        // loop holds the one it works with.
        let runtime = &self.body.runtime;
        let state = match runtime.load_channel_state().await {
            Ok(state) => state,
            Err(e) => {
                warn!("Cannot read the state of agent {} in its channel for the tools it would be offered: {e}", self.id());
                return Vec::new();
            }
        };
        // As the agent's own, nobody having asked, in its channel's line, as the channel names what
        // is of no thread: the caller names none, and no tool offered reads it (issue 602).
        let at = self.body.own(ThreadId::line(runtime.channel_id())).event_context;
        let work =
            Work::new(at, None, runtime.channel_classification(), runtime.session_time_zone());
        let thread = work.event_context.thread_id;
        self.tool_executor.tool_sets(&self.body.situation(&work, thread, &state)).await
    }

    fn stop(&self) {
        info!("Stopping agent {} {}: its channel stops", self.id(), self.body.scoped_name());
        self.control.signal(Signal::Stop);
    }

    fn end(&self) {
        info!("Stopping agent {} {}: it left the channel", self.id(), self.body.scoped_name());
        self.control.signal(Signal::End);
    }
}

impl Turns for AgentActor {
    fn state(&self) -> ActorState {
        self.control.standing()
    }

    fn wakeup(&self) {
        // Called for every agent on every user message, sleeping or not.
        debug!("Waking up agent {} {}", self.id(), self.body.scoped_name());
        self.control.signal(Signal::Wakeup);
    }

    fn turn_under_way(&self, thread: ThreadId) -> Option<TurnId> {
        self.control.turn_under_way(thread)
    }

    fn answering_in(&self) -> Option<ThreadId> {
        self.control.answering_in()
    }

    fn retry_turn(&self, turn: TurnId) -> bool {
        let hit = self.control.signal(Signal::Retry(turn));
        match hit {
            true => info!(
                "Agent {} {} gives its turn {} up: its answer is asked for again",
                self.id(),
                self.body.scoped_name(),
                turn
            ),
            false => debug!(
                "Agent {} {}: turn {} is not under way, nothing to answer again",
                self.id(),
                self.body.scoped_name(),
                turn
            ),
        }
        hit
    }

    fn interrupt_tool_call(&self, turn: TurnId, call: &str, by: String) -> bool {
        let hit = self.control.signal(Signal::InterruptCall { turn, call: call.to_string(), by });
        match hit {
            true => info!(
                "Agent {} {}: tool call {} of turn {} is interrupted on its own",
                self.id(),
                self.body.scoped_name(),
                call,
                turn
            ),
            false => debug!(
                "Agent {} {}: tool call {} of turn {} does not run, nothing to interrupt",
                self.id(),
                self.body.scoped_name(),
                call,
                turn
            ),
        }
        hit
    }

    fn cancel(&self, thread: Option<ThreadId>) -> bool {
        info!(
            "Cancelling agent {} {} in {}",
            self.id(),
            self.body.scoped_name(),
            thread.map_or("every thread".to_string(), |thread| format!("thread {thread}"))
        );
        self.control.signal(Signal::Cancel(thread))
    }
}
