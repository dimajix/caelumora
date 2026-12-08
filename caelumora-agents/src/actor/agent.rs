//! The actor of an agent run here (issue 667): the shell of its machine (`AgentMachine`), which
//! carries out what each move asks and runs the steps of its turns - preparing a turn, a model
//! call, an activity, a tool's call.

use super::body::AgentBody;
use super::call_interrupts::{interruption, CallInterrupts};
use super::machine::{AgentMachine, Input, Moved, Next, Step, StepEnd};
use crate::activity::ActivityProvider;
use crate::command::AgentCommand;
use crate::message::apply_stage_processors;
use crate::message::{EmitOutProcessor, PerceiveInProcessor};
use crate::prompt::ContextProvider;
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
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::{debug, info, warn, Instrument};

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
    /// The calls of its turn's tool step that a user may interrupt on their own (issue 276).
    call_interrupts: CallInterrupts,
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

        let call_interrupts = CallInterrupts::default();
        Ok(AgentActor {
            body,
            model_client,
            activities,
            emit_out_processors,
            tool_executor,
            call_interrupts,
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

    /// Runs `step` of the turn under way, with what it reads copied into it (`Step`), and returns
    /// how it ended (issue 667): what takes long or reaches out - the tools a turn is offered and
    /// its context, a model call, an activity, a tool's call. It changes nothing of the turn: what
    /// it brings, the machine takes over (`AgentMachine::step_ended`).
    async fn run_step(&self, step: Step, output: &dyn EventSender) -> StepEnd {
        let ran = match step {
            Step::Prepare { mut state } => self.prepare(&mut state).await,
            Step::CallModel { request, turn } => self.call_model(request, turn, output).await,
            Step::CarryOut { activity, mut state } => self.carry_out(&mut state, activity).await,
            Step::RunCall { index, call, answers, by_user, turn } => {
                Ok(self.run_call(index, &call, answers.as_ref(), by_user, turn).await)
            }
        };
        ran.unwrap_or_else(StepEnd::Failed)
    }

    /// Runs the call at `index` of the turn's tool step with the `answers` to its questions,
    /// reading `turn` as it stood when the call started, behind the kernel's permission checks
    /// (`ToolExecutor`). The turn's end or a stop breaks it off, as `by_user` does - who
    /// interrupts it alone (issue 276): it ends with a result all the same (`Interruption`).
    async fn run_call(
        &self,
        index: usize,
        call: &ToolCall,
        answers: Option<&Answers>,
        by_user: Option<oneshot::Receiver<String>>,
        turn: Arc<TurnSnapshot>,
    ) -> StepEnd {
        let turn = Turn::new(turn, &*self.body.runtime);
        let control = &self.body.control;
        let interrupted = interruption(control, control.token(), by_user);
        let (result, changes) = self.tool_executor.execute(call, answers, &turn, interrupted).await;
        StepEnd::CallDone { index, result, changes }
    }

    /// Prepares the new turn under way in `state`, a copy of the agent's: the tools its providers
    /// offer for its work, as judged for whoever asked, in the channel as the turn begins (issue
    /// 290), and its context, assembled as it is once they are offered (`ContextProvider`). Fails
    /// without a channel, which happens only while it is being torn down, or where a context
    /// provider that fails closed fails: the turn never starts.
    async fn prepare(&self, state: &mut AgentChannelState) -> Result<StepEnd> {
        let turn = self.body.turn_under_way(state)?;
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
        output: &dyn EventSender,
    ) -> Result<StepEnd> {
        use futures::stream::TryStreamExt;
        let cancelled = self.body.control.token();
        let ModelRequest { mut messages, tools } = request;
        let turn = Turn::new(turn, &*self.body.runtime);
        let seen = turn.load_attachments(&mut messages).await.context(GIVEN_ALONG)?;
        let turn = turn.seeing(&seen);
        let visibility = self.body.reasoning_visibility();
        let initiator = turn.situation().initiator();
        let mut response = self.model_client.chat_completion(initiator, &messages, &tools).await;
        loop {
            // A cancel wins over the next chunk, and returning drops the stream - and with it the
            // request to the model.
            let next = tokio::select! {
                biased;
                _ = cancelled.cancelled() => {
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

    /// Carries out the activity at `activity` for the turn under way in `state`, a copy of the
    /// agent's (issue 284). The
    /// turn's end breaks it off, as it breaks off a model call, and a stop leaves it to be carried
    /// out again as the turn resumes.
    async fn carry_out(&self, state: &mut AgentChannelState, activity: usize) -> Result<StepEnd> {
        let cancelled = self.body.control.token();
        let turn = self.body.turn_under_way(state)?;
        let component = &self.activities[activity];
        let (view, branch) = (turn.view(), turn.branch());
        tokio::select! {
            biased;
            _ = cancelled.cancelled() => {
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
    /// behind it (`AgentBody::hear`, issue 222) - a command carried out where it came, asleep or
    /// not (issue 269); what waits for a turn set aside it does not take (issue 602). Or for its
    /// run control: woken by the channel without a message - `/wakeup` - it says so (issue 243);
    /// or asked to end a turn set aside, or to stop or end (issue 377) - its input stays open
    /// then.
    async fn wait(
        &self,
        state: &mut AgentChannelState,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
    ) -> Input {
        let control = &self.body.control;
        let waiting = control.waiting_threads();
        let takes = |envelope: &Envelope| !self.body.waits_for_set_aside(envelope, &waiting);
        let received = tokio::select! {
            received = rx.recv_matching(&takes) => received,
            () = control.woken() => {
                self.body.announce_state(output).await;
                return Input::Woken;
            }
            () = control.asked() => return Input::Woken,
            () = control.ending() => return Input::Woken,
        };
        let Some(received) = received else { return Input::Closed };
        let taken = self.body.hear(state, received, rx, output).await;
        if let Some(settling) = &taken.settled {
            // Who left is noted as between turns - after the step's results, where it may stand
            // (`AgentChannelState::note_announced`) -, before they are taken off the questions.
            if matches!(settling.event, ActorEvent::ParticipantLeft { .. }) {
                self.body.take_in_said(state, settling.clone()).await;
            }
            state.heard = rx.heard();
        }
        Input::TakenIn(Box::new(taken))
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
    /// comes next (`Next`): the next move, a
    /// step of the turn under way, taking in what was said while it worked, or waiting for what
    /// reaches the agent. What could not be told costs the turn under way, which is given up;
    /// between turns it is logged only.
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
        // Whoever watches already learns where it starts, as a whole (issue 602).
        self.body.announce(self.body.control.standing(), &*output).await;
        let stale = self.body.stale_threads(&state).await;
        let mut machine =
            AgentMachine::new(&self.body, &self.activities, &self.call_interrupts, &mut state);
        let mut moved = machine.start(&stale);
        // What it asks again for as it starts - for its turns set aside too - is no step of the
        // turn that runs: not sent, it is logged.
        let mut told_by_turn = false;
        loop {
            let span = agent_span(
                self.body.agent_id(),
                &self.body.scoped_name(),
                self.body.control.state(),
                self.body.under_way(machine.state()).map(|t| &t.work.event_context),
            );
            let Moved { committed, store, mut told, drop_answered, next } = moved;
            for staged in committed {
                staged.commit().instrument(span.clone()).await;
            }
            if store {
                self.body.store(machine.state()).await;
            }
            let failed = match told.send(&*output).await {
                Err(e) if told_by_turn && self.body.control.state().in_turn() => Some(e),
                Err(e) => {
                    span.in_scope(|| warn!("Agent {} cannot tell what it did: {:#}", self.id(), e));
                    None
                }
                Ok(()) => None,
            };
            if let Some((thread, initiator)) = drop_answered {
                self.body.drop_answered(machine.state(), thread, initiator, &mut rx).await;
                self.body.store(machine.state()).await;
            }
            told_by_turn = true;
            // Every move announces where the moves before took the agent.
            self.body.announce_state(&*output).await;
            moved = match (failed, next) {
                (_, Next::Exit) => break,
                (Some(e), _) => span.in_scope(|| machine.step_ended(StepEnd::Failed(e))),
                (None, Next::Advance) => span.in_scope(|| machine.advance()),
                (None, Next::Start(step)) => {
                    let ended = self.run_step(step, &*output);
                    let end = ended.instrument(span.clone()).await;
                    span.in_scope(|| machine.step_ended(end))
                }
                (None, Next::Hear) => {
                    let heard = self.body.take_in_during_turn(machine.state(), &mut rx).await;
                    span.in_scope(|| machine.take(Input::HeardDuringTurn(heard)))
                }
                (None, Next::Wait) => {
                    let input = self.wait(machine.state(), &mut rx, &*output).await;
                    span.in_scope(|| machine.take(input))
                }
            };
        }

        info!("AgentActor {} has finished", self.id());
        Ok(())
    }

    fn state(&self) -> ActorState {
        self.body.control.standing()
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
        self.body.control.wakeup();
    }

    fn turn_under_way(&self, thread: ThreadId) -> Option<TurnId> {
        self.body.control.turn_under_way(thread)
    }

    fn answering_in(&self) -> Option<ThreadId> {
        self.body.control.answering_in()
    }

    fn retry_turn(&self, turn: TurnId) -> bool {
        let hit = self.body.control.retry(turn);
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
        let hit = self.call_interrupts.interrupt(&self.body.control, turn, call, by);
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
        self.body.control.cancel(thread)
    }

    fn stop(&self) {
        info!("Stopping agent {} {}: its channel stops", self.id(), self.body.scoped_name());
        self.body.control.stop();
    }

    fn end(&self) {
        info!("Stopping agent {} {}: it left the channel", self.id(), self.body.scoped_name());
        self.body.control.end();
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
