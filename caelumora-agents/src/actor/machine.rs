//! What an agent run here decides (issue 667): where it stands, and what comes next from there
//! and from what reaches it - a move at a time, none of which awaits anything.
//!
//! The machine works on the agent's state in its channel. A move changes the state, tells what it
//! did (`Telling`) and hands its shell what it leaves to do (`Moved`): what a turn staged, to be
//! committed, whether to store, what to tell - which the shell carries out in this order -, and
//! what comes next (`Next`) - the next move, a step of the turn under way (`Step`), taking in what
//! was said while it worked, or waiting for what reaches the agent. What takes long or
//! reaches out is the shell's: a step's end comes back to the machine (`step_ended`), as what was
//! taken in does (`take`).
//!
//! A step borrows nothing of the state: what it reads the move that starts it copies (`Step`). In
//! this stage the shell runs one step at a time; where the agent stands is still kept by its run
//! control (`RunControl`), which the machine moves as the run loop did, and asks for the signals it
//! holds after every handling of a step (issue 152).

use super::body::{retry_target, AgentBody};
use super::call_interrupts::CallInterrupts;
use super::intake::TakenIn;
use super::run_control::{Aside, Interrupt};
use crate::activity::{ActivityOutput, ActivityProvider};
use crate::error::failure_message;
use crate::telling::Telling;
use crate::turn::{
    CommittedTurn, ModelRequest, StagedCommit, TurnChanges, TurnSnapshot, TurnUnderWay,
    MAX_MODEL_CALLS,
};
use anyhow::{Context, Error, Result};
use caelumora_api::actor::Answering;
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::envelope_span;
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope, RetryTarget};
use caelumora_domain::agent::{AgentChannelState, RetryRefused};
use caelumora_domain::approval::{ApprovalStatus, ApprovalVerdict};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, PromptPart};
use caelumora_domain::course::{Ending, Landing, ToolStep};
use caelumora_domain::message::{Message, MessageRole};
use caelumora_domain::question::Answers;
use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolCallState, ToolSet};
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::turn::{GivenUpReason, TurnState};
use caelumora_domain::work::TurnId;
use chrono::Utc;
use std::collections::{BTreeMap, HashMap};
use std::mem;
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::{debug, error, info, warn};

/// The text of what the model is told after what was said while it worked (issue 431), in the
/// prompt catalogue.
const HEARD_WHILE_WORKING: &str = "agents.heard_while_working";

/// What the shell took in for the machine while it waited, or before a model call.
pub(super) enum Input {
    /// A batch taken in between turns (`AgentBody::hear`): the request to answer, the retries,
    /// what settles a turn set aside; a command in it was carried out already.
    TakenIn(Box<TakenIn>),
    /// Whether what was said in the turn's thread while it worked was taken in, before its next
    /// model call (issue 431).
    HeardDuringTurn(bool),
    /// The agent was woken, or its run control asked for something, while it waited.
    Woken,
    /// The agent's input is closed: the run ends.
    Closed,
}

/// A step of the turn under way, for the shell to run, with what it reads, copied as it starts
/// (issue 667): it borrows nothing of the agent's state.
pub(super) enum Step {
    /// Offer the new turn the tools of its work and assemble its context (`StepEnd::Prepared`),
    /// from `state`, a copy of the agent's state with the turn begun.
    Prepare { state: Box<AgentChannelState> },
    /// Ask the model with `request`, labelling what it produces and admitting its calls as `turn`
    /// is (`StepEnd::Answered`, `StepEnd::StreamEnded`).
    CallModel { request: ModelRequest, turn: Arc<TurnSnapshot> },
    /// Carry out the activity at `activity` among the agent's on its branch and the view of its
    /// turn in `state`, a copy of the agent's state (`StepEnd::ActivityDone`).
    CarryOut { activity: usize, state: Box<AgentChannelState> },
    /// Run the call at `index` of the turn's tool step with the answers to its questions, reading
    /// `turn` as it stood when the call started; `by_user` tells who interrupted it alone, if it
    /// can be (issue 276).
    RunCall {
        index: usize,
        call: Box<ToolCall>,
        answers: Option<Answers>,
        by_user: Option<oneshot::Receiver<String>>,
        turn: Arc<TurnSnapshot>,
    },
}

/// How a step ended, with what it brought.
pub(super) enum StepEnd {
    /// A new turn's tools and its context (`ContextProvider`).
    Prepared { tool_sets: Vec<ToolSet>, parts: Vec<PromptPart>, knowledge: Vec<KnowledgeRef> },
    /// The model answered: the complete message as it left the emit processors (`None`: they
    /// dropped it), its calls as the tool guard admitted them, and how what the call was given
    /// along is classified (`seen`); its partials the step showed.
    Answered { message: Option<Message>, admitted: Vec<ToolCallState>, seen: Vec<Classification> },
    /// The model's stream ended without a complete message.
    StreamEnded { seen: Vec<Classification> },
    /// The activity at `activity` was carried out.
    ActivityDone { activity: usize, output: ActivityOutput },
    /// The call at `index` ran - or was broken off -, with what it changes of its turn
    /// (`ToolExecutor::execute`).
    CallDone { index: usize, result: ToolCallResult, changes: TurnChanges },
    /// Broken off by the turn's end or a stop: nothing of it is kept, and the turn stands where
    /// it stood.
    Interrupted,
    /// An error of the turn: it is given up (issue 02).
    Failed(Error),
}

/// What a move leaves its shell to do: its effects, which the shell carries out in the order of
/// the fields - commit, store, tell, drop what was answered (issues 65, 85, 405) -, then what comes
/// next. A move that does nothing yet carries what it did over to the next (`Moved::default`).
#[derive(Default)]
pub(super) struct Moved {
    /// What the turns the move ended staged, for the kernel to commit (issue 518).
    pub(super) committed: Vec<StagedCommit>,
    /// Whether the move changed what is stored.
    pub(super) store: bool,
    /// What the move did, to tell the channel once it is stored.
    pub(super) told: Telling,
    /// The thread and the initiator of the turn the move ended: a request to respond of the
    /// initiator, the very next event in the thread, the turn answered too (issue 567), and it is
    /// dropped and the state stored.
    pub(super) drop_answered: Option<(ThreadId, ActorId)>,
    /// What comes after the move.
    pub(super) next: Next,
}

/// What comes after a move: exactly one.
#[derive(Default)]
pub(super) enum Next {
    /// The next move from where the agent stands (`AgentMachine::advance`).
    #[default]
    Advance,
    /// A step of the turn under way, whose end the machine takes (`AgentMachine::step_ended`).
    Start(Step),
    /// Take in what was said in the turn's thread while it worked (`Input::HeardDuringTurn`).
    Hear,
    /// Wait for what reaches the agent (`AgentMachine::take`).
    Wait,
    /// The run has ended.
    Exit,
}

