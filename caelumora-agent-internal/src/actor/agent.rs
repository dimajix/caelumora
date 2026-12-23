//! The actor of an agent run here (issue 667): its machine (`AgentMachine`), driven by the shell
//! (`shell::run`), and the steps it runs for it (`Effects`) - preparing a turn, a model call
//! (`ModelCall`), an activity, a tool's call, making a person's call.

use crate::activity::{self, ActivityFailed, ActivityProvider};
use crate::actor::doing::Doing;
use crate::actor::machine::{AgentMachine, Step, StepEnd};
use crate::actor::model_call::ModelCall;
use crate::prompt::turn_context::TURN_CONTEXT_KIND;
use crate::tool::{tool_providers, unrun_results, ToolExecutor, ToolProvider};
use crate::turn::{Turn, TurnSnapshot, TurnUnderWay};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use caelumora_agent_body::actor::agent_control::{AgentControl, Signal};
use caelumora_agent_body::actor::body::AgentBody;
use caelumora_agent_body::actor::shell::{self, Aborted, Effects};
use caelumora_agent_body::actor::Interruption;
use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_body::message::{EmitOutProcessor, PerceiveInProcessor};
use caelumora_agent_body::prompt::ContextProvider;
use caelumora_api::actor::{Actor, Turns};
use caelumora_api::component::{ComponentContainer, ComponentImpl};
use caelumora_api::function::FunctionProvider;
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider};
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::history::Heard;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::{Invoker, OperationDescription};
use caelumora_domain::question::GivenAnswers;
use caelumora_domain::tool::{ToolCall, ToolSet};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::user::UserId;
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
    /// The facets it asks its components for (issue 337).
    pub(crate) const COMPONENT_FACETS: &[TypeKey] = &[
        TypeKey::of::<dyn ContextProvider>(),
        TypeKey::of::<dyn LanguageModelClient>(),
        TypeKey::of::<dyn ModelProfileProvider>(),
        TypeKey::of::<dyn ActivityProvider>(),
        TypeKey::of::<dyn PerceiveInProcessor>(),
        TypeKey::of::<dyn EmitOutProcessor>(),
        TypeKey::of::<dyn ToolProvider>(),
        TypeKey::of::<dyn FunctionProvider>(),
    ];

    /// The defaults of its singles that none of its components provides: its
    /// `ContextProvider` is a turn's.
    pub fn component_defaults() -> ComponentConfig {
        let context = ComponentDescriptor::new(TURN_CONTEXT_KIND, TURN_CONTEXT_KIND);
        ComponentConfig { component_nodes: vec![context] }
    }

    /// The actor of the agent of `actor_runtime` in its channel, built from `components`, its
    /// personality's as the kernel built them.
    pub async fn new(
        actor_runtime: Arc<dyn ActorRuntime>,
        components: ComponentContainer,
    ) -> Result<Self> {
        let channel_id = actor_runtime.channel_id();
        let agent_id = actor_runtime.agent().id;
        // A turn stored under way is resumed (issue 75).
        let prompts = Arc::clone(actor_runtime.prompts());
        let resume = |agent_channel: &mut AgentChannel| {
            let left_open =
                agent_channel.prepare_resume(|turn| unrun_results(&prompts, &turn.work));
            if left_open > 0 {
                warn!(
                    "Agent {} in channel {}: {} approved tool calls had no result when it stopped; the model is told",
                    agent_id, channel_id, left_open
                );
            }
        };
        let body = AgentBody::build(&components, actor_runtime, resume).await?;
        let model_client = components.one::<dyn LanguageModelClient>().await?;
        let activities = components.get_all::<dyn ActivityProvider>()?;
        let emit_out_processors = components.get_all::<dyn EmitOutProcessor>()?;
        let tool_executor = Arc::new(ToolExecutor::new(tool_providers(&components)?)?);
        // An operation a person's line cannot name, warned of once (issue 645): its tools as they
        // are now - one discovered later is left out unlogged.
        for left_out in tool_executor.for_persons().left_out {
            warn!(
                "Agent {} in channel {}: a person's line cannot name its operation '{}', which it \
                 cannot tell from '{}'; it is left out of what persons may invoke",
                agent_id, channel_id, left_out.name, left_out.hidden_by
            );
        }
        let model_call = ModelCall::new(
            model_client,
            emit_out_processors,
            Arc::clone(&tool_executor),
            Arc::clone(&body.runtime),
        );

        let agent_channel = body.agent_channel.lock().await;
        let control = AgentControl::new(Doing::resuming(&agent_channel).published(&agent_channel));
        drop(agent_channel);
        Ok(AgentActor { body, model_call, activities, tool_executor, control })
    }

    /// Runs `step`, with what it reads copied into it (`Step`), and returns how it ended (issue
    /// 667): what takes long or reaches out - the tools a turn is offered and its context, a model
    /// call, an activity, a tool's call, making a person's call. It changes nothing of the agent's
    /// state: what it brings, the machine takes over (`AgentMachine::step_ended`). `aborted` tells
    /// it how it is broken off, if the machine asks (`Moved::abort`); preparing a turn is not.
    async fn run_step(&self, step: Step, aborted: Aborted, output: &dyn EventSender) -> StepEnd {
        let aborted = aborted.broken_off();
        let ran = match step {
            Step::Prepare { thread, mut agent_channel } => {
                self.prepare(&mut agent_channel, thread).await
            }
            Step::CallModel { request, turn } => {
                self.model_call.run(request, turn, aborted, output).await
            }
            Step::CarryOut { activity, thread, mut agent_channel } => {
                self.carry_out(&mut agent_channel, thread, activity, aborted).await
            }
            Step::RunCall { call, answers, turn, agent_channel } => {
                self.run_call(&call, answers.as_ref(), turn, agent_channel, aborted).await
            }
            Step::Invoke { request, by, turn } => Ok(self.invoke(&request, by, turn).await),
        };
        ran.unwrap_or_else(StepEnd::Failed)
    }

    /// Runs `call` of the turn's tool step with the `answers` to its questions, reading `turn` as
    /// it stood when the call started - on the branch of `agent_channel`, a copy of the agent's,
    /// for a call that rewrites the transcript (issue 645) -, behind the kernel's permission checks
    /// (`ToolExecutor`). The turn's end, a stop or a user interrupting it alone (issue 276) breaks
    /// it off (`aborted`): it ends with a result all the same (`Interruption`).
    async fn run_call(
        &self,
        call: &ToolCall,
        answers: Option<&GivenAnswers>,
        turn: Arc<TurnSnapshot>,
        agent_channel: Option<Box<AgentChannel>>,
        aborted: impl Future<Output = Interruption>,
    ) -> Result<StepEnd> {
        let executor = &self.tool_executor;
        let (result, changes) = match agent_channel {
            Some(mut agent_channel) => {
                let under_way = TurnUnderWay::of_step(
                    &mut agent_channel,
                    Some(turn.thread()),
                    Arc::clone(&self.body.runtime),
                )?;
                let branch = under_way.branch();
                let view = Turn::new(turn, &*self.body.runtime).on_branch(&branch);
                executor.execute(call, answers, &view, aborted).await
            }
            None => {
                let view = Turn::new(turn, &*self.body.runtime);
                executor.execute(call, answers, &view, aborted).await
            }
        };
        Ok(StepEnd::CallDone { result, changes })
    }

    /// The call the person `by` asks for by `request` (`CommandRequested`, issue 645), made and
    /// admitted in the call turn `turn` (`ToolExecutor::invoked`) as what the person may invoke is
    /// offered there (`ToolExecutor::tool_sets`), which the turn keeps - as a model's turn keeps
    /// what it was offered, by which its calls find their tools as they run -, and the agent's
    /// message that carries it, said as a model's answer with calls is: the agent's, in its turn,
    /// labelled as the turn is. Its result comes with the turn's tool step.
    async fn invoke(&self, request: &Envelope, by: UserId, turn: Arc<TurnSnapshot>) -> StepEnd {
        let ActorEvent::CommandRequested { command, args, .. } = &request.event else {
            return StepEnd::Failed(anyhow!("a call turn begun for no request of a call"));
        };
        let turn = Turn::new(turn, &*self.body.runtime);
        let executor = &self.tool_executor;
        let tool_sets = executor.tool_sets(&turn.situation(), &Invoker::Person(by)).await;
        let admitted = executor.invoked(command, args, by, &tool_sets, &turn).await;
        let message = Message {
            id: MessageId::new(),
            sender_id: ActorId::Agent(turn.situation().agent_id()),
            sender_name: turn.agent_name().to_string(),
            role: MessageRole::Assistant,
            content: None,
            tool_calls: vec![admitted.tool_call.clone()],
            turn_id: Some(turn.turn_id()),
            ..Message::new(turn.situation().label())
        };
        StepEnd::Invoked { tool_sets, message: Box::new(message), admitted: Box::new(admitted) }
    }

    /// Prepares the new turn under way in `thread` of `agent_channel`, a copy of the agent's: the
    /// tools its providers offer for its work, as judged for whoever asked, in the channel as the
    /// turn begins (issue 290), and its context, assembled as it is once they are offered
    /// (`ContextProvider`). Fails without a channel, which happens only while it is being torn
    /// down, or where a context provider that fails closed fails: the turn never starts.
    async fn prepare(&self, agent_channel: &mut AgentChannel, thread: ThreadId) -> Result<StepEnd> {
        let turn =
            TurnUnderWay::of_step(agent_channel, Some(thread), Arc::clone(&self.body.runtime))?;
        let situation = turn.situation();
        let tool_sets = self.tool_executor.tool_sets(&situation, &Invoker::Model).await;
        let offered = situation.offered(&tool_sets);
        let assembled = self.body.current_context(&offered, turn.agent_channel()).await;
        let (parts, knowledge) = assembled?;
        Ok(StepEnd::Prepared { tool_sets, parts, knowledge })
    }

    /// Carries out the activity at `activity` for the turn under way in `thread` of
    /// `agent_channel`, a copy of the agent's (issues 284, 645): its operation, invoked by the
    /// agent on the turn's branch (`activity::carry_out`). The turn's end breaks it off
    /// (`aborted`), as it breaks off a model call, and a stop leaves it to be carried out again as
    /// the turn resumes.
    async fn carry_out(
        &self,
        agent_channel: &mut AgentChannel,
        thread: ThreadId,
        activity: usize,
        aborted: impl Future<Output = Interruption>,
    ) -> Result<StepEnd> {
        let turn =
            TurnUnderWay::of_step(agent_channel, Some(thread), Arc::clone(&self.body.runtime))?;
        let component = &self.activities[activity];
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
            carried_out = activity::carry_out(&*component.facet, &turn) => {
                let output = carried_out.map_err(ActivityFailed).with_context(|| {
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
                ActorEvent::InquiryDecided { .. }
                    | ActorEvent::InquiryAnswered { .. }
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

    /// The operations of its tools a person may invoke (issue 645), as a line can tell them apart.
    fn commands(&self) -> Vec<OperationDescription> {
        self.tool_executor.for_persons().kept
    }

    async fn heard(&self) -> Option<Heard> {
        Some(self.body.agent_channel.lock().await.state().heard.clone())
    }

    fn turns(&self) -> Option<&dyn Turns> {
        Some(self)
    }

    /// Its machine (`AgentMachine`, issue 667), driven by the shell (`shell::run`), which runs its
    /// steps here (`Effects`) and takes the signals its control holds (`AgentControl`) first.
    async fn run(&self, rx: Box<dyn EventReceiver>, output: Box<dyn EventSender>) -> Result<()> {
        let mut agent_channel = self
            .body
            .agent_channel
            .try_lock()
            .map_err(|_| anyhow!("AgentActor {} already running", self.id()))?;

        info!("AgentActor {} is starting", self.id());
        let stale = self.body.stale_threads(&agent_channel).await;
        let mut machine =
            AgentMachine::new(&self.body, &self.activities, &self.control, &mut agent_channel);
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
        let work_runtime = runtime.work(&work);
        let situation = self.body.situation(&work, &*work_runtime, thread, &state);
        self.tool_executor.tool_sets(&situation, &Invoker::Model).await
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
