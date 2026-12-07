use super::body::retry_target;
use super::body::AgentBody;
use super::call_interrupts::{interruption, CallInterrupts};
use super::run_control::{Aside, Interrupt};
use crate::activity::ActivityProvider;
use crate::command::AgentCommand;
use crate::error::failure_message;
use crate::message::apply_stage_processors;
use crate::message::{EmitOutProcessor, PerceiveInProcessor};
use crate::prompt::ContextProvider;
use crate::tool::{cut_off_result, not_executed_result, ToolExecutor, ToolProvider};
use crate::turn::{CommittedTurn, Turn, MAX_MODEL_CALLS};
use anyhow::{anyhow, Context, Error, Result};
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Answering};
use caelumora_api::command::CommandProvider;
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::{agent_span, envelope_span};
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider};
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{
    ActorDescription, ActorEvent, ActorId, ActorState, Envelope, RetryTarget,
};
use caelumora_domain::agent::{AgentChannelState, RetryRefused};
use caelumora_domain::approval::{ApprovalStatus, ApprovalVerdict};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::{Classification, Visibility};
use caelumora_domain::history::Heard;
use caelumora_domain::message::{Message, MessageEvent, MessageRole};
use caelumora_domain::plan::PlanProgress;
use caelumora_domain::tool::{ToolCall, ToolCallState, ToolResultStatus, ToolSet};
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::turn::TurnState;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use chrono::Utc;
use std::collections::BTreeMap;
use std::sync::Arc;
use tracing::{debug, info, warn, Instrument};

#[derive(Debug)]
pub(crate) struct AgentActor {
    /// What it is in the channel, as every agent is (issue 355): who it is,
    /// in whose name it acts, its state there, how it hears, its commands,
    /// and where its run loop stands (issue 363).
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