/// The state machine of an agent run here, over what it decides by - its body, its activities, the
/// calls a user may interrupt - and its state in its channel.
pub(super) struct AgentMachine<'a> {
    body: &'a AgentBody,
    /// What the agent does of its own accord before a model call, in the order of its components
    /// (issue 464).
    activities: &'a [ComponentImpl<dyn ActivityProvider>],
    /// The calls of its turn's tool step that a user may interrupt on their own (issue 276).
    call_interrupts: &'a CallInterrupts,
    state: &'a mut AgentChannelState,
    /// The turn given up in a thread because its answer was asked for again (issues 235, 602),
    /// until a turn begins there: the request that is on its way finds it so.
    given_up_for: BTreeMap<ThreadId, TurnId>,
    /// The request the turn being prepared answers.
    preparing: Option<Envelope>,
    /// Who interrupts a call of the tool step under way alone, by the call's id (issue 276), from
    /// its first call to its last.
    by_user: Option<HashMap<String, oneshot::Receiver<String>>>,
    /// What the move tells.
    telling: Telling,
    /// What the move committed.
    committed: Vec<StagedCommit>,
    /// The thread and the initiator of the turn the move ended (`Moved::drop_answered`).
    answered_by: Option<(ThreadId, ActorId)>,
    /// Whether the move changed what is stored.
    changed: bool,
    /// Whether the run has ended.
    ended: bool,
}

impl<'a> AgentMachine<'a> {
    /// The machine of the agent of `body`, with its `activities` and `call_interrupts`, over its
    /// `state`.
    pub(super) fn new(
        body: &'a AgentBody,
        activities: &'a [ComponentImpl<dyn ActivityProvider>],
        call_interrupts: &'a CallInterrupts,
        state: &'a mut AgentChannelState,
    ) -> Self {
        Self {
            body,
            activities,
            call_interrupts,
            state,
            given_up_for: BTreeMap::new(),
            preparing: None,
            by_user: None,
            telling: Telling::default(),
            committed: Vec::new(),
            answered_by: None,
            changed: false,
            ended: false,
        }
    }

    /// The state the machine works on, for the shell to take in into or store.
    pub(super) fn state(&mut self) -> &mut AgentChannelState {
        self.state
    }

    /// The first move, as the run starts: in each of `stale` - the threads whose membership ended
    /// or changed since what the agent stored there began (`AgentBody::stale_threads`, issue
    /// 659) - its turn, running or set aside, is given up as one it left, and its part renewed
    /// (`AgentBody::renew`); a turn that ran there leaves it idle. Then whatever step they resume
    /// at, its turns ask again for the approvals and answers they wait for (issues 172, 602): the
    /// approver holds them only in memory and starts empty after a restart.
    pub(super) fn start(&mut self, stale: &[(ThreadId, Option<Position>)]) -> Moved {
        if !stale.is_empty() {
            let ran = self.body.control.thread();
            for (thread, _) in stale {
                self.give_up_left(*thread);
            }
            self.body.renew(self.state, stale);
            if ran.is_some_and(|ran| stale.iter().any(|(thread, _)| *thread == ran)) {
                self.go_to(ActorState::Idle);
            }
            self.changed = true;
        }
        if self.standing().in_turn() {
            info!("AgentActor {} resumes a turn in state {:?}", self.body.id(), self.standing());
        }
        let resumed: Vec<ThreadId> = self
            .state
            .threads
            .iter()
            .filter(|(_, part)| {
                part.turn.as_ref().is_some_and(|turn| turn.standing() != ActorState::Cancelling)
            })
            .map(|(thread, _)| *thread)
            .collect();
        for thread in resumed {
            let Some(mut turn) = self.body.turn(self.state, thread) else { continue };
            for request in turn.tool_calls().requests() {
                turn.tell(request, &mut self.telling);
            }
        }
        self.moved(Next::Advance)
    }

    /// One move from where the agent stands.
    pub(super) fn advance(&mut self) -> Moved {
        let standing = self.standing();
        if standing != ActorState::ExecutingTools {
            self.by_user = None;
        }
        // Before every step of a turn: a turn that no longer flows into its channel - lowered
        // meanwhile - is given up, whatever it was about to do; nothing of it is run or taken
        // over (issue 141).
        if standing.in_turn() {
            let under_way = self.body.under_way(self.state);
            if let Some(channel) = under_way.and_then(|turn| self.body.lowered(&turn.work)) {
                info!(
                    "Agent {} {} gives up its turn: the channel was lowered to {}",
                    self.body.id(),
                    self.body.scoped_name(),
                    channel
                );
                self.give_up(GivenUpReason::Lowered { channel });
                self.go_to(ActorState::Idle);
                return self.moved(Next::Advance);
            }
        }
        match standing {
            // Carrying out a command is a part of waiting, and ends within it; found here, it was
            // cut short. A turn set aside asked to end, or one that goes on, comes first (issue
            // 602).
            ActorState::Idle | ActorState::Sleeping | ActorState::CarryingOutCommand => {
                match self.take_up_set_aside() {
                    Some(next) => self.handled(Some(next)),
                    None => self.moved(Next::Wait),
                }
            }
            // A turn that waits for a person is set aside, stored at that step, and the agent goes
            // on between turns (issue 602): what settles it is taken in there.
            ActorState::WaitingForUser => {
                self.body.control.set_aside(Aside::WaitingForAPerson);
                self.handled(Some(ActorState::Idle))
            }
            ActorState::Planning => self.plan(),
            ActorState::Busy => self.busy(),
            ActorState::ExecutingTools => self.next_call(),
            ActorState::Cancelling => {
                let next = self.or_failed(|machine| machine.end_turn(true));
                self.handled(Some(next))
            }
            // A request to respond that is the very next event, in the turn's authority, the turn
            // answered too, and it is dropped (issue 567).
            ActorState::Reflecting => {
                let thread = self.body.control.thread();
                let initiator =
                    self.body.under_way(self.state).map(|t| t.work.event_context.initiator_id);
                let next = self.or_failed(|machine| machine.end_turn(false));
                self.answered_by = thread.zip(initiator);
                self.handled(Some(next))
            }
        }
    }

    /// Takes `input`, taken in by the shell.
    pub(super) fn take(&mut self, input: Input) -> Moved {
        match input {
            Input::Closed => self.handled(None),
            Input::Woken => self.handled(Some(self.standing())),
            Input::TakenIn(taken) => self.taken_in(*taken),
            Input::HeardDuringTurn(heard) => self.heard_during_turn(heard),
        }
    }

