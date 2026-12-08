//! The actor of an agent run here (issue 667): the shell of its machine (`AgentMachine`), which
//! carries out what each move asks and runs the steps of its turns - preparing a turn, a model
//! call, an activity, a tool's call.

use super::agent_control::{AgentControl, Published, Signal};
use super::body::AgentBody;
use super::machine::{AgentMachine, Doing, Input, Moved, Next, Step, StepEnd};
use crate::activity::ActivityProvider;
use crate::command::AgentCommand;
use crate::message::apply_stage_processors;
use crate::message::{EmitOutProcessor, PerceiveInProcessor};
use crate::prompt::ContextProvider;
use crate::tool::Interruption;
use crate::tool::{cut_off_result, not_executed_result, ToolExecutor, ToolProvider};
use crate::turn::{ModelRequest, Turn, TurnSnapshot};
use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use caelumora_api::actor::Actor;
use caelumora_api::command::CommandProvider;
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::agent_span;
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider};
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::Visibility;
use caelumora_domain::history::Heard;
use caelumora_domain::message::{Message, MessageEvent};
use caelumora_domain::question::Answers;
use caelumora_domain::tool::{ToolCall, ToolResultStatus, ToolSet};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use futures::future;
use std::future::Future;
use std::mem;
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::{debug, info, warn, Instrument, Span};

/// What fails a call of the model whose attachments given along cannot be read.
const GIVEN_ALONG: &str = "an attachment the model is to be given cannot be read";

#[derive(Debug)]
pub(crate) struct AgentActor {
    /// What it is in the channel, as every agent is (issue 355): who it is,
    /// in whose name it acts, its state there, how it hears, its commands,
    /// and where it stands (issue 363).
    body: AgentBody,

    // Components
    /// The model it talks to: exactly one (issue 130).
    model_client: ComponentImpl<dyn LanguageModelClient>,
    /// What it does of its own accord before a model call - compacting its
    /// context -, in the order of its components (issue 464).
    activities: Vec<ComponentImpl<dyn ActivityProvider>>,
    emit_out_processors: Vec<ComponentImpl<dyn EmitOutProcessor>>,
    /// Runs the agent's tool calls with the tools of its components, behind the kernel's permission
    /// checks (issues 127, 280).
    tool_executor: ToolExecutor,
    /// What controls it from outside its task: what it publishes of itself, and the signals the
    /// methods of `Actor` leave for it (issue 667).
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
                    ToolResultStatus::Interrupted => cut_off_result(&texts),
                    _ => not_executed_result(&texts),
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
        let tool_executor = ToolExecutor::new(
            components.get_all::<dyn ToolProvider>()?,
            Arc::clone(&body.runtime),
        )?;