    /// The turn under way in `state`, as its steps work with it, in the thread of the turn that
    /// runs or ran last (`RunControl::thread`); `None` between turns.
    fn turn<'s>(&self, state: &'s mut AgentChannelState) -> Option<Turn<'s>> {
        self.body.turn(state, self.body.control.thread()?)
    }

    /// The turn under way in `state`, for a step of a turn. Without one - a step of a turn is
    /// stored with the turn (`TurnState::step`) - the step fails as a turn's step does.
    fn turn_under_way<'s>(&self, state: &'s mut AgentChannelState) -> Result<Turn<'s>> {
        self.turn(state).ok_or_else(|| {
            anyhow!("Agent {} has no turn under way in {:?}", self.id(), self.body.control.state())
        })
    }

    /// Starts a new turn in answer to the `ResponseRequested` in `request`,
    /// in its context continued in the agent's name, with the channel as it
    /// is now: begins it on `state`, offers it the tools its providers offer
    /// for its work (issue 290), announces `ResponseStarted` and builds the
    /// context. The run loop then goes on in `Planning`. Fails without a
    /// channel, which happens only while it is being torn down.
    async fn request_response(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        output: &dyn EventSender,
    ) -> Result<()> {
        let (_, work) = self.body.work_for(request);
        let thread = request.context.thread_id;
        let turn_id = self.body.begin_turn(state, thread, work.given_as(self.body.profile));
        let mut turn = self.turn_under_way(state)?;
        // Judged for whoever asked, in the channel as the turn begins.
        let tool_sets = self.tool_executor.tool_sets(&turn.situation()).await;
        turn.offer_tools(tool_sets);

        debug!(
            "Starting generating messages for agent {} {} in turn {}",
            self.id(),
            turn.agent_name(),
            turn_id
        );
        turn.send_event(ActorEvent::ResponseStarted { turn_id }, output).await?;
        let (parts, knowledge) = self.body.current_context(&turn.situation()).await?;
        turn.set_context(parts, knowledge);
        Ok(())
    }

    /// Moves the actor to `next` and stores its state in the channel.
    async fn settle(&self, state: &mut AgentChannelState, next: ActorState) {
        self.body.control.go_to(next);
        self.body.store(state).await;
    }

    /// Ends the turn under way in `state`, which came to its end: the step
    /// for what the agent does once a turn is done, before it is taken over.
    /// A request to respond that is the very next event in `rx`, in the
    /// turn's authority, it answered too, and it is dropped
    /// (`AgentBody::drop_answered`, issue 567).
    async fn handle_reflecting(
        &self,
        state: &mut AgentChannelState,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
    ) -> Result<ActorState> {
        let ended = self
            .body
            .control
            .thread()
            .zip(self.body.under_way(state).map(|turn| turn.work.event_context.initiator_id));
        let next = self.end_turn(state, false, output).await?;
        if let Some((thread, initiator)) = ended {
            self.body.drop_answered(state, thread, initiator, rx).await;
        }
        Ok(next)
    }

    /// Ends the turn under way in `state`, which was cancelled: nothing of
    /// it is reflected on.
    async fn handle_cancelling(
        &self,
        state: &mut AgentChannelState,
        output: &dyn EventSender,
    ) -> Result<ActorState> {
        self.end_turn(state, true, output).await
    }

    /// Takes the turn under way in `state` over and ends it - reflected on
    /// (`handle_reflecting`), or cancelled (`handle_cancelling`) - and returns the state the agent
    /// lands in: the one a tool requested (the stop tool), or `Idle`; a
    /// cancelled turn lands `Idle` whatever was requested.
    ///
    /// The turn is taken over and stored before its `TurnFinished` announces its end (issue 65):
    /// whoever reacts to it - another agent whose turn it starts, a user interface reloading
    /// notes - reads the state as the turn left it, and what the turn staged for a system service -
    /// its notes, its memory - committed by the kernel (`ActorRuntime::commit_staged`, issues 518,
    /// 607), which announces it. The end is announced
    /// even with no final messages - a plan cancelled before any step produced a visible answer
    /// still has to tell observers (e.g. the web UI) that generation stopped.
    async fn end_turn(
        &self,
        state: &mut AgentChannelState,
        cancelled: bool,
        output: &dyn EventSender,
    ) -> Result<ActorState> {
        let turn = self.turn_under_way(state)?;
        // Read before the turn is taken over, which ends it.
        let next = if cancelled {
            ActorState::Idle
        } else {
            turn.requested_state().unwrap_or(ActorState::Idle)
        };
        let turn_id = turn.turn_id();
        let CommittedTurn { final_messages, answering, abandoned_calls } =
            turn.commit(cancelled, output).await;
        self.body.store(state).await;
        withdraw_requests(&answering, &abandoned_calls, output).await?;
        answering
            .send(
                ActorEvent::TurnFinished { turn_id, messages: final_messages, deferred: false },
                output,
            )
            .await?;
        debug!(
            "Agent {} {} ended its turn{}",
            self.id(),
            self.body.scoped_name(),
            if cancelled { ", cancelled" } else { "" }
        );
        Ok(next)
    }

    /// Idle and Sleeping wait for the next event alike, and take it in with everything queued
    /// behind it (`AgentBody::hear`, issue 222): what others said is perceived - no turn, nothing
    /// asked of the policy (issues 85, 90) - and at most one turn starts, unless the agent sleeps,
    /// where only `wakeup()` ends the sleep. The channel woke the agent for the requests to answer
    /// again (issues 234, 235): one of them is judged (`retry`) - the one of the turn
    /// `given_up_for` it, whose answer is gone already, else the last - and the others are refused
    /// as asked again. A retry accepted and a request to respond in the same batch are one turn,
    /// answering the conversation as it stands, in the context of the request; a retry alone begins
    /// one in its own. A command is carried out where it came in the batch, asleep or not (issue
    /// 269). `None` once the actor's input is closed; where it stands, untouched, once `stop` or
    /// `end` ask the run loop to end (issue 377) - the channel's input stays open then.
    async fn handle_waiting(
        &self,
        state: &mut AgentChannelState,
        rx: &mut Box<dyn EventReceiver>,
        given_up_for: &mut BTreeMap<ThreadId, TurnId>,
        output: &dyn EventSender,
    ) -> Result<Option<ActorState>> {
        // A turn set aside asked to end, or one that goes on, comes first (issue 602).
        if let Some(next) = self.take_up_set_aside(state, given_up_for, output).await {
            return Ok(Some(next));
        }
        // Woken by the channel without a message - `/wakeup` - it says so,
        // and takes up a turn settled while it slept (issues 243, 602). What
        // waits for a turn set aside is not taken.
        let waiting = self.body.control.waiting_threads();
        let takes = |envelope: &Envelope| !self.body.waits_for_set_aside(envelope, &waiting);
        let received = tokio::select! {
            received = rx.recv_matching(&takes) => received,
            () = self.body.control.woken() => {
                self.body.announce_state(output).await;
                // Awake, it resumes a turn settled while it slept.
                return Ok(Some(self.body.control.state()));
            }
            () = self.body.control.asked() => return Ok(Some(self.body.control.state())),
            () = self.body.control.ending() => return Ok(Some(self.body.control.state())),
        };
        let Some(received) = received else { return Ok(None) };
        // It gives its transcript nowhere else: of a change it does not hold on
        // its path there is nobody to tell.
        let taken = self.body.hear(state, received, rx, output).await;
        if let Some(settling) = taken.settled {
            // A failure is the waiting turn's, not the agent's: it waits on.
            if let Err(e) = self.settle_set_aside(state, &settling, output).await {
                warn!("Agent {} cannot settle its turn set aside: {:#}", self.id(), e);
            }
            state.heard = rx.heard();
            return Ok(Some(self.body.control.state()));
        }
        let (request, mut retries) = (taken.request, taken.retries);
        // Read once taken in, not before waiting: the channel wakes an agent
        // before it delivers the message that asks it, and the request comes
        // in the same batch.
        let asleep = self.body.control.state() == ActorState::Sleeping;
        let request = request.filter(|_| !asleep);

        let of_given_up = |retry: &Envelope| {
            given_up_for.get(&retry.context.thread_id).map(|t| RetryTarget::Turn(*t))
        };
        let judged = retries
            .iter()
            .rposition(|retry| retry_target(retry) == of_given_up(retry))
            .or(retries.len().checked_sub(1));
        let judged = judged.map(|at| retries.remove(at));
        self.body.refuse_retries(retries, RetryRefused::AskedAgain, output).await;
        let mut accepted = None;
        if let Some(retry) = judged {
            let span = envelope_span(&retry.context, retry.event.kind());
            let given_up = given_up_for.get(&retry.context.thread_id).copied();
            match self.retry(state, &retry, given_up, output).instrument(span).await {
                Ok(true) => accepted = Some(retry),
                Ok(false) => {}
                Err(e) => {
                    warn!("Agent {} cannot answer a request to answer again: {:#}", self.id(), e)
                }
            }
        }
        let answered = request.as_ref().or(accepted.as_ref());
        let started = match answered {
            Some(answered) => self.begin_answer(state, answered, output).await,
            None => false,
        };
        if let Some(answered) = answered.filter(|_| started) {
            given_up_for.remove(&answered.context.thread_id);
        }
        Ok(Some(if started { ActorState::Planning } else { self.body.control.state() }))
    }

    /// Takes up a turn set aside, between turns (issue 602): one that `cancel` or `retry` asked to
    /// end - whether the agent sleeps or not - or else, awake, one that goes on by itself - settled
    /// meanwhile, or resumed after a restart (`AgentThreadState::has_work_under_way`) - runs again
    /// at the step it stands at (`RunControl::resume`), which is where the run loop goes on. One
    /// asked to end is ended at once, from where it waits - taken over, or given up as `Retried`,
    /// its thread remembered in `given_up_for` for the request on its way - and the agent stands
    /// as it stood, asleep or idle - given up as lowered if it no longer flows into its channel.
    /// `None` if no turn set aside is to be taken up.
    async fn take_up_set_aside(
        &self,
        state: &mut AgentChannelState,
        given_up_for: &mut BTreeMap<ThreadId, TurnId>,
        output: &dyn EventSender,
    ) -> Option<ActorState> {
        let control = &self.body.control;
        let asleep = control.state() == ActorState::Sleeping;
        let goes_on =
            |thread: &ThreadId| state.thread(*thread).is_some_and(|part| part.has_work_under_way());
        let going_on = || control.waiting_threads().into_iter().find(goes_on);
        let thread = control
            .asked_aside(Aside::WaitingForAPerson)
            .map(|(thread, _)| thread)
            .or_else(|| going_on().filter(|_| !asleep))?;
        let turn = control.turn_under_way(thread);
        let step = state.turn(thread).map_or(ActorState::Idle, |turn| turn.step);
        let Some(asked) = control.resume(thread, step)? else { return Some(step) };
        // One that no longer flows into its channel is given up as lowered (issue 141), as before
        // every step of a turn that runs.
        let lowered = self.body.under_way(state).and_then(|turn| self.lowered(turn));
        if asked == Interrupt::Retry {
            if let Some(turn) = turn {
                given_up_for.insert(thread, turn);
            }
            self.give_up(state, GivenUpReason::Retried, output).await;
        } else if let Some(channel) = lowered {
            self.give_up(state, GivenUpReason::Lowered { channel }, output).await;
        } else if let Err(e) = self.end_turn(state, true, output).await {
            warn!(
                "Agent {} cannot end its turn set aside in thread {}: {:#}",
                self.id(),
                thread,
                e
            );
        }
        let stood = if asleep { ActorState::Sleeping } else { ActorState::Idle };
        self.settle(state, stood).await;
        Some(stood)
    }

    /// Records what `envelope`, taken between turns, settles of the turn set aside in its thread
    /// (issue 602) - a decision on an approval, or the answers to questions, or that they were
    /// declined (issue 165) - or that someone left there, noted as between turns, which leaves the
    /// questions nobody asked is left to answer unanswered (issue 482). What the event leads to -
    /// questions an approved call now asks, the closing of questions answered, an approval
    /// withdrawn - is sent at once, and the turn stands at `ExecutingTools`, to run what may run
    /// once it is taken up (`take_up_set_aside`). Answers that do not count - from someone not
    /// asked, to questions no longer open, not of the kind asked - are left out, logged without
    /// what they say, and the turn waits on.
    async fn settle_set_aside(
        &self,
        state: &mut AgentChannelState,
        envelope: &Envelope,
        output: &dyn EventSender,
    ) -> Result<()> {
        let thread = envelope.context.thread_id;
        // Who left is noted as between turns - after the step's results, where it may stand
        // (`AgentChannelState::note_announced`) -, before they are taken off the questions.
        if matches!(envelope.event, ActorEvent::ParticipantLeft { .. }) {
            self.body.take_in_said(state, envelope.clone()).await;
        }
        let Some(mut turn) = self.body.turn(state, thread) else {
            warn!("Agent {} has no turn set aside in thread {} to settle", self.id(), thread);
            return Ok(());
        };
        let sender = envelope.context.sender_id;
        let settled = match envelope.event.clone() {
            ActorEvent::ApprovalGranted(r) => self.decided(&mut turn, r, ApprovalStatus::Approved),
            ActorEvent::ApprovalDenied(r) => self.decided(&mut turn, r, ApprovalStatus::Denied),
            ActorEvent::ApprovalTimedOut(r) => self.decided(&mut turn, r, ApprovalStatus::Timeout),
            ActorEvent::QuestionAnswered { id, responses, .. } => turn
                .tool_calls()
                .answer(id, sender, envelope.context.sender_name.clone(), responses)
                .map(|closed| vec![closed])
                .inspect_err(|e| {
                    info!(
                        "Agent {} leaves out an answer of {} to questions {}: {}",
                        self.id(),
                        sender,
                        id,
                        e
                    )
                })
                .ok(),
            ActorEvent::QuestionDeclined { id, .. } => turn
                .tool_calls()
                .decline(id, sender, envelope.context.sender_name.clone())
                .map(|closed| vec![closed])
                .inspect_err(|e| {
                    info!(
                        "Agent {} leaves out that {} declined questions {}: {}",
                        self.id(),
                        sender,
                        id,
                        e
                    )
                })
                .ok(),
            ActorEvent::ParticipantLeft { participant, .. } => {
                Some(turn.tool_calls().left(participant)).filter(|settled| !settled.is_empty())
            }
            _ => None,
        };
        let Some(events) = settled else { return Ok(()) };
        for event in events {
            turn.send_event(event, output).await?;
        }
        if let Some(turn) = state.turn_mut(thread) {
            turn.step = ActorState::ExecutingTools;
        }
        self.body.store(state).await;
        Ok(())
    }

    /// Begins a turn in answer to `request` (`request_response`), and
    /// whether it began: an error is the turn's, which then fails.
    async fn begin_answer(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        output: &dyn EventSender,
    ) -> bool {
        let span = envelope_span(&request.context, request.event.kind());
        match self.request_response(state, request, output).instrument(span.clone()).await {
            Ok(()) => true,
            // E.g. a fail-closed context provider: the turn never starts.
            Err(e) => {
                self.fail_turn(state, &e, output).instrument(span).await;
                false
            }
        }
    }

    /// Answers the `RetryRequested` in `request` (issues 234, 235), in its context continued in the
    /// agent's name, on the branch of the thread of the request (issue 602). The turn
    /// `given_up_for` it can be answered again, its answer being gone already; another turn is over
    /// (`Ended`); a message can be if it is the agent's last answer (`AgentChannelState::retried`).
    /// If it can, the agent says so with `RetryAccepted`, takes back what the retry replaces - in
    /// its transcript, and announced with `MessageRevoked`, since its channel's history holds every
    /// message it said (issue 417) - and returns `true`: a turn is to begin, given the transcript
    /// as it stands. Otherwise it says why with `RetryRefused`.
    async fn retry(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        given_up_for: Option<TurnId>,
        output: &dyn EventSender,
    ) -> Result<bool> {
        let Some(target) = retry_target(request) else { return Ok(false) };
        let answering = Answering::to(request, self.id(), self.body.scoped_name());
        let thread = request.context.thread_id;
        let can = match target {
            RetryTarget::Turn(turn) if Some(turn) == given_up_for => Ok(Vec::new()),
            // Its last turn given up: answered anew after it, nothing taken
            // back (issue 259).
            RetryTarget::Turn(turn) => state.answers_again_after(thread, turn).map(|()| Vec::new()),
            RetryTarget::Message(message) => state.retried(thread, message, self.id()),
        };
        let taken_back = match can {
            Ok(taken_back) => taken_back,
            Err(refused) => {
                answering
                    .send(ActorEvent::RetryRefused { target, reason: refused }, output)
                    .await?;
                return Ok(false);
            }
        };
        answering.send(ActorEvent::RetryAccepted { target }, output).await?;
        let at = Utc::now();
        for id in taken_back {
            state.record_change(TranscriptEntry::Revoked { message: id, at });
            answering.send(ActorEvent::MessageRevoked { message: id, at }, output).await?;
        }
        Ok(true)
    }

    /// Ends the turn under way in `state` after `error`: logs the full
    /// error, gives the turn up (issue 145) - its messages stay, nothing it
    /// staged is applied - and tells the channel with `TurnGivenUp`, so that
    /// users see what went wrong instead of a turn that never ends. An error
    /// before a turn began is logged only: there is no turn to end, nor a
    /// request to answer in.
    async fn fail_turn(
        &self,
        state: &mut AgentChannelState,
        error: &Error,
        output: &dyn EventSender,
    ) {
        let agent_name = self.body.scoped_name();
        tracing::error!("Turn of agent {} {} failed: {:#}", self.id(), agent_name, error);

        self.give_up(state, GivenUpReason::Failed { message: failure_message(error) }, output)
            .await;
    }

    /// Brings its stored state in line, as it starts, with where its participant takes part now
    /// (issue 659): in each thread whose membership ended or changed since what it stored there
    /// began (`AgentBody::stale_threads`), its turn - running or set aside - is given up as one it
    /// left (`give_up_left`), and its part renewed (`AgentBody::renew`): gone where its membership
    /// ended, kept for the new one where it changed. A turn that ran there leaves it idle; one
    /// asleep resumed no turn, and stays asleep.
    async fn reconcile(&self, state: &mut AgentChannelState, output: &dyn EventSender) {
        let stale = self.body.stale_threads(state).await;
        if stale.is_empty() {
            return;
        }
        let ran = self.body.control.thread();
        for (thread, _) in stale.iter().copied() {
            self.give_up_left(state, thread, output).await;
        }
        self.body.renew(state, &stale);
        match ran.filter(|ran| stale.iter().any(|(thread, _)| thread == ran)) {
            Some(_) => self.settle(state, ActorState::Idle).await,
            None => self.body.store(state).await,
        }
    }

    /// Gives up the turn under way and every turn set aside (issue 602), as it leaves the channel
    /// (`give_up_left`). Where it settles then is its caller's.
    async fn give_up_every_turn(&self, state: &mut AgentChannelState, output: &dyn EventSender) {
        let ran = self.body.control.thread();
        let threads: Vec<ThreadId> =
            ran.into_iter().chain(self.body.control.waiting_threads()).collect();
        for thread in threads {
            self.give_up_left(state, thread, output).await;
        }
    }

    /// Gives up the turn of `thread` - the one that runs, or one set aside there -, as one it
    /// left (`GivenUpReason::Left`), and has it no longer run or wait (`RunControl::let_go_of`).
    async fn give_up_left(
        &self,
        state: &mut AgentChannelState,
        thread: ThreadId,
        output: &dyn EventSender,
    ) {
        self.give_up_in(state, thread, GivenUpReason::Left, output).await;
        self.body.control.let_go_of(thread);
    }

    /// Gives the turn under way in `state` up for `reason` (issue 145) -
    /// failed, lowered, stopped, asked for again: its messages stay where
    /// they were said, followed by its end (issue 258) - recorded as lowered
    /// once the turn no longer flows into the channel (issue 141), whatever
    /// ended it, so that its model is given only which tools it called.
    /// The approval requests it still waited for are withdrawn (issue 148),
    /// and the channel's users are told with `TurnGivenUp`, with the reason
    /// recorded - also by an agent that was stopped: it is leaving the
    /// channel, which takes what it says until its task has ended (issue
    /// 262). A turn asked for again is followed by `RetryAccepted` and the
    /// new answer (issue 235). Between turns there is nothing to give up.
    async fn give_up(
        &self,
        state: &mut AgentChannelState,
        reason: GivenUpReason,
        output: &dyn EventSender,
    ) {
        let Some(thread) = self.body.control.thread() else { return };
        self.give_up_in(state, thread, reason, output).await;
    }

    /// Gives up the turn of `thread`, as `give_up` gives up the one that runs, for `reason`;
    /// nothing if no turn is there.
    async fn give_up_in(
        &self,
        state: &mut AgentChannelState,
        thread: ThreadId,
        reason: GivenUpReason,
        output: &dyn EventSender,
    ) {
        let Some(under_way) = state.turn(thread) else { return };
        // A turn that no longer flows into its channel is recorded as
        // lowered, whatever ended it: its model is then given only which
        // tools it called (issue 258). What its users are told follows from
        // what ended it.
        let recorded = match self.lowered(under_way) {
            Some(channel) => GivenUpReason::Lowered { channel },
            None => reason.clone(),
        };
        let turn_id = under_way.work.turn_id;
        let agent_name = self.body.scoped_name();
        let Some(turn) = self.body.turn(state, thread) else { return };
        let (answering, abandoned_calls) = turn.give_up(recorded.clone(), output).await;
        if let Err(e) = withdraw_requests(&answering, &abandoned_calls, output).await {
            warn!(
                "Agent {} {} cannot withdraw the approval requests of its given-up turn: {:#}",
                self.id(),
                agent_name,
                e
            );
        }
        if let Err(e) =
            answering.send(ActorEvent::TurnGivenUp { turn_id, reason: recorded }, output).await
        {
            warn!("Agent {} {} cannot report its given-up turn: {:#}", self.id(), agent_name, e);
        }
    }

    /// The channel's classification as it is now, if what the turn
    /// `under_way` saw may no longer flow into it
    /// (`ActorRuntime::may_publish`, in the agent's name, as its
    /// tools' results are admitted) - once the channel was lowered below the
    /// classification the turn began with (issue 141); `None` while it flows.
    fn lowered(&self, under_way: &TurnState) -> Option<Classification> {
        let channel = self.body.runtime.channel_classification();
        let flows = self.body.runtime.may_publish(
            under_way.work.initiator(),
            &under_way.work.classification,
            &channel,
        );
        (!flows).then_some(channel)
    }

    /// Records the approver's `decision` on the approval `response` names,
    /// with whose answers made it (issue 419), and returns the requests it
    /// leads to; `None` if no call waits for it - one answered while the
    /// approver decided, whose request it withdrew (issue 482), is left out
    /// as an answer no longer open is.
    fn decided(
        &self,
        turn: &mut Turn<'_>,
        response: ApprovalVerdict,
        decision: ApprovalStatus,
    ) -> Option<Vec<ActorEvent>> {
        let id = response.id;
        let events = turn.tool_calls().decide(id, decision, response.decisions);
        if events.is_none() {
            info!(
                "Agent {} leaves out a decision on approval {}: no call waits for it",
                self.id(),
                id
            );
        }
        events
    }

    /// Takes the `tool_calls` of a message as it leaves the agent into the turn as the tool guard
    /// admits them (`ToolExecutor::admit`), stamped with their descriptions as the message carrying
    /// them is said, and asks for the approvals they wait for. Only records them: whether the turn
    /// goes on to run them or waits is `handle_executing_tools`'s to decide.
    async fn request_approvals(
        &self,
        tool_calls: &mut [ToolCall],
        turn: &mut Turn<'_>,
        output: &dyn EventSender,
    ) -> Result<()> {
        if tool_calls.is_empty() {
            return Ok(());
        }
        let mut states = Vec::with_capacity(tool_calls.len());
        for call in tool_calls {
            states.push(self.tool_executor.admit(call, turn).await);
        }
        for request in turn.tool_calls().register(states) {
            turn.send_event(request, output).await?;
        }
        Ok(())
    }

    /// Asks again for the approvals a resumed turn waits for (issue 172):
    /// the turn is their record, the approver holds them only in memory and
    /// starts empty after a restart. The same ids as before, so that the
    /// approver, should it still hold them, only announces them again.
    async fn request_pending(&self, turn: &mut Turn<'_>, output: &dyn EventSender) -> Result<()> {
        for request in turn.tool_calls().requests() {
            turn.send_event(request, output).await?;
        }
        Ok(())
    }

    /// Calls the model and streams its response for a single turn step. Loops
    /// back to itself (via the run loop, after a trip through
    /// `ExecutingTools`) as long as the model keeps making tool calls, up to
    /// `MAX_MODEL_CALLS` in a turn: a turn that would make one more is given
    /// up as `CallLimit` (issue 411), before its context is compacted for a
    /// call it will not make, and the agent lands in `Idle`.
    ///
    /// A message is "final" (shown to the user as the answer) exactly
    /// when it isn't part of executing an in-progress plan
    /// (`Turn::in_plan_step`: not yet at the final answer) - ordinary tool calls,
    /// pre-plan research, and the `create_plan` call itself are all shown
    /// like any other message, same as a personality with no planning
    /// capability at all. Anything internal instead gets
    /// `IntermediatePartialGenerated`/`IntermediateMessageGenerated` instead
    /// of the `Partial`/`Complete` variants: kept in the transcript and the
    /// history like every message (issues 258, 260), but heard by no other
    /// participant and not part of the answer.
    async fn handle_planning(
        &self,
        state: &mut AgentChannelState,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
    ) -> Result<ActorState> {
        use futures::stream::TryStreamExt;
        let agent_name = self.body.scoped_name();

        if !self.turn_under_way(state)?.may_call_model() {
            warn!(
                "Agent {} {} asked its model {} times in one turn; the turn is given up",
                self.id(),
                agent_name,
                MAX_MODEL_CALLS
            );
            self.give_up(state, GivenUpReason::CallLimit { calls: MAX_MODEL_CALLS }, output).await;
            return Ok(ActorState::Idle);
        }
        // What was said since the last call, for this one to take into
        // account (issue 431) - once it is sure to be made, and before the
        // size of the context is judged -, followed by a prompt part that
        // tells the model so: it is to go on with its work rather than lose
        // its thread, and to answer what it was asked there, since no other
        // turn follows for it. Stored before it is committed.
        if self.body.take_in_during_turn(state, rx).await {
            let heard = self.body.runtime.prompts().render(HEARD_WHILE_WORKING, ())?;
            self.turn_under_way(state)?.place_turn_prompt(MessageRole::System, heard);
            self.body.store(state).await;
        }
        let turn = &mut self.turn_under_way(state)?;
        if self.due_activity(turn).is_some() {
            return Ok(ActorState::Busy);
        }
        turn.count_model_call();

        let cancelled = self.body.control.token();
        // The turn's context - prompt parts, a planning nudge among them if
        // `planning` is wired in, and the tools the turn began with
        // (issue 137); it fails if it cannot be resolved.
        let (messages, tools) = turn.full_context().await?;
        let initiator = turn.situation().initiator();
        let mut response = self.model_client.chat_completion(initiator, &messages, &tools).await;
        loop {
            // A cancel wins over the next chunk, and returning drops the
            // stream - and with it the request to the model.
            // Interrupted, the step stands where it began: whether it is
            // cancelled, given up or resumed later is the run loop's to
            // decide (issues 152, 377).
            let next = tokio::select! {
                biased;
                _ = cancelled.cancelled() => {
                    info!("Interrupting the model call of agent {} {}", self.id(), agent_name);
                    return Ok(ActorState::Planning);
                }
                next = response.try_next() => next.with_context(|| "Error during the model's stream".to_string())?,
            };
            let Some(event) = next else { break };

            match event {
                MessageEvent::Partial(mut message) => {
                    stamp(&mut message, turn, self.body.reasoning_visibility());
                    if let Some(msg) = self.respond(message).await? {
                        turn.show(msg, output).await?;
                    }
                }
                MessageEvent::Complete(mut message) => {
                    stamp(&mut message, turn, self.body.reasoning_visibility());
                    // A message the emit processors drop is not said, and its calls are not run:
                    // a call runs only with the message that carries it (issue 557).
                    // Labelled again as it left them, so that the calls that run carry what their
                    // tools declare. One dropped ends a step as an answer without calls does.
                    let processed = self.respond(message).await?;
                    let converged = processed.as_ref().is_none_or(|m| m.tool_calls.is_empty());
                    if let Some(mut message) = processed {
                        label(&mut message, turn, self.body.reasoning_visibility());
                        self.request_approvals(&mut message.tool_calls, turn, output).await?;
                        turn.say(message, output).await?;
                    }
                    // An answer without tool calls ends a step of a plan -
                    // the next one begins with another model call - or the
                    // plan itself.
                    if converged {
                        for event in turn.plan_converged()? {
                            turn.send_event(event, output).await?;
                        }
                        if turn.plan_progress().is_some() {
                            return Ok(ActorState::Planning);
                        }
                    }
                    if !turn.tool_calls().is_empty() {
                        return Ok(ActorState::ExecutingTools);
                    }
                }
            }
        }

        Ok(ActorState::Reflecting)
    }

    /// The first of its activities due before the next model call of `turn`
    /// that the turn did not try since its last call (issue 464).
    fn due_activity(&self, turn: &Turn<'_>) -> Option<&ComponentImpl<dyn ActivityProvider>> {
        let situation = turn.situation();
        self.activities
            .iter()
            .find(|activity| !turn.tried_activity(&activity.id) && activity.is_due(&situation))
    }

    /// Carries out the activity due before the next model call of the turn
    /// under way (`due_activity`, issue 284), telling the users that it does
    /// so (`ActivityStarted`) and what came of it (`ActivityFinished`). Done
    /// once before the call; the call follows whatever came of it, after any
    /// other activity due. A cancel ends it, as it ends a call, and a stop
    /// leaves it to be carried out again as the turn resumes; a failure ends
    /// the turn - of a compaction, the call it was to make room for would not
    /// fit.
    ///
    /// Carried out, the actor goes on to `Planning` and stores its state
    /// before `ActivityFinished` announces it, as `end_turn` does before
    /// `TurnFinished` (issue 405): whoever reacts to it - a user interface
    /// reading what the agent uses - reads the context as it is now.
    async fn handle_busy(
        &self,
        state: &mut AgentChannelState,
        output: &dyn EventSender,
    ) -> Result<ActorState> {
        let mut turn = self.turn_under_way(state)?;
        // Asked again as `handle_planning` asked; should none be due any more, the call is made.
        let Some(activity) = self.due_activity(&turn) else {
            return Ok(ActorState::Planning);
        };
        let name = activity.activity().to_string();
        let turn_id = turn.turn_id();
        turn.send_event(ActorEvent::ActivityStarted { turn_id, activity: name.clone() }, output)
            .await?;
        let cancelled = self.body.control.token();
        // Interrupted, the step stands where it began, as a model call does.
        let carried_out = tokio::select! {
            biased;
            _ = cancelled.cancelled() => {
                info!("Interrupting agent {} {}, {}", self.id(), turn.agent_name(), name);
                return Ok(ActorState::Busy);
            }
            carried_out = activity.carry_out(&mut turn) => carried_out,
        };
        let said = carried_out
            .with_context(|| format!("component '{}' failed at {}", activity.id, name))?;
        // Tried once it is done, not as it begins: one cut short by a stop is
        // carried out again as the turn resumes in `Busy`.
        turn.try_activity(&activity.id);
        self.settle(state, ActorState::Planning).await;
        self.turn_under_way(state)?
            .send_event(
                ActorEvent::ActivityFinished { turn_id, activity: name, output: said },
                output,
            )
            .await?;
        Ok(ActorState::Planning)
    }

    /// Runs the tool calls that are ready (Approved, or newly-approved on resume from
    /// WaitingForUser), one after another in the order the model made them, up to the first that
    /// waits for a person (`ToolCalls::to_run`), each stored as running before it starts and with
    /// its result as it ends (issue 20): a cut-off leaves a call that may have run, not one told as
    /// not executed, and loses no result - as far as storing succeeds, whose failure is logged.
    /// Loops back to Planning once all calls for this step have results, or parks in
    /// WaitingForUser if some are still Pending.
    async fn handle_executing_tools(
        &self,
        state: &mut AgentChannelState,
        output: &dyn EventSender,
    ) -> Result<ActorState> {
        let mut turn = self.turn_under_way(state)?;
        // Captured before running the calls: a `create_plan` call among them
        // sets the plan as a side effect of executing it, and the result
        // must be classified against the state that produced the call (same
        // as the assistant message that triggered it), not the state that
        // call itself just brought about.
        let progress_before = turn.plan_progress();
        // The calls are internal as the message that made them is (`stamp`):
        // a step of a plan, not its final answer - one made while
        // finalizing is not, as its message is not.
        let internal = turn.in_plan_step();
        // A cancel, stop or leaving interrupts the call under way, and no
        // further call is started (issue 161); those left without a result
        // are abandoned as the turn ends, or - stopped - told the model as
        // not executed when the turn resumes (issues 75, 377). What happens
        // to the turn is the run loop's: it takes the interrupt after this
        // step. A user may interrupt one call alone, running or still to run in this step - not
        // one behind a call waiting for a person -, and the step goes on (issue 276).
        let cancelled = self.body.control.token();
        let to_run = turn.tool_calls().to_run();
        let ids = to_run.iter().filter_map(|(_, call, _)| call.id.clone());
        let mut by_user = self.call_interrupts.begin(turn.turn_id(), ids);
        for (index, call, answers) in to_run {
            if cancelled.is_cancelled() {
                return Ok(ActorState::ExecutingTools);
            }
            let mut interrupt = call.id.as_ref().and_then(|id| by_user.remove(id));
            let skipped = interrupt.as_mut().and_then(|interrupt| interrupt.try_recv().ok());
            let mut turn = self.turn_under_way(state)?;
            if let Some(by) = skipped {
                turn.tool_calls().skip(index, &by);
                self.body.store(state).await;
                continue;
            }
            turn.tool_calls().start(index);
            self.body.store(state).await;
            let mut turn = self.turn_under_way(state)?;
            let result = self
                .tool_executor
                .execute(
                    &call,
                    answers.as_ref(),
                    &mut turn,
                    interruption(&self.body.control, cancelled.clone(), interrupt),
                )
                .await;
            turn.tool_calls().record(index, result);
            self.body.store(state).await;
        }
        let mut turn = self.turn_under_way(state)?;
        // Once every call has its result, the turn keeps the tool message for
        // the model (issue 83). A tool result is only ever "final" (shown as
        // the real answer) when it's not part of executing an in-progress
        // plan - mirrors the same internal/final rule applied to the
        // assistant message that triggered it.
        if let Some(tool_message) = turn.tool_calls().collect(internal) {
            turn.say(tool_message, output).await?;

            // A plan was just created, or extended after already reaching
            // Finalizing, by a create_plan call in this batch (progress only
            // ever changes here as a result of that - a plain append to an
            // already-in-progress plan leaves progress untouched). Announce
            // the step it now points at (or finalize immediately for an
            // empty plan) now that the tool-result message reporting the
            // create_plan call is already in place - this must not happen
            // inside the execution of `create_plan` itself, since that
            // would land a message between the assistant's tool-call message
            // and its own tool result.
            let progress_after = turn.plan_progress();
            if progress_after != progress_before {
                if let Some(PlanProgress::Step(idx)) = progress_after {
                    if let Some(started) = turn.advance_plan(idx)? {
                        turn.send_event(started, output).await?;
                    }
                }
            }

            // A tool asked for the turn to end (the stop tool): it ends
            // with this tool step, without asking the model again; the
            // state it asked for is taken up when reflecting.
            if turn.requested_state().is_some() {
                Ok(ActorState::Reflecting)
            } else {
                Ok(ActorState::Planning)
            }
        } else {
            Ok(ActorState::WaitingForUser)
        }
    }
}