    /// Takes the end of the step it asked for last.
    pub(super) fn step_ended(&mut self, end: StepEnd) -> Moved {
        let next = match end {
            StepEnd::Failed(e) => {
                self.fail_turn(&e);
                ActorState::Idle
            }
            // The step stands where it began: whether it is cancelled, given up or resumed later
            // is decided on the signal that broke it off (issues 152, 377).
            StepEnd::Interrupted => self.standing(),
            StepEnd::Prepared { tool_sets, parts, knowledge } => {
                self.prepared(tool_sets, parts, knowledge)
            }
            StepEnd::Answered { message, admitted, seen } => {
                self.or_failed(|machine| machine.answered(message, admitted, &seen))
            }
            // A stream that ended without a complete message ends the answer as well.
            StepEnd::StreamEnded { seen } => self.or_failed(|machine| {
                let mut turn = machine.body.turn_under_way(machine.state)?;
                turn.see(&seen);
                if turn.ending().is_none() {
                    turn.end_as(Ending::Done { then: Landing::Awake });
                }
                machine.changed = true;
                Ok(ActorState::Reflecting)
            }),
            StepEnd::ActivityDone { activity, output } => {
                self.or_failed(|machine| machine.activity_done(activity, output))
            }
            // The calls of a step are one handling of it: the next move goes on with them, and
            // asks for a signal before the next call starts.
            StepEnd::CallDone { index, result, changes } => {
                return match self.body.turn_under_way(self.state) {
                    Ok(mut turn) => {
                        turn.take_call(&result, changes);
                        turn.tool_calls().record(index, result);
                        self.changed = true;
                        self.moved(Next::Advance)
                    }
                    Err(e) => {
                        self.fail_turn(&e);
                        self.handled(Some(ActorState::Idle))
                    }
                };
            }
        };
        self.handled(Some(next))
    }

    /// Where the agent stands (`RunControl::state`).
    fn standing(&self) -> ActorState {
        self.body.control.state()
    }

    /// What the move leaves its shell to do: what it committed, whether to store, what it told -
    /// then what the agent recorded meanwhile (`AgentBody::tell_recorded`) -, what the turn it
    /// ended answered, and `next` - or the run's end.
    fn moved(&mut self, next: Next) -> Moved {
        // What the agent recorded meanwhile - in the move, or as the shell took in - after what the
        // move did.
        self.body.tell_recorded(self.state, &mut self.telling);
        Moved {
            committed: mem::take(&mut self.committed),
            store: mem::take(&mut self.changed),
            told: mem::take(&mut self.telling),
            drop_answered: self.answered_by.take(),
            next: if self.ended { Next::Exit } else { next },
        }
    }

    /// The acts that follow a handling that came to `next` - `None` once the agent's input is
    /// closed. What `cancel`, `stop`, `retry` or `end` asked for is decided here, after the step it
    /// interrupted, and nowhere else (issue 152); then the agent goes on to `next` and is stored:
    /// what a crash leaves is the step that comes next, not the one that is done - resuming it
    /// neither repeats a model call whose answer is already in the turn nor asks the model before
    /// a tool result is in (issue 85).
    fn handled(&mut self, next: Option<ActorState>) -> Moved {
        let control = &self.body.control;
        let interrupt = control.take_interrupt();
        // Told to leave, the actor is leaving the channel: a turn under way is not resumed later,
        // so it is given up rather than stored to be resumed (issues 75, 145), and the channel is
        // told - its farewell, which the channel takes until its task has ended (issue 262).
        if interrupt == Some(Interrupt::Leave) {
            self.give_up_every_turn();
            self.go_to(ActorState::Idle);
            self.ended = true;
            return self.moved(Next::Advance);
        }
        // Its answer asked for again (issue 235): the turn is given up, nothing of it having
        // reached the channel's history, and the request that is on its way begins the next one.
        // One that came as the turn ended finds nothing left to give up; the request then finds
        // its turn over.
        if interrupt == Some(Interrupt::Retry) && next.is_some_and(ActorState::in_turn) {
            if let Some((thread, turn)) = control.under_way() {
                self.given_up_for.insert(thread, turn);
            }
            self.give_up(GivenUpReason::Retried);
            self.go_to(ActorState::Idle);
            return self.moved(Next::Advance);
        }
        if let Some(next) = next {
            // A cancel ends a turn still under way, whatever its step came to; one that came as
            // the turn ended finds nothing left to end.
            let cancelled = interrupt == Some(Interrupt::Cancel) && next.in_turn();
            if let Some(mut turn) = self.body.turn_under_way(self.state).ok().filter(|_| cancelled)
            {
                turn.end_as(Ending::Cancelled);
            }
            self.go_to(if cancelled { ActorState::Cancelling } else { next });
        }
        self.changed = true;
        // Its input closed, the actor quits; or the channel stops, and the turn is resumed when it
        // runs again (issue 377).
        if next.is_none() || interrupt == Some(Interrupt::Stop) {
            self.ended = true;
        }
        self.moved(Next::Advance)
    }

    /// Moves the agent to `next`.
    fn go_to(&mut self, next: ActorState) {
        self.body.control.go_to(next);
        self.changed = true;
    }

    /// What `step` comes to, or - failing - the turn given up as failed and the agent idle.
    fn or_failed(&mut self, step: impl FnOnce(&mut Self) -> Result<ActorState>) -> ActorState {
        step(self).unwrap_or_else(|e| {
            self.fail_turn(&e);
            ActorState::Idle
        })
    }

    // --- Between turns ------------------------------------------------------------------------