        let state = body.state.lock().await;
        let control = AgentControl::new(Published::of(&Doing::resuming(&state), &state));
        drop(state);
        Ok(AgentActor {
            body,
            model_client,
            activities,
            emit_out_processors,
            tool_executor,
            control,
        })
    }

    /// A message as it leaves the agent, through the emit processors - a
    /// complete one to be said, a partial one only shown. `None` if the
    /// processors dropped it.
    ///
    /// # Errors
    /// What a processor that fails closed reports: an error of the turn, which gives it up (issue
    /// 557) - one that fails open is left out (`apply_stage_processors`).
    async fn respond(&self, message: Message) -> Result<Option<Message>> {
        let mut output = apply_stage_processors(&self.emit_out_processors, vec![message]).await?;
        Ok((!output.is_empty()).then(|| output.remove(0)))
    }

    /// Runs `step`, with what it reads copied into it (`Step`), and returns how it ended (issue
    /// 667): what takes long or reaches out - the tools a turn is offered and its context, a model
    /// call, an activity, a tool's call, a command. It changes nothing of the agent's state: what
    /// it brings, the machine takes over (`AgentMachine::step_ended`). `aborted` tells it how it is
    /// broken off, if the machine asks (`Moved::abort`); preparing a turn and carrying out a
    /// command are not.
    async fn run_step(
        &self,
        step: Step,
        aborted: oneshot::Receiver<Interruption>,
        output: &dyn EventSender,
    ) -> StepEnd {
        let aborted = broken_off(aborted);
        let ran = match step {
            Step::Prepare { thread, mut state } => self.prepare(&mut state, thread).await,
            Step::CallModel { request, turn } => {
                self.call_model(request, turn, aborted, output).await
            }
            Step::CarryOut { activity, thread, mut state } => {
                self.carry_out(&mut state, thread, activity, aborted).await
            }
            Step::Command { request, mut state } => {
                Ok(StepEnd::CommandDone(self.body.execute_command(&mut state, &request).await))
            }
            Step::RunCall { index, call, answers, turn } => {
                Ok(self.run_call(index, &call, answers.as_ref(), turn, aborted).await)
            }
        };
        ran.unwrap_or_else(StepEnd::Failed)
    }

    /// Runs the call at `index` of the turn's tool step with the `answers` to its questions,
    /// reading `turn` as it stood when the call started, behind the kernel's permission checks
    /// (`ToolExecutor`). The turn's end, a stop or a user interrupting it alone (issue 276) breaks
    /// it off (`aborted`): it ends with a result all the same (`Interruption`).
    async fn run_call(
        &self,
        index: usize,
        call: &ToolCall,
        answers: Option<&Answers>,
        turn: Arc<TurnSnapshot>,
        aborted: impl Future<Output = Interruption>,
    ) -> StepEnd {
        let turn = Turn::new(turn, &*self.body.runtime);
        let (result, changes) = self.tool_executor.execute(call, answers, &turn, aborted).await;
        StepEnd::CallDone { index, result, changes }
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

    /// Asks the model of the turn `turn`, copied as the call started, with `request` - the turn's
    /// context: prompt parts, a planning nudge among them if `planning` is wired in, and the tools
    /// the turn began with (issue 137) -, the content of the attachments given along loaded first
    /// (`Turn::load_attachments`), and shows its partials as they stream. What the model produces
    /// is derived from what it is given along: classified as the turn is once it has seen it - its
    /// copy sees it -, its calls admitted so (issue 282). The turn sees it with the answer: a call
    /// broken off raises no label. The stream ends at the first complete message.
    ///
    /// A message is "final" (shown to the user as the answer) exactly when it isn't part of
    /// executing an in-progress plan (`Turn::internal`: not yet at the final answer) -
    /// ordinary tool calls, pre-plan research, and the `create_plan` call itself are all shown like
    /// any other message, same as a personality with no planning capability at all. Anything
    /// internal instead gets `IntermediatePartialGenerated`/`IntermediateMessageGenerated` instead
    /// of the `Partial`/`Complete` variants: kept in the transcript and the history like every
    /// message (issues 258, 260), but heard by no other participant and not part of the answer.
    async fn call_model(
        &self,
        request: ModelRequest,
        turn: Arc<TurnSnapshot>,
        aborted: impl Future<Output = Interruption>,
        output: &dyn EventSender,
    ) -> Result<StepEnd> {
        use futures::stream::TryStreamExt;
        tokio::pin!(aborted);
        let ModelRequest { mut messages, tools } = request;
        let turn = Turn::new(turn, &*self.body.runtime);
        let seen = turn.load_attachments(&mut messages).await.context(GIVEN_ALONG)?;
        let turn = turn.seeing(&seen);
        let visibility = self.body.reasoning_visibility();
        let initiator = turn.situation().initiator();
        let mut response = self.model_client.chat_completion(initiator, &messages, &tools).await;
        loop {
            // Breaking it off wins over the next chunk, and returning drops the stream - and with
            // it the request to the model.
            let next = tokio::select! {
                biased;
                _ = &mut aborted => {
                    info!("Interrupting the model call of agent {} {}", self.id(), turn.agent_name());
                    return Ok(StepEnd::Interrupted);
                }
                next = response.try_next() => next.context("Error during the model's stream")?,
            };
            let Some(event) = next else { break };
            match event {
                MessageEvent::Partial(mut message) => {
                    stamp(&mut message, &turn, visibility);
                    if let Some(message) = self.respond(message).await? {
                        turn.show(message, output).await?;
                    }
                }
                MessageEvent::Complete(mut message) => {
                    stamp(&mut message, &turn, visibility);
                    // Labelled again as it left the emit processors, so that the calls that run
                    // carry what their tools declare.
                    let Some(mut message) = self.respond(message).await? else {
                        return Ok(StepEnd::Answered { message: None, admitted: Vec::new(), seen });
                    };
                    label(&mut message, &turn, visibility);
                    let mut admitted = Vec::with_capacity(message.tool_calls.len());
                    for call in &mut message.tool_calls {
                        admitted.push(self.tool_executor.admit(call, &turn).await);
                    }
                    return Ok(StepEnd::Answered { message: Some(message), admitted, seen });
                }
            }
        }
        Ok(StepEnd::StreamEnded { seen })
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

    /// Waits, between turns, for what reaches the agent, and takes it in with everything queued
    /// behind it (`take_in`); what waits for a turn that waits it does not take (issue 602). The
    /// signals left meanwhile are taken first (`carry_out_signals`): the channel wakes a sleeping
    /// agent before it delivers the message that asks it. `None` once a signal is left in its
    /// control instead of an event (`AgentControl::signalled`): it comes first.
    async fn wait(
        &self,
        machine: &mut AgentMachine<'_>,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
        span: &Span,
    ) -> Option<Input> {
        let waiting = machine.waiting();
        let takes = |envelope: &Envelope| !self.body.waits_with_turn(envelope, &waiting);
        let received = tokio::select! {
            biased;
            () = self.control.signalled() => return None,
            received = rx.recv_matching(&takes) => received,
        };
        let signals = self.control.take();
        let (_, told) = self.carry_out_signals(machine, signals, rx, output, span).await;
        self.log_untold(told, span);
        let Some(received) = received else { return Some(Input::Closed) };
        Some(self.take_in(machine, received, rx).await)
    }

    /// Takes in what the inbox holds already between turns, without waiting - the rest of a batch
    /// a command ended (issue 269) -, as `take_in` takes it in; nothing if nothing waits.
    async fn take_in_queued(
        &self,
        machine: &mut AgentMachine<'_>,
        rx: &mut Box<dyn EventReceiver>,
    ) -> Input {
        match self.body.next_between_turns(rx, &machine.waiting()).await {
            Some(next) => self.take_in(machine, next, rx).await,
            None => Input::TakenIn(Box::default()),
        }
    }

    /// Takes in `received` and everything queued behind it, up to a command, which is carried out
    /// where it came (`AgentBody::take_in`, issues 222, 269), the turns that wait in `machine`
    /// waiting. Who left while a turn waits for a person is noted as between turns - after the
    /// step's results, where it may stand (`AgentChannelState::note_announced`) -, before they are
    /// taken off the questions.
    async fn take_in(
        &self,
        machine: &mut AgentMachine<'_>,
        received: Envelope,
        rx: &mut Box<dyn EventReceiver>,
    ) -> Input {
        let waiting = machine.waiting();
        let state = machine.state();
        let taken = self.body.take_in(state, received, rx, &waiting).await;
        if let Some(settling) = &taken.settled {
            if matches!(settling.event, ActorEvent::ParticipantLeft { .. }) {
                self.body.take_in_said(state, settling.clone()).await;
            }
            state.heard = rx.heard();
        }
        Input::TakenIn(Box::new(taken))
    }

    /// Carries out what `moved` leaves to do, in its order - commit what a turn staged, store,
    /// tell, drop what the turn it ended answered -; what comes next and what it breaks off its
    /// caller takes out before. Fails as telling fails, after what it carried out.
    async fn carry_out_moved(
        &self,
        machine: &mut AgentMachine<'_>,
        moved: Moved,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
        span: &Span,
    ) -> Result<()> {
        let Moved { committed, store, mut told, drop_answered, .. } = moved;
        for staged in committed {
            staged.commit().instrument(span.clone()).await;
        }
        if store {
            self.body.store(machine.state()).await;
        }
        let sent = told.send(output).await;
        if let Some((thread, initiator)) = drop_answered {
            self.body.drop_answered(machine.state(), thread, initiator, rx).await;
            self.body.store(machine.state()).await;
        }
        sent
    }

    /// Carries out `signals`, taken from its control (`AgentControl::take`), in order, each decided
    /// by its machine (`AgentMachine::on_signal`) - and returns how the step that runs is to be
    /// broken off, if one asks, and how telling failed, if it did.
    async fn carry_out_signals(
        &self,
        machine: &mut AgentMachine<'_>,
        signals: Vec<Signal>,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
        span: &Span,
    ) -> (Option<Interruption>, Result<()>) {
        let (mut abort, mut told) = (None, Ok(()));
        for signal in signals {
            let mut moved = span.in_scope(|| machine.on_signal(signal));
            abort = abort.or(moved.abort.take());
            let carried_out = self.carry_out_moved(machine, moved, rx, output, span).await;
            told = told.and(carried_out);
        }
        (abort, told)
    }

    /// Logs that what was `told` could not be sent, where no turn pays for it.
    fn log_untold(&self, told: Result<()>, span: &Span) {
        if let Err(e) = told {
            span.in_scope(|| warn!("Agent {} cannot tell what it did: {:#}", self.id(), e));
        }
    }

    /// Runs `step` (`run_step`) and takes the signals left meanwhile (`carry_out_signals`): what
    /// they ask is carried out at once, and one that breaks the step off tells it how - at once
    /// if `aborted`, a signal taken before it started: it ends as broken off then, a call with a
    /// result all the same (issue 20).
    async fn run_step_signalled(
        &self,
        machine: &mut AgentMachine<'_>,
        step: Step,
        aborted: Option<Interruption>,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
        span: &Span,
    ) -> StepEnd {
        let (abort, broken) = oneshot::channel();
        let mut abort = Some(abort);
        let send = |abort: &mut Option<oneshot::Sender<Interruption>>, why| {
            // Ended meanwhile, the step needs it no more.
            if let Some(abort) = abort.take() {
                let _ = abort.send(why);
            }
        };
        if let Some(why) = aborted {
            send(&mut abort, why);
        }
        let ran = self.run_step(step, broken, output).instrument(span.clone());
        tokio::pin!(ran);
        loop {
            tokio::select! {
                biased;
                () = self.control.signalled() => {
                    let signals = self.control.take();
                    let carried_out = self.carry_out_signals(machine, signals, rx, output, span);
                    let (why, told) = carried_out.await;
                    self.log_untold(told, span);
                    if let Some(why) = why {
                        send(&mut abort, why);
                    }
                }
                end = &mut ran => return end,
            }
        }
    }
}

/// How the step that runs is broken off, once its shell sends it (`Moved::abort`); never while
/// it does not.
async fn broken_off(aborted: oneshot::Receiver<Interruption>) -> Interruption {
    match aborted.await {
        Ok(why) => why,
        Err(_) => future::pending().await,
    }
}

/// Makes `message` of the model the agent's: its sender, its turn (issue 235) - partial ones too,
/// which the turn never keeps - its labels (`label`), and whether it is internal - part of
/// executing a plan (`Turn::internal`); the final answer after the last step is not, and
/// must reach the user live. `reasoning_visibility` as for `label`.
fn stamp(message: &mut Message, turn: &Turn, reasoning_visibility: Visibility) {
    message.sender_name = turn.agent_name().to_string();
    message.sender_id = ActorId::Agent(turn.situation().agent_id());
    message.turn_id = Some(turn.turn_id());
    label(message, turn, reasoning_visibility);
    message.internal = turn.internal();
}

/// Labels `message` and its parts (issues 54, 61, 133). The message is
/// classified as the turn's channel - every message of the agent's
/// model passes here, partial and complete, before it goes anywhere.
/// Every tool call gets the labels its tool declares now, so that the call
/// and its result are published by what applied at the time of the call; a
/// call of an unknown tool is public: it fails, and its failure hides
/// nothing.
///
/// The reasoning is the owner's (`Visibility::Owner`) if the personality says so
/// (`reasoning_visibility`), or once the turn saw the agent's private knowledge - not because of a
/// call it leads to, or a tool the agent could call, whose arguments are the owner's (issue 628).
/// The message carries the turn's label, as everything the agent derives does (issues 133, 168):
/// the join of what the turn has seen, knowledge read from other channels included, at most the
/// channel's classification. The tools are those the turn began with, which the model was offered
/// (issue 137).
fn label(message: &mut Message, turn: &Turn, reasoning_visibility: Visibility) {
    for call in &mut message.tool_calls {
        let declared = turn.situation().tools().find(|t| t.name == call.function_name);
        call.visibility = declared.map(|t| t.visibility).unwrap_or_default();
        call.presentation = declared.map(|t| t.presentation).unwrap_or_default();
    }
    // What the model produces is derived from what the turn has seen - what its call was given
    // along included, which the call's copy of the turn has seen -: it carries the turn's label, at
    // most the channel's classification as the turn began with it (issue 168).
    message.classification = turn.situation().label();

    let owners = !reasoning_visibility.is_channel() || turn.saw_private_knowledge();
    message.reasoning_visibility = if owners { Visibility::Owner } else { Visibility::Channel };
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

    /// The shell of its machine (`AgentMachine`, issue 667): carries out what each move leaves to
    /// do (`Moved`), always in one order - commit what a turn staged, store, tell -, then what
    /// comes next (`Next`): the next move, a step, taking in what was said while a turn worked or
    /// what the inbox holds already, or waiting for what reaches the agent. The signals its control
    /// holds (`AgentControl`) come first, before what comes next and before what it takes in - also
    /// while a step runs, which a signal may break off: `cancel`, `stop` and `end` go past the
    /// events. What could not be told costs the turn under way, which is given up; between turns it
    /// is logged only.
    async fn run(
        &self,
        mut rx: Box<dyn EventReceiver>,
        output: Box<dyn EventSender>,
    ) -> Result<()> {
        let mut state = self
            .body
            .state
            .try_lock()
            .map_err(|_| anyhow!("AgentActor {} already running", self.id()))?;

        info!("AgentActor {} is starting", self.id());
        let stale = self.body.stale_threads(&state).await;
        let mut machine =
            AgentMachine::new(&self.body, &self.activities, &self.control, &mut state);
        let mut moved = machine.start(&stale);
        // What it asks again for as it starts - for its turns that wait too - is no step of the
        // turn that runs: not sent, it is logged.
        let mut told_by_turn = false;
        loop {
            let span = agent_span(
                self.body.agent_id(),
                &self.body.scoped_name(),
                machine.standing(),
                machine.under_way().map(|t| &t.work.event_context),
            );
            let next = mem::take(&mut moved.next);
            let told = self.carry_out_moved(&mut machine, moved, &mut rx, &*output, &span).await;
            if matches!(next, Next::Exit) {
                self.log_untold(told, &span);
                break;
            }
            // What the signals ask comes first: the machine goes on from where they leave it, and
            // a step about to start that one breaks off starts broken off.
            let signals = self.control.take();
            let taken = !signals.is_empty();
            let carried_out =
                self.carry_out_signals(&mut machine, signals, &mut rx, &*output, &span);
            let (abort, signals_told) = carried_out.await;
            let next = if taken && !matches!(next, Next::Start(_)) { Next::Advance } else { next };
            // What could not be told costs the turn under way.
            let failed = match told.and(signals_told) {
                Err(e) if told_by_turn && machine.under_way().is_some() => Some(e),
                told => {
                    self.log_untold(told, &span);
                    None
                }
            };
            told_by_turn = true;
            moved = match (failed, next) {
                (Some(e), _) => span.in_scope(|| machine.step_ended(StepEnd::Failed(e))),
                (None, Next::Exit) => break,
                (None, Next::Advance) => span.in_scope(|| machine.advance()),
                (None, Next::Start(step)) => {
                    let ran = self.run_step_signalled(
                        &mut machine,
                        step,
                        abort,
                        &mut rx,
                        &*output,
                        &span,
                    );
                    let end = ran.await;
                    span.in_scope(|| machine.step_ended(end))
                }
                (None, Next::Hear(thread)) => {
                    let state = machine.state();
                    let heard = self.body.take_in_during_turn(state, thread, &mut rx).await;
                    span.in_scope(|| machine.take(Input::HeardDuringTurn(heard)))
                }
                (None, Next::TakeIn) => {
                    let input = self.take_in_queued(&mut machine, &mut rx).await;
                    span.in_scope(|| machine.take(input))
                }
                (None, Next::Wait) => match self.wait(&mut machine, &mut rx, &*output, &span).await
                {
                    // Woken for a signal: it is taken as the next move begins.
                    None => Moved::default(),
                    Some(input) => span.in_scope(|| machine.take(input)),
                },
            };
        }

        info!("AgentActor {} has finished", self.id());
        Ok(())
    }

    fn state(&self) -> ActorState {
        self.control.standing()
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

    fn stop(&self) {
        info!("Stopping agent {} {}: its channel stops", self.id(), self.body.scoped_name());
        self.control.signal(Signal::Stop);
    }

    fn end(&self) {
        info!("Stopping agent {} {}: it left the channel", self.id(), self.body.scoped_name());
        self.control.signal(Signal::End);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn::TurnUnderWay;
    use caelumora_domain::agent::AgentChannelState;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageId, MessageRole};
    use caelumora_domain::store::EntityKind;
    use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
    use caelumora_domain::tool::{ToolCall, ToolDescription, ToolSet, ToolVisibility};

    fn tool(name: &str, visibility: ToolVisibility) -> ToolDescription {
        ToolDescription { visibility, ..make_tool_description(name) }
    }

    fn call(name: &str) -> ToolCall {
        // Labelled as the model can never label a call: `label` must set it.
        ToolCall {
            id: None,
            arguments: serde_json::json!({}),
            visibility: ToolVisibility::HIDDEN,
            ..make_tool_call(name)
        }
    }

    fn answer(calls: &[&str]) -> Message {
        Message {
            role: MessageRole::Assistant,
            content: Some("answer".to_string()),
            reasoning: Some("thinking".to_string()),
            tool_calls: calls.iter().map(|name| call(name)).collect(),
            classification: Classification::general(Confidentiality::Public),
            ..make_message(MessageId::new())
        }
    }

    #[test]
    fn the_model_s_message_is_the_agent_s_classified_as_what_its_turn_has_seen_and_its_calls_as_their_tools_declare(
    ) {
        let agent = AgentId::new();
        let channel = Classification::general(Confidentiality::Confidential);
        let mut agent_channel_state = AgentChannelState::default();
        agent_channel_state.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, channel.clone(), Default::default()),
        );
        agent_channel_state.offer_tools(
            ThreadId::default(),
            vec![ToolSet::new(
                "tools",
                "some tools",
                vec![
                    tool("shown", ToolVisibility::SHOWN),
                    tool("call_only", ToolVisibility::CALL_ONLY),
                ],
            )],
        );
        let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel_state);

        let mut partial = answer(&[]);
        stamp(&mut partial, &turn.view(), Visibility::Channel);
        assert_eq!(
            partial.turn_id,
            Some(turn.turn_id()),
            "a partial message too, which the turn never keeps"
        );
        let mut message = answer(&["shown", "call_only", "unknown"]);
        stamp(&mut message, &turn.view(), Visibility::Channel);

        assert_eq!(
            (message.sender_id, message.sender_name.as_str()),
            (ActorId::Agent(agent), "agent")
        );
        assert_eq!(message.turn_id, Some(turn.turn_id()));
        assert!(!message.internal, "no plan under way");
        assert_eq!(message.classification, Classification::PUBLIC, "the turn has seen nothing yet");
        turn.record_seen(&Classification::general(Confidentiality::Internal));
        stamp(&mut message, &turn.view(), Visibility::Channel);
        assert_eq!(
            message.classification,
            Classification::general(Confidentiality::Internal),
            "as what it has seen"
        );
        turn.record_seen(&Classification::general(Confidentiality::StrictlyConfidential));
        stamp(&mut message, &turn.view(), Visibility::Channel);
        assert_eq!(message.classification, channel, "never above the channel the turn began in");
        let labels: Vec<_> = message.tool_calls.iter().map(|c| c.visibility).collect();
        assert_eq!(
            labels,
            [ToolVisibility::SHOWN, ToolVisibility::CALL_ONLY, ToolVisibility::SHOWN],
            "as their tools declare; an unknown tool's call fails and hides nothing"
        );
    }

    /// Issues 61, 628: the reasoning is the owner's where the personality or what the turn saw
    /// says so; a call it leads to, or a tool the agent could call, whose arguments are the
    /// owner's, decides nothing.
    #[test]
    fn the_reasoning_is_the_owner_s_where_the_personality_or_what_the_turn_saw_says_so() {
        let agent = AgentId::new();
        let reasoning = |personality: Visibility, private_knowledge: bool, calls: &[&str]| {
            let mut agent_channel_state = AgentChannelState::default();
            agent_channel_state.begin_turn(
                ThreadId::default(),
                Work::new(
                    Default::default(),
                    None,
                    Classification::CHANNEL_DEFAULT,
                    Default::default(),
                ),
            );
            let tools = vec![
                tool("shown", ToolVisibility::SHOWN),
                tool("call_only", ToolVisibility::CALL_ONLY),
                tool("hidden", ToolVisibility::HIDDEN),
            ];
            agent_channel_state
                .offer_tools(ThreadId::default(), vec![ToolSet::new("tools", "some tools", tools)]);
            let mut turn = TurnUnderWay::under_way(agent, &mut agent_channel_state);
            if private_knowledge {
                turn.record_knowledge(KnowledgeRef {
                    channel: turn.situation().channel_id(),
                    session: turn.situation().session_id(),
                    source: KnowledgeSource::Actor {
                        actor: ActorId::Agent(agent),
                        kind: EntityKind::new("notes"),
                        place: Some("private".to_string()),
                        digest: None,
                    },
                    classification: None,
                    private: true,
                });
            }
            let mut message = answer(calls);
            label(&mut message, &turn.view(), personality);
            message.reasoning_visibility
        };

        assert_eq!(
            reasoning(Visibility::Channel, false, &[]),
            Visibility::Channel,
            "nothing says otherwise, though the agent could call tools whose arguments are the \
             owner's"
        );
        assert_eq!(
            reasoning(Visibility::Channel, false, &["call_only", "hidden"]),
            Visibility::Channel,
            "nor calls them"
        );
        assert_eq!(
            reasoning(Visibility::Owner, false, &["shown"]),
            Visibility::Owner,
            "the personality says so"
        );
        assert_eq!(
            reasoning(Visibility::Channel, true, &["shown"]),
            Visibility::Owner,
            "the turn saw private notes"
        );
    }
}