/// The text of what the model is told after what was said while it worked
/// (issue 431), in the prompt catalogue.
const HEARD_WHILE_WORKING: &str = "agents.heard_while_working";

/// Withdraws the requests of the calls a turn `abandoned` as it ended, in
/// its contexts (`answering`), so that nobody is asked any longer to decide
/// on, or answer for, a call that will not run (issue 148) - the counterpart of
/// `AgentActor::request_approvals`. Every abandoned call that waited for
/// an approval - the approver ignores what it does not hold - and every one
/// that waited for answers, whose questions are closed for those they were
/// shown to (issue 165).
async fn withdraw_requests(
    answering: &Answering,
    abandoned: &[ToolCallState],
    output: &dyn EventSender,
) -> Result<()> {
    for call in abandoned {
        let Some(withdrawn) = call.withdrawal() else { continue };
        answering.send(withdrawn, output).await?;
    }
    Ok(())
}

/// Makes `message` of the model the agent's: its sender, its turn
/// (issue 235) - partial ones too, which the turn never keeps - its labels
/// (`label`), and whether it is internal - part of executing a plan
/// (`Turn::in_plan_step`); the final answer after the last step is
/// not, and must reach the user live. `reasoning_visibility` as for
/// `label`.
fn stamp(message: &mut Message, turn: &Turn, reasoning_visibility: Visibility) {
    message.sender_name = turn.agent_name().to_string();
    message.sender_id = ActorId::Agent(turn.situation().agent_id());
    message.turn_id = Some(turn.turn_id());
    label(message, turn, reasoning_visibility);
    message.internal = turn.in_plan_step();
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
        let declared = turn.tools().find(|t| t.name == call.function_name);
        call.visibility = declared.map(|t| t.visibility).unwrap_or_default();
        call.presentation = declared.map(|t| t.presentation).unwrap_or_default();
    }
    // What the model produces is derived from what the turn has seen: it
    // carries the turn's label, at most the channel's classification as
    // the turn began with it (issue 168).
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

    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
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
        self.reconcile(&mut state, &*output).await;
        if self.body.control.state().in_turn() {
            info!(
                "AgentActor {} resumes a turn in state {:?}",
                self.id(),
                self.body.control.state()
            );
        }
        // Whatever step they resume at, its turns may wait for approvals - the one that runs and
        // those set aside (issue 602): one stored right after asking resumes executing its tools,
        // then waits.
        let resumed: Vec<ThreadId> = state
            .threads
            .iter()
            .filter(|(_, part)| {
                part.turn.as_ref().is_some_and(|turn| turn.step != ActorState::Cancelling)
            })
            .map(|(thread, _)| *thread)
            .collect();
        for thread in resumed {
            if let Some(mut turn) = self.body.turn(&mut state, thread) {
                if let Err(e) = self.request_pending(&mut turn, &*output).await {
                    warn!("AgentActor {} cannot ask again for the approvals and answers it waits for: {:#}", self.id(), e);
                }
            }
        }

        // The turn given up in a thread because its answer was asked for again (issues 235, 602),
        // until a turn begins there: the request that is on its way finds it so.
        let mut given_up_for: BTreeMap<ThreadId, TurnId> = BTreeMap::new();
        loop {
            // Every step announces what the steps before moved it to, and
            // tells its channel what they recorded of what it saw.
            self.body.announce_state(&*output).await;
            self.body.tell_recorded(&mut state, &*output).await;
            let current_state = self.body.control.state();
            // Idle and Sleeping may consume no event before the actor's input
            // channel closes (Ok(None)) - that's the only way this loop ends.
            // Every other state always produces a next state.
            let span = agent_span(
                self.body.agent_id(),
                &self.body.scoped_name(),
                current_state,
                self.body.under_way(&state).map(|t| &t.work.event_context),
            );

            // Before every step of a turn: a turn that no longer flows into
            // its channel - lowered meanwhile - is given up, whatever it was
            // about to do; nothing of it is run or taken over (issue 141).
            if let Some(under_way) = self.body.under_way(&state).filter(|_| current_state.in_turn())
            {
                if let Some(channel) = self.lowered(under_way) {
                    info!(
                        "Agent {} {} gives up its turn: the channel was lowered to {}",
                        self.id(),
                        self.body.scoped_name(),
                        channel
                    );
                    self.give_up(&mut state, GivenUpReason::Lowered { channel }, &*output)
                        .instrument(span)
                        .await;
                    self.settle(&mut state, ActorState::Idle).await;
                    continue;
                }
            }

            // Between turns the actor works on its state; a step of a turn
            // on the turn under way.
            let result = async {
                Ok::<_, Error>(match current_state {
                    // Carrying out a command is a part of waiting, and ends
                    // within it; found here, it was cut short.
                    ActorState::Idle | ActorState::Sleeping | ActorState::CarryingOutCommand => {
                        self.handle_waiting(&mut state, &mut rx, &mut given_up_for, &*output)
                            .await?
                    }
                    // A turn that waits for a person is set aside, stored at that step, and the
                    // agent goes on between turns (issue 602): what settles it is taken in there.
                    ActorState::WaitingForUser => {
                        self.body.control.set_aside(Aside::WaitingForAPerson);
                        Some(ActorState::Idle)
                    }
                    ActorState::Planning => {
                        Some(self.handle_planning(&mut state, &mut rx, &*output).await?)
                    }
                    ActorState::ExecutingTools => {
                        Some(self.handle_executing_tools(&mut state, &*output).await?)
                    }
                    ActorState::Busy => Some(self.handle_busy(&mut state, &*output).await?),
                    ActorState::Cancelling => {
                        Some(self.handle_cancelling(&mut state, &*output).await?)
                    }
                    ActorState::Reflecting => {
                        Some(self.handle_reflecting(&mut state, &mut rx, &*output).await?)
                    }
                })
            }
            .instrument(span.clone())
            .await;

            // A failure inside a turn ends the turn, not the agent (issue 02).
            // Errors in the waiting states are the transport's and still end
            // the actor.
            let next_state = match result {
                Ok(next) => next,
                Err(e) if current_state.in_turn() => {
                    self.fail_turn(&mut state, &e, &*output).instrument(span.clone()).await;
                    Some(ActorState::Idle)
                }
                Err(e) => return Err(e),
            };

            // What `cancel`, `stop` or `end` asked for is decided here, after the step it
            // interrupted, and nowhere else (issue 152). Told to leave, the actor is leaving the
            // channel: a turn under way is not resumed later, so it is given up rather than stored
            // to be resumed (issues 75, 145), and the channel is told - its farewell, which the
            // channel takes until its task has ended (issue 262). Told to stop, it stores the step
            // that comes next below and ends there (issue 377).
            let interrupt = self.body.control.take_interrupt();
            if interrupt == Some(Interrupt::Leave) {
                self.give_up_every_turn(&mut state, &*output).await;
                self.settle(&mut state, ActorState::Idle).await;
                break;
            }
            // Its answer asked for again (issue 235): the turn is given up,
            // nothing of it having reached the channel's history, and the
            // request that is on its way begins the next one. One that came
            // as the turn ended finds nothing left to give up; the request
            // then finds its turn over.
            if interrupt == Some(Interrupt::Retry) && next_state.is_some_and(|next| next.in_turn())
            {
                if let Some((thread, turn)) = self.body.control.under_way() {
                    given_up_for.insert(thread, turn);
                }
                self.give_up(&mut state, GivenUpReason::Retried, &*output)
                    .instrument(span.clone())
                    .await;
                self.settle(&mut state, ActorState::Idle).await;
                continue;
            }

            // The state goes on first, then it is stored: what a crash leaves
            // in the store is the step that comes next, not the one that is
            // done - resuming it neither repeats a model call whose answer is
            // already in the turn nor asks the model before a tool result is
            // in (issue 85).
            if let Some(next) = next_state {
                // A cancel ends a turn still under way, whatever its step
                // returned; one that came as the turn ended finds nothing
                // left to end.
                let cancelled = interrupt == Some(Interrupt::Cancel) && next.in_turn();
                self.body.control.go_to(if cancelled { ActorState::Cancelling } else { next });
            }
            self.body.store(&mut state).await;
            // Channel is closed, actor wants to quit; or the channel stops,
            // and the turn is resumed when it runs again (issue 377).
            if next_state.is_none() || interrupt == Some(Interrupt::Stop) {
                break;
            }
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
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::store::EntityKind;
    use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
    use caelumora_domain::tool::{ToolDescription, ToolSet, ToolVisibility};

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
        let mut turn = Turn::under_way(agent, &mut agent_channel_state);

        let mut partial = answer(&[]);
        stamp(&mut partial, &turn, Visibility::Channel);
        assert_eq!(
            partial.turn_id,
            Some(turn.turn_id()),
            "a partial message too, which the turn never keeps"
        );
        let mut message = answer(&["shown", "call_only", "unknown"]);
        stamp(&mut message, &turn, Visibility::Channel);

        assert_eq!(
            (message.sender_id, message.sender_name.as_str()),
            (ActorId::Agent(agent), "agent")
        );
        assert_eq!(message.turn_id, Some(turn.turn_id()));
        assert!(!message.internal, "no plan under way");
        assert_eq!(message.classification, Classification::PUBLIC, "the turn has seen nothing yet");
        turn.see(&Classification::general(Confidentiality::Internal));
        stamp(&mut message, &turn, Visibility::Channel);
        assert_eq!(
            message.classification,
            Classification::general(Confidentiality::Internal),
            "as what it has seen"
        );
        turn.see(&Classification::general(Confidentiality::StrictlyConfidential));
        stamp(&mut message, &turn, Visibility::Channel);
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
            let mut turn = Turn::under_way(agent, &mut agent_channel_state);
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
            label(&mut message, &turn, personality);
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