    /// Takes up a turn set aside, between turns (issue 602): one that `cancel` or `retry` asked to
    /// end - whether the agent sleeps or not - or else, awake, one that goes on by itself - settled
    /// meanwhile, or resumed after a restart (`AgentThreadState::has_work_under_way`) - runs again
    /// at the step it stands at (`RunControl::resume`). One asked to end is ended at once, from
    /// where it waits - taken over, or given up as `Retried`, its thread remembered in
    /// `given_up_for` for the request on its way - and the agent stands as it stood, asleep or
    /// idle - given up as lowered if it no longer flows into its channel. `None` if no turn set
    /// aside is to be taken up.
    fn take_up_set_aside(&mut self) -> Option<ActorState> {
        let control = &self.body.control;
        let asleep = control.state() == ActorState::Sleeping;
        let state = &*self.state;
        let goes_on =
            |thread: &ThreadId| state.thread(*thread).is_some_and(|part| part.has_work_under_way());
        let going_on = || control.waiting_threads().into_iter().find(goes_on);
        let thread = control
            .asked_aside(Aside::WaitingForAPerson)
            .map(|(thread, _)| thread)
            .or_else(|| going_on().filter(|_| !asleep))?;
        let turn = control.turn_under_way(thread);
        let step = state.turn(thread).map_or(ActorState::Idle, TurnState::standing);
        let Some(asked) = control.resume(thread, step)? else { return Some(step) };
        // One that no longer flows into its channel is given up as lowered (issue 141), as before
        // every step of a turn that runs.
        let lowered =
            self.body.under_way(self.state).and_then(|turn| self.body.lowered(&turn.work));
        if asked == Interrupt::Retry {
            if let Some(turn) = turn {
                self.given_up_for.insert(thread, turn);
            }
            self.give_up(GivenUpReason::Retried);
        } else if let Some(channel) = lowered {
            self.give_up(GivenUpReason::Lowered { channel });
        } else if let Err(e) = self.end_turn(true) {
            warn!(
                "Agent {} cannot end its turn set aside in thread {}: {:#}",
                self.body.id(),
                thread,
                e
            );
        }
        let stood = if asleep { ActorState::Sleeping } else { ActorState::Idle };
        self.go_to(stood);
        Some(stood)
    }

    /// Takes in a batch taken in between turns (`AgentBody::hear`, issue 222): what others said
    /// was perceived already - no turn, nothing asked of the policy (issues 85, 90). What settles
    /// a turn set aside is recorded (`settle_set_aside`). Else at most one turn begins, unless the
    /// agent sleeps, where only `wakeup()` ends the sleep. The channel woke the agent for the
    /// requests to answer again (issues 234, 235): one of them is judged (`retry`) - the one of
    /// the turn `given_up_for` it, whose answer is gone already, else the last - and the others
    /// are refused as asked again. A retry accepted and a request to respond in the same batch are
    /// one turn, answering the conversation as it stands, in the context of the request; a retry
    /// alone begins one in its own - stored, and told, with what preparing it brings.
    fn taken_in(&mut self, taken: TakenIn) -> Moved {
        if let Some(settling) = taken.settled {
            // A failure is the waiting turn's, not the agent's: it waits on.
            self.settle_set_aside(&settling);
            return self.handled(Some(self.standing()));
        }
        let (request, mut retries) = (taken.request, taken.retries);
        // Read once taken in, not before waiting: the channel wakes an agent before it delivers
        // the message that asks it, and the request comes in the same batch.
        let asleep = self.standing() == ActorState::Sleeping;
        let request = request.filter(|_| !asleep);
        let given_up_for = &self.given_up_for;
        let of_given_up = |retry: &Envelope| {
            given_up_for.get(&retry.context.thread_id).map(|t| RetryTarget::Turn(*t))
        };
        let judged = retries
            .iter()
            .rposition(|retry| retry_target(retry) == of_given_up(retry))
            .or(retries.len().checked_sub(1));
        let judged = judged.map(|at| retries.remove(at));
        self.body.refuse_retries(retries, RetryRefused::AskedAgain, &mut self.telling);
        let mut accepted = None;
        if let Some(retry) = judged {
            let given_up = self.given_up_for.get(&retry.context.thread_id).copied();
            let span = envelope_span(&retry.context, retry.event.kind());
            if span.in_scope(|| self.retry(&retry, given_up)) {
                accepted = Some(retry);
            }
        }
        let Some(answered) = request.or(accepted) else {
            return self.handled(Some(self.standing()));
        };
        self.begin_answer(&answered);
        self.preparing = Some(answered);
        // Neither stored nor told before it is prepared: a turn without its tools and context is
        // not to be resumed, and what is told follows what is stored.
        let prepare = Step::Prepare { state: Box::new(self.state.clone()) };
        Moved { next: Next::Start(prepare), ..Moved::default() }
    }

    /// Records what `envelope`, taken between turns, settles of the turn set aside in its thread
    /// (issue 602) - a decision on an approval, or the answers to questions, or that they were
    /// declined (issue 165) - or that someone left there, which leaves the questions nobody asked
    /// is left to answer unanswered (issue 482); who left the shell noted as it took it in. What
    /// the event leads to - questions an approved call now asks, the closing of questions
    /// answered, an approval withdrawn - is told; a call that may run now has the turn stand at
    /// `ExecutingTools` (`TurnState::standing`), to run it once it is taken up
    /// (`take_up_set_aside`). Answers that do not count - from someone not asked, to questions no
    /// longer open, not of the kind asked - are left out, logged without what they say, and the
    /// turn waits on.
    fn settle_set_aside(&mut self, envelope: &Envelope) {
        let thread = envelope.context.thread_id;
        let id = self.body.id();
        let Some(mut turn) = self.body.turn(self.state, thread) else {
            warn!("Agent {} has no turn set aside in thread {} to settle", id, thread);
            return;
        };
        let sender = envelope.context.sender_id;
        let sender_name = &envelope.context.sender_name;
        let settled = match envelope.event.clone() {
            ActorEvent::ApprovalGranted(r) => decided(id, &mut turn, r, ApprovalStatus::Approved),
            ActorEvent::ApprovalDenied(r) => decided(id, &mut turn, r, ApprovalStatus::Denied),
            ActorEvent::ApprovalTimedOut(r) => decided(id, &mut turn, r, ApprovalStatus::Timeout),
            ActorEvent::QuestionAnswered { id: questions, responses, .. } => turn
                .tool_calls()
                .answer(questions, sender, sender_name.clone(), responses)
                .map(|closed| vec![closed])
                .inspect_err(|e| {
                    info!(
                        "Agent {} leaves out an answer of {} to questions {}: {}",
                        id, sender, questions, e
                    );
                })
                .ok(),
            ActorEvent::QuestionDeclined { id: questions, .. } => turn
                .tool_calls()
                .decline(questions, sender, sender_name.clone())
                .map(|closed| vec![closed])
                .inspect_err(|e| {
                    info!(
                        "Agent {} leaves out that {} declined questions {}: {}",
                        id, sender, questions, e
                    );
                })
                .ok(),
            ActorEvent::ParticipantLeft { participant, .. } => {
                Some(turn.tool_calls().left(participant)).filter(|settled| !settled.is_empty())
            }
            _ => None,
        };
        let Some(events) = settled else { return };
        for event in events {
            turn.tell(event, &mut self.telling);
        }
        self.changed = true;
    }

    /// Answers the `RetryRequested` in `request` (issues 234, 235), in its context continued in the
    /// agent's name, on the branch of the thread of the request (issue 602). The turn
    /// `given_up_for` it can be answered again, its answer being gone already; another turn is over
    /// (`Ended`); a message can be if it is the agent's last answer (`AgentChannelState::retried`).
    /// If it can, the agent says so with `RetryAccepted`, takes back what the retry replaces - in
    /// its transcript, and told with `MessageRevoked`, since its channel's history holds every
    /// message it said (issue 417) - and returns `true`: a turn is to begin, given the transcript
    /// as it stands. Otherwise it says why with `RetryRefused`.
    fn retry(&mut self, request: &Envelope, given_up_for: Option<TurnId>) -> bool {
        let Some(target) = retry_target(request) else { return false };
        let answering = Answering::to(request, self.body.id(), self.body.scoped_name());
        let thread = request.context.thread_id;
        let can = match target {
            RetryTarget::Turn(turn) if Some(turn) == given_up_for => Ok(Vec::new()),
            // Its last turn given up: answered anew after it, nothing taken back (issue 259).
            RetryTarget::Turn(turn) => {
                self.state.answers_again_after(thread, turn).map(|()| Vec::new())
            }
            RetryTarget::Message(message) => self.state.retried(thread, message, self.body.id()),
        };
        let taken_back = match can {
            Ok(taken_back) => taken_back,
            Err(reason) => {
                self.telling.tell(&answering, ActorEvent::RetryRefused { target, reason });
                return false;
            }
        };
        self.telling.tell(&answering, ActorEvent::RetryAccepted { target });
        let at = Utc::now();
        for message in taken_back {
            self.state.record_change(TranscriptEntry::Revoked { message, at });
            self.telling.tell(&answering, ActorEvent::MessageRevoked { message, at });
        }
        self.changed = true;
        true
    }

    /// Begins a turn in answer to the `ResponseRequested` - or the retry accepted - in `request`,
    /// in its context continued in the agent's name, with the channel as it is now, and tells
    /// `ResponseStarted`: what the turn is offered and given its first step prepares
    /// (`Step::Prepare`).
    fn begin_answer(&mut self, request: &Envelope) {
        let body = self.body;
        let (_, work) = body.work_for(request);
        let thread = request.context.thread_id;
        let turn_id = body.begin_turn(self.state, thread, work.given_as(body.profile));
        debug!(
            "Starting generating messages for agent {} {} in turn {}",
            body.id(),
            body.scoped_name(),
            turn_id
        );
        if let Some(turn) = body.turn(self.state, thread) {
            turn.tell(ActorEvent::ResponseStarted { turn_id }, &mut self.telling);
        }
    }

    /// The new turn prepared: offered the tools of its work (issue 290) and given its context; it
    /// goes on in `Planning`, and the request it answers finds no turn given up in its thread any
    /// more.
    fn prepared(
        &mut self,
        tool_sets: Vec<ToolSet>,
        parts: Vec<PromptPart>,
        knowledge: Vec<KnowledgeRef>,
    ) -> ActorState {
        let answered = self.preparing.take();
        let next = self.or_failed(|machine| {
            let mut turn = machine.body.turn_under_way(machine.state)?;
            turn.offer_tools(tool_sets);
            turn.set_context(parts, knowledge);
            Ok(ActorState::Planning)
        });
        if let Some(answered) = answered.filter(|_| next == ActorState::Planning) {
            self.given_up_for.remove(&answered.context.thread_id);
        }
        next
    }

    // --- A turn's steps -----------------------------------------------------------------------

    /// Before a model call: a turn that may make no more - `MAX_MODEL_CALLS` - is given up as
    /// `CallLimit` (issue 411), before its context is compacted for a call it will not make;
    /// else what was said meanwhile is taken in first (`Next::Hear`).
    fn plan(&mut self) -> Moved {
        match self.body.turn_under_way(self.state).map(|turn| turn.may_call_model()) {
            Ok(true) => self.moved(Next::Hear),
            Ok(false) => {
                warn!(
                    "Agent {} {} asked its model {} times in one turn; the turn is given up",
                    self.body.id(),
                    self.body.scoped_name(),
                    MAX_MODEL_CALLS
                );
                self.give_up(GivenUpReason::CallLimit { calls: MAX_MODEL_CALLS });
                self.handled(Some(ActorState::Idle))
            }
            Err(e) => {
                self.fail_turn(&e);
                self.handled(Some(ActorState::Idle))
            }
        }
    }

    /// What was said since the last call was taken in, if `heard` (issue 431) - once the call is
    /// sure to be made, and before the size of the context is judged -, followed by a prompt part
    /// that tells the model so: it is to go on with its work rather than lose its thread, and to
    /// answer what it was asked there, since no other turn follows for it. Then an activity due
    /// goes first (`Busy`); else the call is counted - and stored so - before it is made.
    fn heard_during_turn(&mut self, heard: bool) -> Moved {
        let prepared = self.body.turn_under_way(self.state).and_then(|mut turn| {
            if heard {
                let text = self.body.runtime.prompts().render(HEARD_WHILE_WORKING, ())?;
                turn.place_turn_prompt(MessageRole::System, text);
            }
            if due_activity(self.activities, &turn).is_some() {
                turn.take_up_activity();
                return Ok(None);
            }
            turn.count_model_call();
            let request = turn.model_request()?;
            Ok(Some(Step::CallModel { request, turn: Arc::new(turn.snapshot()) }))
        });
        self.changed = true;
        match prepared {
            Ok(None) => self.handled(Some(ActorState::Busy)),
            Ok(Some(call)) => self.moved(Next::Start(call)),
            Err(e) => {
                self.fail_turn(&e);
                self.handled(Some(ActorState::Idle))
            }
        }
    }

    /// The model answered `message` - `None` if the emit processors dropped it -, after the turn
    /// saw what the call was given along (`seen`, issue 282): said with its calls, as the tool
    /// guard `admitted` them, their approvals asked for. A message the emit processors drop is not
    /// said, and its calls are not run: a call runs only with the message that carries it (issue
    /// 557). An answer without calls ends a step of a plan - the next one begins with another model
    /// call - or the answer
    /// (`TurnUnderWay::answered`); one with calls goes on to run them.
    fn answered(
        &mut self,
        message: Option<Message>,
        admitted: Vec<ToolCallState>,
        seen: &[Classification],
    ) -> Result<ActorState> {
        let mut turn = self.body.turn_under_way(self.state)?;
        let telling = &mut self.telling;
        self.changed = true;
        turn.see(seen);
        let calls = message.as_ref().is_some_and(|m| !m.tool_calls.is_empty());
        if let Some(message) = message {
            if calls {
                for request in turn.tool_calls().register(message.id, admitted) {
                    turn.tell(request, telling);
                }
            }
            turn.say(message, telling);
        }
        if calls {
            return Ok(ActorState::ExecutingTools);
        }
        for event in turn.answered()? {
            turn.tell(event, telling);
        }
        Ok(if turn.ending().is_none() { ActorState::Planning } else { ActorState::Reflecting })
    }

    /// The activity due before the next model call (issue 284) - asked again as before the call;
    /// should none be due any more, the call is made -, told as it begins (`ActivityStarted`),
    /// then carried out.
    fn busy(&mut self) -> Moved {
        let started = self.body.turn_under_way(self.state).map(|mut turn| {
            let Some(activity) = due_activity(self.activities, &turn) else {
                turn.call_model_next();
                return None;
            };
            let name = self.activities[activity].activity().to_string();
            let started = ActorEvent::ActivityStarted { turn_id: turn.turn_id(), activity: name };
            turn.tell(started, &mut self.telling);
            Some(activity)
        });
        match started {
            Ok(Some(activity)) => {
                let state = Box::new(self.state.clone());
                self.moved(Next::Start(Step::CarryOut { activity, state }))
            }
            Ok(None) => {
                self.changed = true;
                self.handled(Some(ActorState::Planning))
            }
            Err(e) => {
                self.fail_turn(&e);
                self.handled(Some(ActorState::Idle))
            }
        }
    }

    /// The activity at `activity` was carried out: what it brought taken over
    /// (`TurnUnderWay::take_activity_output`) and tried - once it is done, not as it began: one
    /// cut short by a stop is carried out again as the turn resumes in `Busy` -, the call follows,
    /// after any other activity due. It is told as finished once stored (issue 405): whoever
    /// reacts to it - a user interface reading what the agent uses - reads the context as it is
    /// now. A failure ends the turn - of a compaction, the call it was to make room for would not
    /// fit.
    fn activity_done(&mut self, activity: usize, output: ActivityOutput) -> Result<ActorState> {
        let component = &self.activities[activity];
        let name = component.activity().to_string();
        let mut turn = self.body.turn_under_way(self.state)?;
        let said = turn
            .take_activity_output(&name, output)
            .with_context(|| format!("component '{}' failed at {}", component.id, name))?;
        turn.try_activity(&component.id);
        turn.call_model_next();
        let finished =
            ActorEvent::ActivityFinished { turn_id: turn.turn_id(), activity: name, output: said };
        turn.tell(finished, &mut self.telling);
        self.changed = true;
        Ok(ActorState::Planning)
    }

    /// The next of the tool calls that are ready, in the order the model made them, up to the
    /// first that waits for a person (`ToolCalls::to_run`), stored as running before it starts
    /// (issue 20): a cut-off leaves a call that may have run, not one told as not executed. The
    /// turn's end, a stop or leaving starts no further call (issue 161): those left without a
    /// result are abandoned as the turn ends, or - stopped - told the model as not executed when
    /// the turn resumes (issues 75, 377). A user may interrupt one call alone, running or still to
    /// run in this step - not one behind a call waiting for a person -, and the step goes on (issue
    /// 276); one interrupted before it ran is answered without running.
    ///
    /// Once every call has its result, the turn keeps the tool message for the model (issue 83),
    /// internal as the message that made the calls - a step of a plan, not its final answer -;
    /// then what came during the step, then what the successful calls ask of the course - a plan
    /// adopted after the message that answers its `create_plan` call, never between that call and
    /// its result, or the turn's end asked by a turn-end tool (issue 668). While a call waits for
    /// a person, the turn waits.
    fn next_call(&mut self) -> Moved {
        let mut turn = match self.body.turn_under_way(self.state) {
            Ok(turn) => turn,
            Err(e) => {
                self.fail_turn(&e);
                return self.handled(Some(ActorState::Idle));
            }
        };
        let by_user = self.by_user.get_or_insert_with(|| {
            let to_run = turn.tool_calls().to_run();
            let ids = to_run.into_iter().filter_map(|(_, call, _)| call.id);
            self.call_interrupts.begin(turn.turn_id(), ids)
        });
        while let Some((index, call, answers)) = turn.tool_calls().to_run().into_iter().next() {
            if self.body.control.token().is_cancelled() {
                return self.handled(Some(ActorState::ExecutingTools));
            }
            let mut interrupt = call.id.as_ref().and_then(|id| by_user.remove(id));
            let skipped = interrupt.as_mut().and_then(|interrupt| interrupt.try_recv().ok());
            self.changed = true;
            if let Some(by) = skipped {
                turn.tool_calls().skip(index, &by);
                continue;
            }
            turn.tool_calls().start(index);
            let call = Box::new(call);
            let turn = Arc::new(turn.snapshot());
            return self.moved(Next::Start(Step::RunCall {
                index,
                call,
                answers,
                by_user: interrupt,
                turn,
            }));
        }
        self.by_user = None;
        let internal = turn.internal();
        let Some((tool_message, ToolStep { calls, after_step, .. })) =
            turn.tool_calls().collect(internal)
        else {
            return self.handled(Some(ActorState::WaitingForUser));
        };
        self.changed = true;
        turn.close_step(tool_message, after_step, &mut self.telling);
        let next = turn.collected(&calls).map(|events| {
            for event in events {
                turn.tell(event, &mut self.telling);
            }
            if turn.ending().is_some() {
                ActorState::Reflecting
            } else {
                ActorState::Planning
            }
        });
        let next = next.unwrap_or_else(|e| {
            self.fail_turn(&e.into());
            ActorState::Idle
        });
        self.handled(Some(next))
    }

    // --- A turn's end -------------------------------------------------------------------------

    /// Takes the turn under way over and ends it - reflected on, or cancelled: nothing of it is
    /// reflected on - and returns where the agent lands: `Sleeping` once its answer is done and a
    /// turn-end tool asked for it (`stop`, `bye`: `Ending::Done` landing asleep), else `Idle` - a
    /// cancelled turn whatever was asked.
    ///
    /// What the turn staged for a system service - its notes, its memory - is committed by the
    /// kernel (`ActorRuntime::commit_staged`, issues 518, 607), which announces it, and the turn
    /// is stored, before what it said and its `TurnFinished` are told (issue 65): whoever reacts
    /// to it - another agent whose turn it starts, a user interface reloading notes - reads the
    /// state as the turn left it. The requests of the calls it abandoned are withdrawn (issue
    /// 148). The end is told even with no final messages - a plan cancelled before any step
    /// produced a visible answer still has to tell observers that generation stopped.
    fn end_turn(&mut self, cancelled: bool) -> Result<ActorState> {
        let turn = self.body.turn_under_way(self.state)?;
        // Read before the turn is taken over, which ends it.
        let next = match turn.ending() {
            Some(Ending::Done { then: Landing::Asleep }) if !cancelled => ActorState::Sleeping,
            _ => ActorState::Idle,
        };
        let turn_id = turn.turn_id();
        let CommittedTurn { final_messages, answering, abandoned_calls, staged } =
            turn.commit(cancelled, &mut self.telling);
        self.committed.push(staged);
        withdraw_requests(&answering, &abandoned_calls, &mut self.telling);
        let finished =
            ActorEvent::TurnFinished { turn_id, messages: final_messages, deferred: false };
        self.telling.tell(&answering, finished);
        self.changed = true;
        debug!(
            "Agent {} {} ended its turn{}",
            self.body.id(),
            self.body.scoped_name(),
            if cancelled { ", cancelled" } else { "" }
        );
        Ok(next)
    }

    /// Gives up the turn under way after `error`: logs the full error and gives the turn up as
    /// failed (issue 145), so that users see what went wrong instead of a turn that never ends.
    /// Between turns there is no turn to end, nor a request to answer in: it is logged only.
    fn fail_turn(&mut self, error: &Error) {
        let body = self.body;
        error!("Turn of agent {} {} failed: {:#}", body.id(), body.scoped_name(), error);
        self.give_up(GivenUpReason::Failed { message: failure_message(error) });
    }

    /// Gives up the turn under way and every turn set aside (issue 602), as it leaves the channel
    /// (`give_up_left`). Where it settles then is its caller's.
    fn give_up_every_turn(&mut self) {
        let control = &self.body.control;
        let threads: Vec<ThreadId> =
            control.thread().into_iter().chain(control.waiting_threads()).collect();
        for thread in threads {
            self.give_up_left(thread);
        }
    }

    /// Gives up the turn of `thread` - the one that runs, or one set aside there -, as one it
    /// left (`GivenUpReason::Left`), and has it no longer run or wait (`RunControl::let_go_of`).
    fn give_up_left(&mut self, thread: ThreadId) {
        self.give_up_in(thread, GivenUpReason::Left);
        self.body.control.let_go_of(thread);
    }

    /// Gives the turn under way up for `reason` (`give_up_in`); between turns there is nothing
    /// to give up.
    fn give_up(&mut self, reason: GivenUpReason) {
        let Some(thread) = self.body.control.thread() else { return };
        self.give_up_in(thread, reason);
    }

    /// Gives up the turn of `thread` for `reason` (issue 145) - failed, lowered, stopped, asked
    /// for again: its messages stay where they were said, followed by its end (issue 258) -
    /// recorded as lowered once the turn no longer flows into the channel (issue 141), whatever
    /// ended it, so that its model is given only which tools it called. The requests it still
    /// waited for are withdrawn (issue 148), and the channel's users are told with `TurnGivenUp`,
    /// with the reason recorded - also by an agent that was stopped: it is leaving the channel,
    /// which takes what it says until its task has ended (issue 262). Nothing if no turn is there.
    fn give_up_in(&mut self, thread: ThreadId, reason: GivenUpReason) {
        let Some(under_way) = self.state.turn(thread) else { return };
        let recorded = match self.body.lowered(&under_way.work) {
            Some(channel) => GivenUpReason::Lowered { channel },
            None => reason,
        };
        let turn_id = under_way.work.turn_id;
        let Some(turn) = self.body.turn(self.state, thread) else { return };
        let (answering, abandoned_calls) = turn.give_up(recorded.clone(), &mut self.telling);
        withdraw_requests(&answering, &abandoned_calls, &mut self.telling);
        self.telling.tell(&answering, ActorEvent::TurnGivenUp { turn_id, reason: recorded });
        self.changed = true;
    }
}

/// The first of `activities` due before the next model call of `turn` that the turn did not try
/// since its last call (issue 464), by its place among them.
fn due_activity(
    activities: &[ComponentImpl<dyn ActivityProvider>],
    turn: &TurnUnderWay<'_>,
) -> Option<usize> {
    let situation = turn.situation();
    let branch = turn.branch();
    activities.iter().position(|activity| {
        !turn.tried_activity(&activity.id) && activity.is_due(&situation, &branch)
    })
}

/// Records the approver's `decision` on the approval `response` names, with whose answers made it
/// (issue 419), and returns the requests it leads to; `None` if no call waits for it - one answered
/// while the approver decided, whose request it withdrew (issue 482), is left out as an answer no
/// longer open is.
fn decided(
    agent: ActorId,
    turn: &mut TurnUnderWay<'_>,
    response: ApprovalVerdict,
    decision: ApprovalStatus,
) -> Option<Vec<ActorEvent>> {
    let id = response.id;
    let events = turn.tool_calls().decide(id, decision, response.decisions);
    if events.is_none() {
        info!("Agent {} leaves out a decision on approval {}: no call waits for it", agent, id);
    }
    events
}

/// Withdraws the requests of the calls a turn `abandoned` as it ended, in its contexts
/// (`answering`), so that nobody is asked any longer to decide on, or answer for, a call that will
/// not run (issue 148): every abandoned call that waited for an approval - the approver ignores
/// what it does not hold - and every one that waited for answers, whose questions are closed for
/// those they were shown to (issue 165).
fn withdraw_requests(answering: &Answering, abandoned: &[ToolCallState], telling: &mut Telling) {
    for withdrawn in abandoned.iter().filter_map(ToolCallState::withdrawal) {
        telling.tell(answering, withdrawn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use caelumora_domain::actor::RequestReason;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_domain::work::Work;

    /// The body of an agent with a turn under way in its line, standing at `step`, and its state.
    fn under_way(step: ActorState) -> (AgentBody, AgentChannelState) {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        body.begin_turn(&mut state, ThreadId::default(), work);
        body.control.go_to(step);
        (body, state)
    }

    /// What `moved` leaves to do, in the order the shell does it, with what it tells; nothing for
    /// the next move.
    fn kinds(moved: &Moved) -> Vec<String> {
        let mut kinds = vec!["commit".to_string(); moved.committed.len()];
        if moved.store {
            kinds.push("store".to_string());
        }
        let told: Vec<&str> = moved.told.events().map(ActorEvent::kind).collect();
        kinds.push(format!("tell {told:?}"));
        if moved.drop_answered.is_some() {
            kinds.push("drop the answered".to_string());
        }
        let next = match moved.next {
            Next::Advance => None,
            Next::Start(Step::Prepare { .. }) => Some("prepare"),
            Next::Start(Step::CallModel { .. }) => Some("call the model"),
            Next::Start(Step::CarryOut { .. }) => Some("carry out"),
            Next::Start(Step::RunCall { .. }) => Some("run a call"),
            Next::Hear => Some("hear"),
            Next::Wait => Some("wait"),
            Next::Exit => Some("exit"),
        };
        kinds.extend(next.map(str::to_string));
        kinds
    }

    fn answer(text: &str) -> Message {
        Message {
            role: MessageRole::Assistant,
            content: Some(text.to_string()),
            ..make_message(MessageId::new())
        }
    }

    #[test]
    fn a_model_call_is_counted_and_stored_before_it_is_made() {
        let (body, mut state) = under_way(ActorState::Planning);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        assert_eq!(kinds(&machine.advance()), ["tell []", "hear"], "what was said first");
        assert_eq!(
            kinds(&machine.take(Input::HeardDuringTurn(false))),
            ["store", "tell []", "call the model"]
        );
    }

    #[test]
    fn what_the_model_is_given_along_the_turn_sees_with_its_answer_and_only_then() {
        let internal = Classification::general(Confidentiality::Internal);
        let (body, mut state) = under_way(ActorState::Planning);
        let label = |machine: &mut AgentMachine<'_>| {
            body.turn_under_way(machine.state()).unwrap().situation().label()
        };
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let before = label(&mut machine);
        assert_ne!(before, internal);
        machine.step_ended(StepEnd::Interrupted);
        assert_eq!(label(&mut machine), before, "a call broken off saw nothing");
        let seen = vec![internal.clone()];
        let moved = machine.step_ended(StepEnd::Answered {
            message: Some(answer("done")),
            admitted: Vec::new(),
            seen,
        });
        assert_eq!(kinds(&moved), ["store", "tell [\"CompleteMessageGenerated\"]"]);
        assert_eq!(label(&mut machine), internal, "seen with the answer");
        assert_eq!(body.control.state(), ActorState::Reflecting, "an answer without calls ends it");
    }

    #[test]
    fn a_turn_begun_is_stored_and_told_once_it_is_prepared() {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken =
            TakenIn { request: Some(request), retries: Vec::new(), command: None, settled: None };
        let moved = machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(kinds(&moved), ["tell []", "prepare"], "nothing stored, nothing told yet");
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        assert_eq!(kinds(&machine.step_ended(prepared)), ["store", "tell [\"ResponseStarted\"]"]);
        assert_eq!(body.control.state(), ActorState::Planning);
    }

    #[test]
    fn a_turn_is_committed_and_stored_before_its_end_is_told() {
        let (body, mut state) = under_way(ActorState::Reflecting);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let moved = machine.advance();
        assert_eq!(
            kinds(&moved),
            ["commit", "store", "tell [\"TurnFinished\"]", "drop the answered"],
            "and the request it answered too is dropped (issue 567)"
        );
        assert_eq!(body.control.state(), ActorState::Idle);
        assert!(machine.state().turn(ThreadId::default()).is_none(), "taken over");
    }

    #[test]
    fn a_stream_that_ends_without_an_answer_ends_the_turn() {
        let (body, mut state) = under_way(ActorState::Planning);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let moved = machine.step_ended(StepEnd::StreamEnded { seen: Vec::new() });
        assert_eq!(kinds(&moved), ["store", "tell []"]);
        assert_eq!(body.control.state(), ActorState::Reflecting, "not another call");
    }

    #[test]
    fn the_calls_of_a_step_run_one_by_one_each_stored_before_it_starts() {
        let (body, mut state) = under_way(ActorState::Planning);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let call = |id: &str| ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let message = Message { tool_calls: vec![call("a"), call("b")], ..answer("calls") };
        let admitted = vec![ToolCallState::approved(call("a")), ToolCallState::approved(call("b"))];
        let answered = StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() };
        machine.step_ended(answered);
        assert_eq!(body.control.state(), ActorState::ExecutingTools);
        let turn = body.control.under_way().map(|(_, turn)| turn).unwrap();

        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell []", "run a call"], "the first alone, stored");
        let Next::Start(Step::RunCall { index, call: first, .. }) = moved.next else {
            panic!("a call to run")
        };
        assert_eq!((index, first.function_name.as_str()), (0, "a"));
        // The second, still to run, a user interrupts on its own (issue 276).
        assert!(interrupts.interrupt(&body.control, turn, "b", "alice".to_string()));
        let ran = ToolCallResult::of(&first, Default::default(), "done".into(), Default::default());
        let done = StepEnd::CallDone { index, result: ran, changes: TurnChanges::default() };
        assert_eq!(kinds(&machine.step_ended(done)), ["store", "tell []"], "its result stored");
        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell [\"CompleteMessageGenerated\"]"]);
        assert_eq!(body.control.state(), ActorState::Planning, "the step collected");
        let messages = machine.state().transcript.messages(ThreadId::default());
        let results = &messages.last().unwrap().tool_results;
        assert_eq!(
            results.iter().map(|r| r.status).collect::<Vec<_>>(),
            [ToolResultStatus::Ok, ToolResultStatus::NotExecuted],
            "the second answered without running"
        );
    }

    #[test]
    fn a_step_that_fails_gives_its_turn_up_and_says_so() {
        let (body, mut state) = under_way(ActorState::Busy);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let moved = machine.step_ended(StepEnd::Failed(anyhow!("boom")));
        assert_eq!(kinds(&moved), ["store", "tell [\"TurnGivenUp\"]"]);
        assert_eq!(body.control.state(), ActorState::Idle);
    }

    #[test]
    fn a_cancel_is_taken_after_the_step_it_broke_off() {
        let (body, mut state) = under_way(ActorState::Planning);
        body.control.cancel(None);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        let moved = machine.step_ended(StepEnd::Interrupted);
        assert_eq!(kinds(&moved), ["store", "tell []"]);
        assert_eq!(body.control.state(), ActorState::Cancelling, "ended by the next move");
        let moved = machine.advance();
        assert_eq!(kinds(&moved)[..3], ["commit", "store", "tell [\"TurnFinished\"]"]);
    }

    #[test]
    fn a_turn_waiting_for_a_person_is_set_aside_and_the_agent_goes_on_between_turns() {
        let (body, mut state) = under_way(ActorState::WaitingForUser);
        let interrupts = CallInterrupts::default();
        let mut machine = AgentMachine::new(&body, &[], &interrupts, &mut state);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []"]);
        assert_eq!(body.control.state(), ActorState::Idle);
        assert_eq!(kinds(&machine.take(Input::Closed)), ["store", "tell []", "exit"]);
    }
}
