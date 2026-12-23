//! What an agent run here decides (issue 667): where it stands, and what comes next from there
//! and from what reaches it - a move at a time, none of which awaits anything.
//!
//! The machine works on the agent's state in its channel. A move changes the state, tells what it
//! did (`Telling`) and hands its shell what it leaves to do (`Moved`): what a turn staged, to be
//! committed, whether to store, what to tell - which the shell carries out in this order -, the
//! step it starts (`Step`, of the turn under way), and what comes next (`Next`) - the
//! next move, waiting for the step's end, taking in what was said while a turn worked or what the
//! inbox holds already, or waiting for what reaches the agent. What takes long or reaches out is
//! the shell's: a step's end comes back to the machine (`step_ended`), as what was taken in does
//! (`take`).
//!
//! A step borrows nothing of the state: what it reads the move that starts it copies (`Step`). A
//! signal - a cancel, a retry, a stop, leaving, a wakeup, a call interrupted alone - is an input
//! decided on the state as it is (`on_signal`), and what it ends the next move carries out (issue
//! 152). After every move the machine publishes what it is (`AgentControl::publish`).
//!
//! Of its own it keeps what it works on, and how far its step is (`Doing`): where the agent stands
//! is derived from that and its state, never kept (`Doing::standing`), and told as it changes
//! (`ActorEvent::StateChanged`).
//! Its shell is the one every agent's machine has (`shell::run`, `Machine`); it runs one step of a
//! turn at a time, but the calls of a tool step at once where they do not conflict (`StepId`).

use crate::activity::{ActivityFailed, ActivityProvider};
use crate::actor::doing::{Brought, CallEnd, Doing};
use crate::tool::{ToolError, ToolExecutor, ToolOutput};
use crate::turn::{
    CommittedTurn, ModelRequest, TurnChanges, TurnSnapshot, TurnUnderWay, TRANSCRIPT,
};
use anyhow::{Context, Error, Result};
use caelumora_agent_body::actor::agent_control::{AgentControl, Life, Signal};
use caelumora_agent_body::actor::body::{retry_target, AgentBody, Told};
use caelumora_agent_body::actor::intake::TakenIn;
use caelumora_agent_body::actor::shell::{self, Input, Machine, Moving, Next, Storing};
use caelumora_agent_body::actor::waiting::Waiting;
use caelumora_agent_body::actor::Interruption;
use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_body::error::failure_message_with;
use caelumora_agent_body::telling::Telling;
use caelumora_api::actor::Answering;
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::{agent_span, envelope_span};
use caelumora_domain::actor::{
    ActorEvent, ActorId, ActorState, Envelope, RetryRefused, RetryTarget,
};
use caelumora_domain::agent::{BatchTaken, Taking, ToAnswer};
use caelumora_domain::approval::{ApprovalStatus, ApprovalVerdict};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, PromptPart};
use caelumora_domain::course::{Landing, ToolStep, MAX_MODEL_CALLS};
use caelumora_domain::inquiry::Answer;
use caelumora_domain::message::{Message, MessageRole};
use caelumora_domain::question::{GivenAnswers, QuestionError};
use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolCallState, ToolSet};
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::turn::Ending;
use caelumora_domain::turn::{GivenUpReason, TurnState};
use caelumora_domain::user::UserId;
use caelumora_domain::work::TurnId;
use chrono::Utc;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error as StdError;
use std::mem;
use std::sync::Arc;
use tracing::{debug, error, info, warn, Span};

/// The text of what the model is told after what was said while it worked (issue 431), in the
/// prompt catalogue.
const HEARD_WHILE_WORKING: &str = "agent_internal.heard_while_working";

/// A step for the shell to run, of the turn under way, with what it reads, copied
/// as it starts (issue 667): it borrows nothing of the agent's state.
pub(super) enum Step {
    /// Offer the new turn in `thread` the tools of its work and assemble its context
    /// (`StepEnd::Prepared`), from `agent_channel`, a copy of the agent's state with the turn
    /// begun.
    Prepare { thread: ThreadId, agent_channel: Box<AgentChannel> },
    /// Ask the model with `request`, labelling what it produces and admitting its calls as `turn`
    /// is (`StepEnd::Answered`).
    CallModel { request: ModelRequest, turn: Arc<TurnSnapshot> },
    /// Carry out the activity at `activity` among the agent's on the branch and the view of its
    /// turn in `thread` of `agent_channel`, a copy of the agent's state (`StepEnd::ActivityDone`).
    CarryOut { activity: usize, thread: ThreadId, agent_channel: Box<AgentChannel> },
    /// Run `call` of the turn's tool step - which, its step says (`StepId::Call`) - with the
    /// answers to its questions, reading `turn` as it stood when the call started - and, for a
    /// call that writes the agent's transcript (`TRANSCRIPT`, issue 645), on the branch of
    /// `agent_channel`, a copy of the agent's state.
    RunCall {
        call: Box<ToolCall>,
        answers: Option<GivenAnswers>,
        turn: Arc<TurnSnapshot>,
        agent_channel: Option<Box<AgentChannel>>,
    },
    /// Make the call the person `by` asks for by `request` - the operation it names, with the rest
    /// of their line - and admit it as `turn` is (`ToolExecutor::invoked`, issue 645): the call
    /// turn's first step, which brings what the call turn was offered and the agent's message
    /// carrying the call (`StepEnd::Invoked`).
    Invoke { request: Box<Envelope>, by: UserId, turn: Arc<TurnSnapshot> },
}

/// How a step ended, with what it brought.
pub(super) enum StepEnd {
    /// A new turn's tools and its context (`ContextProvider`).
    Prepared { tool_sets: Vec<ToolSet>, parts: Vec<PromptPart>, knowledge: Vec<KnowledgeRef> },
    /// The model answered: the complete message as it left the emit processors (`None`: they
    /// dropped it, or the model's stream ended without one - issue 688), its calls as the tool
    /// guard admitted them, and how what the call was given along is classified (`seen`); its
    /// partials the step showed.
    Answered { message: Option<Message>, admitted: Vec<ToolCallState>, seen: Vec<Classification> },
    /// A person's call was made and admitted (`Step::Invoke`): what its call turn was offered -
    /// what the person may invoke there, by which the call finds its tool as it runs -, and the
    /// agent's message carrying the call, as a model's answer with calls carries them.
    Invoked { tool_sets: Vec<ToolSet>, message: Box<Message>, admitted: Box<ToolCallState> },
    /// The activity at `activity` was carried out: what its operation brought.
    ActivityDone { activity: usize, output: ToolOutput },
    /// A call ran - or was broken off -, with what it changes of its turn
    /// (`ToolExecutor::execute`); which call, its step says (`StepId::Call`).
    CallDone { result: ToolCallResult, changes: TurnChanges },
    /// Broken off by the turn's end or a stop: nothing of it is kept, and the turn stands where
    /// it stood.
    Interrupted,
    /// An error of the turn: it is given up (issue 02).
    Failed(Error),
}

/// What a move of the agent's machine leaves its shell to do.
pub(super) type Moved = shell::Moved<StepId, Step>;

/// What names a step the agent's machine runs (issue 667): the one step of the turn it works on -
/// preparing it, a model call, an activity, making a person's call - or one of the calls of the
/// turn's tool step, by its place there, several of which may run at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepId {
    /// The one step of the turn.
    Turn,
    /// The call at this place of the turn's tool step.
    Call(usize),
}

/// The state machine of an agent run here, over what it decides by - its body, its activities -
/// and its state in its channel, publishing what it is to its control.
pub(super) struct AgentMachine<'a> {
    body: &'a AgentBody,
    /// What the agent does of its own accord before a model call, in the order of its components
    /// (issue 464).
    activities: &'a [ComponentImpl<dyn ActivityProvider>],
    /// Where it publishes what it is after every move, and the signals come from.
    control: &'a AgentControl,
    agent_channel: &'a mut AgentChannel,
    /// How far its run has come.
    life: Life,
    /// What it works on.
    doing: Doing,
    /// Where it last told it stands.
    told: Told,
    /// The turn given up in a thread because its answer was asked for again (issues 235, 602),
    /// until a turn begins there: the request that is on its way finds it so.
    given_up_for: BTreeMap<ThreadId, TurnId>,
    /// What the move under way gathers.
    moving: Moving<StepId, Step>,
    /// The steps the last move started - none of which starts if what it told could not be
    /// (`Machine::untold`).
    started: Vec<StepId>,
    /// Whether the run has ended.
    ended: bool,
}

impl<'a> AgentMachine<'a> {
    /// The machine of the agent of `body`, with its `activities`, over its `agent_channel`,
    /// publishing to `control` - working on the turn it goes on with, if any (`Doing::resuming`).
    pub(super) fn new(
        body: &'a AgentBody,
        activities: &'a [ComponentImpl<dyn ActivityProvider>],
        control: &'a AgentControl,
        agent_channel: &'a mut AgentChannel,
    ) -> Self {
        let doing = Doing::resuming(agent_channel);
        Self {
            body,
            activities,
            control,
            agent_channel,
            life: Life::Running,
            doing,
            told: Told::default(),
            given_up_for: BTreeMap::new(),
            moving: Moving::default(),
            started: Vec::new(),
            ended: false,
        }
    }

    /// Where the agent stands as a whole (`Doing::standing`).
    fn standing(&self) -> ActorState {
        self.doing.standing(self.agent_channel)
    }

    /// The working state of the turn it works on, if any.
    fn under_way(&self) -> Option<&TurnState> {
        self.agent_channel.state().turn(self.doing.thread()?)
    }

    /// The first move, as the run starts: in each of `stale` - the threads whose membership ended
    /// or changed since what the agent stored there began (`AgentBody::stale_threads`, issue 659) -
    /// its turn, running or waiting, is given up as one it left, and its part renewed
    /// (`AgentChannel::renew_memberships`). Then whatever step they resume at, its turns
    /// whose end is not decided ask again for the approvals and answers they wait for (issues 172,
    /// 602): the approver holds them only in memory and starts empty after a restart. Whoever
    /// watches learns where it starts, as a whole (issue 602): its first move tells it - or, if the
    /// end of the turn it goes on with is decided, the move that ends it (`tell_standing`).
    pub(super) fn start(&mut self, stale: &[(ThreadId, Option<Position>)]) -> Moved {
        if !stale.is_empty() {
            for (thread, _) in stale {
                self.give_up_in(*thread, GivenUpReason::Left);
            }
            self.agent_channel.renew_memberships(stale);
            self.moving.change();
        }
        if self.under_way().is_some() {
            info!("AgentActor {} resumes a turn in state {:?}", self.body.id(), self.standing());
        }
        let resumed: Vec<ThreadId> = self
            .agent_channel
            .state()
            .threads
            .iter()
            .filter(|(_, part)| part.turn.as_ref().is_some_and(|turn| turn.ending.is_none()))
            .map(|(thread, _)| *thread)
            .collect();
        for thread in resumed {
            let Some(turn) =
                TurnUnderWay::of(self.agent_channel, thread, Arc::clone(&self.body.runtime))
            else {
                continue;
            };
            for inquiry in turn.inquiries() {
                turn.tell(inquiry, &mut self.moving.telling);
            }
        }
        self.moved(Next::Advance)
    }

    /// Takes the end of the step `step` it asked for.
    fn step_ended(&mut self, step: StepId, end: StepEnd) -> Moved {
        if let StepId::Call(index) = step {
            return self.call_ended(index, end);
        }
        // What beginning a turn held back comes with the end of its preparing, however it ended.
        let answered = self.doing.end_step().map(|(request, telling)| {
            self.moving.telling = telling;
            request
        });
        match end {
            StepEnd::Failed(e) => self.fail_turn(&e),
            // The step stands where it began: whether it is cancelled, given up or resumed later
            // the signal that broke it off decided (issues 152, 377), carried out by the next move.
            StepEnd::Interrupted => {}
            StepEnd::Prepared { tool_sets, parts, knowledge } => {
                self.prepared(tool_sets, parts, knowledge, answered);
            }
            StepEnd::Answered { message, admitted, seen } => {
                self.or_failed(|machine| machine.answered(message, admitted, &seen));
            }
            StepEnd::Invoked { tool_sets, message, admitted } => {
                self.or_failed(|machine| machine.invoked(tool_sets, *message, *admitted));
            }
            StepEnd::ActivityDone { activity, output } => {
                self.or_failed(|machine| machine.activity_done(activity, output));
            }
            // A call ends as a step of its own (`call_ended`).
            StepEnd::CallDone { .. } => {}
        }
        self.handled()
    }

    /// Takes the end of the call at `index` of the turn's tool step (issue 667). What it brought is
    /// taken over once every earlier call that runs has ended - its result recorded by its place,
    /// what it changes of the turn taken over (`take_over_calls`) -, so that among calls that ran
    /// at once it is taken over in the order the model made them, whichever ended first; called
    /// one after another, each is taken over as it ends. The calls of a step are one handling of
    /// it: the next move goes on with them. Failed meanwhile, the turn is given up once the last
    /// has ended - for the first failure, which stands.
    fn call_ended(&mut self, index: usize, end: StepEnd) -> Moved {
        let (brought, failure) = match end {
            StepEnd::CallDone { result, changes } => (Some((result, changes)), None),
            StepEnd::Failed(e) => (None, Some(e)),
            // A call ends with its result, also broken off (`AgentActor::run_call`).
            _ => (None, None),
        };
        let (taken, held) = match self.doing.end_call(index, brought) {
            // Of a call it no longer runs - its turn given up: nothing comes of it.
            CallEnd::Stale => return self.moved(Next::Advance),
            CallEnd::Others(taken) => (taken, None),
            CallEnd::Last { failed, taken } => (taken, failed),
        };
        let failures = self.take_over_calls(taken).err().into_iter().chain(failure);
        for e in failures {
            match held {
                // A failure held back while calls ran stands: the turn is given up for it.
                Some(_) => {
                    let body = self.body;
                    error!("Turn of agent {} {} failed: {:#}", body.id(), body.scoped_name(), e);
                }
                None => self.fail_turn(&e),
            }
        }
        if let Some(message) = held {
            self.give_up(GivenUpReason::Failed { message });
        }
        self.handled()
    }

    /// Takes over what the calls of the turn's tool step that ended brought, `taken`, in its order
    /// (`TurnUnderWay::take_call`), each result recorded by its place - every one of them, each
    /// call's all or nothing: a call that ran did its work. A call whose changes cannot be taken
    /// over - a compaction whose replacement does not apply to the transcript (issue 645) - is
    /// recorded as failed, saying why, never as what it would have done; the turn goes on.
    ///
    /// # Errors
    /// If the turn is not under way, or a call whose changes cannot be taken over has no place in
    /// its tool step - the turn fails then, and what came after it is not recorded.
    fn take_over_calls(&mut self, taken: Vec<(usize, Brought)>) -> Result<()> {
        if taken.is_empty() {
            return Ok(());
        }
        let mut turn = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )?;
        for (index, (result, changes)) in taken {
            let result = match turn.take_call(&result, changes) {
                Ok(()) => result,
                Err(e) => {
                    let body = self.body;
                    warn!(
                        "Agent {} cannot take over what call '{}' brought: {e:#}",
                        body.id(),
                        result.tool_name
                    );
                    let calls = turn.tool_step().map(ToolStep::calls).unwrap_or_default();
                    let call = calls.get(index).map(|call| call.tool_call.clone());
                    let call = call.context("no call of the step at the place of its end")?;
                    let failed = ToolError::ExecutionFailed(format!("{e:#}"));
                    let failed = ToolExecutor::failed(&call, failed, &turn.situation());
                    let ToolCallResult { started_at, finished_at, .. } = result;
                    ToolCallResult { started_at, finished_at, ..failed }
                }
            };
            if let Some(step) = turn.tool_step_mut() {
                step.record(index, result);
            }
        }
        Ok(())
    }

    /// What the move leaves its shell to do: what it committed, whether to store, what it told -
    /// then what the agent recorded meanwhile (`AgentBody::tell_recorded`), then where it stands
    /// if that changed (`tell_standing`) -, what the turn it ended answered, and `next` - or the
    /// run's end. While a turn is prepared, where the agent stands is not told and nothing is
    /// stored. It publishes what the agent is (`AgentControl::publish`).
    fn moved(&mut self, next: Next) -> Moved {
        self.hand_over(next, Vec::new())
    }

    /// The move that starts `step` (`moved`), whose end it awaits: the step of the turn it works
    /// on.
    fn started(&mut self, step: Step) -> Moved {
        self.hand_over(Next::Await, vec![(StepId::Turn, step)])
    }

    /// What the move leaves to do (`moved`), starting `steps`, each with what names it - none once
    /// the run ended.
    fn hand_over(&mut self, next: Next, steps: Vec<(StepId, Step)>) -> Moved {
        // What the agent recorded meanwhile - in the move, or as the shell took in - after what the
        // move did.
        self.body.tell_recorded(self.agent_channel, &mut self.moving.telling);
        let (next, steps) = if self.ended { (Next::Exit, Vec::new()) } else { (next, steps) };
        // A turn being prepared is neither stored nor told before it is, nor where the agent
        // stands with it. What a signal changes meanwhile is stored with the step's end.
        let preparing = self.doing.preparing();
        // Started before where the agent stands is told: an activity has it busy.
        for (id, step) in &steps {
            match (id, step) {
                (StepId::Turn, Step::CarryOut { .. }) => self.doing.start_activity(),
                (StepId::Turn, _) => self.doing.start_step(),
                (StepId::Call(index), _) => self.doing.start_call(*index),
            }
        }
        if !preparing {
            self.tell_standing();
        }
        self.started = steps.iter().map(|(id, _)| *id).collect();
        for (id, step) in steps {
            self.moving.start(id, step);
        }
        self.told.published(self.standing());
        self.control.publish(self.doing.published(self.agent_channel));
        let storing = if preparing { Storing::HeldBack } else { Storing::Now };
        self.moving.moved(next, storing)
    }

    /// Tells where the agent stands (`ActorEvent::StateChanged`, issue 243), if it moved since it
    /// last told it, or was published standing elsewhere since (`Told`) - in its own context, in
    /// the thread of the turn it works on. Not while the end of that turn is decided: its end is
    /// no step of its own, and the next move ends it and tells where the agent stands then (issue
    /// 667).
    fn tell_standing(&mut self) {
        if self.ending().is_some() {
            return;
        }
        let standing = self.standing();
        let in_turn = self.doing.thread().filter(|_| standing.in_turn());
        self.told.tell(self.body, standing, in_turn, &mut self.moving.telling);
    }

    /// How the turn it works on ends, if that is decided.
    fn ending(&self) -> Option<Ending> {
        self.under_way().and_then(|turn| turn.ending)
    }

    /// The threads of its turns that wait (`Doing::waiting_threads`).
    fn waiting_threads(&self) -> BTreeSet<ThreadId> {
        self.doing.waiting_threads(self.agent_channel)
    }

    /// The threads of its turns under way: the one it works on, then those that wait.
    fn threads_under_way(&self) -> Vec<ThreadId> {
        self.doing.thread().into_iter().chain(self.waiting_threads()).collect()
    }

    /// Decides that the turn in `thread` ends as `ending` says, unless its end is decided already
    /// (`TurnState::end_as`); whether it decided.
    fn decide(&mut self, thread: ThreadId, ending: Ending) -> bool {
        let Some(mut turn) =
            TurnUnderWay::of(self.agent_channel, thread, Arc::clone(&self.body.runtime))
        else {
            return false;
        };
        let decided = turn.end_as(ending);
        if decided {
            self.moving.change();
        }
        decided
    }

    /// Interrupts the call `call` of the turn `turn` alone, for `by`, if `turn` is under way and
    /// its end is not decided (issue 276): the call that runs is broken off, one still to run -
    /// also behind one that waits for a person - is answered at once as not executed. What the
    /// latter lets run starts once a call ends, not with this move, which starts nothing.
    fn interrupt_call(&mut self, turn: TurnId, call: &str, by: String) {
        let Some(thread) = self.agent_channel.thread_of(turn) else { return };
        let runs_there = self.doing.steps_in(thread);
        let Some(mut under_way) =
            TurnUnderWay::of(self.agent_channel, thread, Arc::clone(&self.body.runtime))
        else {
            return;
        };
        if under_way.ending().is_some() {
            return;
        }
        let unrun = under_way.unrun_results();
        let Some(step) = under_way.tool_step_mut() else { return };
        let Some((index, runs)) = step.interruptible_call(call) else { return };
        match runs {
            true if runs_there => self.moving.abort(StepId::Call(index), Interruption::ByUser(by)),
            true => {}
            false => {
                step.skip(index, &by, &unrun);
                self.moving.change();
            }
        }
    }

    /// Breaks off every step of what it works on that runs, as `why` says (`Moving::abort`): the
    /// turn's one step, or each call of its tool step that runs.
    fn abort_running(&mut self, why: Interruption) {
        let calls: Vec<StepId> = if self.doing.calling() {
            self.doing.calls().map(StepId::Call).collect()
        } else if self.doing.stepping() {
            vec![StepId::Turn]
        } else {
            Vec::new()
        };
        for step in calls {
            self.moving.abort(step, why.clone());
        }
    }

    /// The acts that follow a handling: the agent is stored - what a crash leaves is the step that
    /// comes next, not the one that is done: resuming it neither repeats a model call whose answer
    /// is already in the turn nor asks the model before a tool result is in (issue 85). What a
    /// signal decided meanwhile the next move carries out (`advance`).
    fn handled(&mut self) -> Moved {
        self.moving.change();
        self.moved(Next::Advance)
    }

    /// Runs `step`, or - failing - gives the turn up as failed.
    fn or_failed(&mut self, step: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(e) = step(self) {
            self.fail_turn(&e);
        }
    }

    // --- Between turns ------------------------------------------------------------------------

    /// Takes up a turn that waits, between turns (issue 602): one whose end a cancel or a retry
    /// decided - whether the agent sleeps or not -, which the next move ends as it ends every turn
    /// whose end is decided (`advance`), or else one that goes on by itself - settled meanwhile,
    /// or resumed after a restart (`AgentThreadState::has_work_under_way`) - and may go on as the
    /// agent stands (`goes_on_in`: asleep, a person's call alone), which it works on again at the
    /// step it stands at. Whether it took one up.
    fn take_up_waiting(&mut self) -> bool {
        let waiting = self.waiting_threads();
        let agent_channel = &*self.agent_channel;
        // Asleep, only a thread whose turn may go on so is taken up (`goes_on_in`).
        let goes_on = |thread: &&ThreadId| {
            agent_channel.goes_on_in(**thread)
                && agent_channel
                    .state()
                    .thread(**thread)
                    .is_some_and(|part| part.has_work_under_way())
        };
        let decided = |thread: &&ThreadId| {
            agent_channel
                .state()
                .turn(**thread)
                .and_then(|turn| turn.ending)
                .is_some_and(Ending::is_cut_short)
        };
        let asked = waiting.iter().find(decided).copied();
        let going_on = || waiting.iter().find(goes_on).copied();
        let Some(thread) = asked.or_else(going_on) else { return false };
        self.doing = Doing::between(thread);
        true
    }

    /// Takes in a batch taken in between turns (`Intake::take_in`, issue 222): what others said
    /// was perceived already - no turn, nothing asked of the policy (issues 85, 90). What settles
    /// a turn that waits is recorded (`settle_waiting`). Else at most one turn begins, unless the
    /// agent sleeps, where only `wakeup()` ends the sleep. The channel woke the agent for the
    /// requests to answer again (issues 234, 235): one of them is judged (`retry`) - the one of
    /// the turn `given_up_for` it, whose answer is gone already, else the last - and the others
    /// are refused as asked again. A retry accepted and a request to respond in the same batch are
    /// one turn, answering the conversation as it stands, in the context of the request; a retry
    /// alone begins one in its own - stored, and told, with what preparing it brings. A command
    /// in the batch is carried out where it came (issue 269): what came before it is held, and
    /// answered as `Batch` rules - the oldest first, each branch once. A run that is to end -
    /// stopped or leaving as the batch was received - hands out nothing of it (issue 645): what it
    /// asked is held (`Batch::hold`), and a person's request in it is given up (`begin_call`).
    fn taken_in(&mut self, taken: TakenIn) -> Moved {
        let taken = match taken {
            TakenIn::Settled(settling) => {
                // A failure is the waiting turn's, not the agent's: it waits on.
                self.settle_waiting(&settling);
                return self.handled();
            }
            TakenIn::Batch(taken) => taken,
        };
        if self.life != Life::Running {
            let BatchTaken { asked, command } = taken;
            self.agent_channel.hold_asked(asked);
            return match command {
                Some(request) => self.begin_call(request),
                None => self.handled(),
            };
        }
        let waiting = self.waiting_threads();
        let taken = match self.agent_channel.take_asked(taken, &waiting) {
            Taking::Command(call) => return self.begin_call(*call),
            Taking::Whole(asked) => *asked,
        };
        let ToAnswer { request, mut retries } = taken;
        // Read once taken in, not before waiting: the channel wakes an agent before it delivers
        // the message that asks it, and the request comes in the same batch.
        let request = request.filter(|_| !self.agent_channel.state().asleep);
        let given_up_for = &self.given_up_for;
        let of_given_up = |retry: &Envelope| {
            given_up_for.get(&retry.context.thread_id).map(|t| RetryTarget::Turn(*t))
        };
        let judged = retries
            .iter()
            .rposition(|retry| retry_target(retry) == of_given_up(retry))
            .or(retries.len().checked_sub(1));
        let judged = judged.map(|at| retries.remove(at));
        self.body.refuse_retries(retries, RetryRefused::AskedAgain, &mut self.moving.telling);
        let mut accepted = None;
        if let Some(retry) = judged {
            let given_up = self.given_up_for.get(&retry.context.thread_id).copied();
            let span = envelope_span(&retry.context, retry.event.kind());
            if span.in_scope(|| self.retry(&retry, given_up)) {
                accepted = Some(retry);
            }
        }
        let Some(answered) = request.or(accepted) else {
            return self.handled();
        };
        let thread = self.begin_answer(&answered);
        // Neither stored nor told before it is prepared: a turn without its tools and context is
        // not to be resumed, and what is told follows what is stored.
        let telling = mem::take(&mut self.moving.telling);
        self.doing = Doing::begun(thread, answered, telling);
        let prepare = Step::Prepare { thread, agent_channel: Box::new(self.agent_channel.clone()) };
        self.started(prepare)
    }

    /// Begins carrying out the person's call `request` asks for in a turn of its own
    /// (`begin_call_turn`), whose first step makes the call and admits it (`Step::Invoke`): from
    /// there it runs as a model's calls do - waiting for a person where it must, a sleeping agent
    /// carrying it out asleep -, and ends with its tool step. The batch it came in goes on once it
    /// ended, or waits for a person - what came before it in its thread waits with it
    /// (`Batch::take`). A run that is to end makes no call: the turn begun is given up at once, in
    /// the same move, and the person told - leaving, as every turn of a leave is (`Left`);
    /// stopping, which keeps every other turn where it stands, as a call cut off before it was made
    /// (`give_up_uncalled`) -, and the run ends.
    fn begin_call(&mut self, request: Envelope) -> Moved {
        let goes_on = self.life == Life::Running;
        let Some((thread, by)) = self.begin_call_turn(&request) else {
            return match goes_on {
                true => self.moved(Next::TakeIn),
                false => self.handled(),
            };
        };
        self.doing = Doing::between(thread);
        self.moving.change();
        match self.life {
            Life::Running => {}
            Life::Stopping => {
                self.give_up_uncalled(thread);
                return self.handled();
            }
            Life::Leaving => {
                self.give_up_in(thread, GivenUpReason::Left);
                return self.handled();
            }
        }
        let snapshot =
            TurnUnderWay::of_step(self.agent_channel, Some(thread), Arc::clone(&self.body.runtime))
                .map(|t| t.snapshot());
        match snapshot {
            Ok(turn) => {
                let request = Box::new(request);
                self.started(Step::Invoke { request, by, turn: Arc::new(turn) })
            }
            Err(e) => {
                self.fail_turn(&e);
                self.handled()
            }
        }
    }

    /// Begins the turn of the person's call `request` asks for (`CommandRequested`) on the
    /// agent's channel (`AgentChannel::begin_call_turn`), in the thread of the request, in its
    /// context continued in the agent's name (`AgentBody::work_for`). The work has its owner's
    /// rights and the person as its initiator, and the request it answers is what the kernel checks
    /// the call against. It is told begun as every turn is (`ResponseStarted`); the call is made
    /// and admitted as its first step (`ToolExecutor::invoked`). Returns its thread and the person
    /// who asked; `None`, and nothing begun, for a request of anyone but a person, which the
    /// channel admits from none.
    fn begin_call_turn(&mut self, request: &Envelope) -> Option<(ThreadId, UserId)> {
        let ActorId::User(by) = request.context.sender_id else {
            warn!(
                "Agent {} was asked for a call by {}, who is no person",
                self.body.id(),
                request.context.sender_id
            );
            return None;
        };
        let (_, work) = self.body.work_for(request);
        let thread = request.context.thread_id;
        let turn_id = self.agent_channel.begin_call_turn(thread, work.given_as(self.body.profile));
        let runtime = Arc::clone(&self.body.runtime);
        if let Some(turn) = TurnUnderWay::of(self.agent_channel, thread, runtime) {
            turn.tell(ActorEvent::ResponseStarted { turn_id }, &mut self.moving.telling);
        }
        Some((thread, by))
    }

    /// Records what `envelope`, taken between turns, settles of the turn that waits in its thread
    /// (issue 602) - a decision on an approval, or the answers to questions, or that they were
    /// declined (issue 165) - or that someone left there, which leaves the questions nobody asked
    /// is left to answer unanswered (issue 482); who left the shell noted as it took it in. A
    /// message one it asks said there instead declines the questions it names (`ToolStep::spoken`,
    /// issue 690): peeked at, not taken, it is heard as anything said where a turn waits - as the
    /// turn goes on, where its personality hears during a turn (`HearsDuringTurn`), else after it.
    /// What the event leads to - questions an approved call now asks, the closing of questions
    /// answered, an approval withdrawn - is told; a call that may run now has the turn stand at
    /// `ExecutingTools` (`TurnState::standing`), to run it once it is taken up
    /// (`take_up_waiting`). Answers that do not count - from someone not asked, to questions no
    /// longer open, not of the kind asked - are left out, logged without what they say, and the
    /// turn waits on.
    fn settle_waiting(&mut self, envelope: &Envelope) {
        let thread = envelope.context.thread_id;
        let id = self.body.id();
        let Some(mut turn) =
            TurnUnderWay::of(self.agent_channel, thread, Arc::clone(&self.body.runtime))
        else {
            warn!("Agent {} has no turn waiting in thread {} to settle", id, thread);
            return;
        };
        let sender = envelope.context.sender_id;
        let sender_name = &envelope.context.sender_name;
        let settled = match envelope.event.clone() {
            ActorEvent::InquiryDecided { verdict, status } => {
                decided(id, &mut turn, verdict, status)
            }
            ActorEvent::InquiryAnswered {
                id: questions,
                answer: Answer::Responses { responses, .. },
            } => turn
                .tool_step_mut()
                .ok_or(QuestionError::NotOpen)
                .and_then(|step| step.answer(questions, sender, sender_name.clone(), responses))
                .map(|closed| vec![closed])
                .inspect_err(|e| {
                    info!(
                        "Agent {} leaves out an answer of {} to questions {}: {}",
                        id, sender, questions, e
                    );
                })
                .ok(),
            ActorEvent::InquiryAnswered { id: questions, answer: Answer::Declined { .. } } => {
                let unrun = turn.unrun_results();
                turn.tool_step_mut()
                    .ok_or(QuestionError::NotOpen)
                    .and_then(|step| step.decline(questions, sender, sender_name.clone(), &unrun))
                    .map(|closed| vec![closed])
                    .inspect_err(|e| {
                        info!(
                            "Agent {} leaves out that {} declined questions {}: {}",
                            id, sender, questions, e
                        );
                    })
                    .ok()
            }
            ActorEvent::ParticipantLeft { participant, .. } => {
                let unrun = turn.unrun_results();
                let settled = turn.tool_step_mut().map(|step| step.left(participant, &unrun));
                settled.filter(|settled| !settled.is_empty())
            }
            ActorEvent::CompleteMessageGenerated(message) => {
                let unrun = turn.unrun_results();
                let declined = &message.declines;
                let spoken = |step: &mut ToolStep| {
                    step.spoken(sender, sender_name.clone(), declined, &unrun)
                };
                turn.tool_step_mut().map(spoken).filter(|settled| !settled.is_empty())
            }
            _ => None,
        };
        let Some(events) = settled else { return };
        for event in events {
            turn.tell(event, &mut self.moving.telling);
        }
        self.moving.change();
    }

    /// Answers the `RetryRequested` in `request` (issues 234, 235), in its context continued in the
    /// agent's name, on the branch of the thread of the request (issue 602). The turn
    /// `given_up_for` it can be answered again, its answer being gone already; another turn is over
    /// (`Ended`); a message can be if it is the agent's last answer (`AgentChannel::retried`).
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
                self.agent_channel.answers_again_after(thread, turn).map(|()| Vec::new())
            }
            RetryTarget::Message(message) => {
                self.agent_channel.retried(thread, message, self.body.id())
            }
        };
        let taken_back = match can {
            Ok(taken_back) => taken_back,
            Err(reason) => {
                self.moving.telling.tell(&answering, ActorEvent::RetryRefused { target, reason });
                return false;
            }
        };
        self.moving.telling.tell(&answering, ActorEvent::RetryAccepted { target });
        let at = Utc::now();
        for message in taken_back {
            self.agent_channel.record_change(TranscriptEntry::Revoked { message, at });
            self.moving.telling.tell(&answering, ActorEvent::MessageRevoked { message, at });
        }
        self.moving.change();
        true
    }

    /// Begins a turn in answer to the `ResponseRequested` - or the retry accepted - in `request`,
    /// in its context continued in the agent's name, with the channel as it is now, and tells
    /// `ResponseStarted`: what the turn is offered and given its first step prepares
    /// (`Step::Prepare`). Returns its thread.
    fn begin_answer(&mut self, request: &Envelope) -> ThreadId {
        let body = self.body;
        let (_, work) = body.work_for(request);
        let thread = request.context.thread_id;
        // Begun - for a retry accepted asleep -, it has the agent awake (issue 235).
        let turn_id = self.agent_channel.begin_turn(thread, work.given_as(body.profile));
        debug!(
            "Starting generating messages for agent {} {} in turn {}",
            body.id(),
            body.scoped_name(),
            turn_id
        );
        if let Some(turn) = TurnUnderWay::of(self.agent_channel, thread, Arc::clone(&body.runtime))
        {
            turn.tell(ActorEvent::ResponseStarted { turn_id }, &mut self.moving.telling);
        }
        thread
    }

    /// The new turn prepared: offered the tools of its work (issue 290) and given its context; it
    /// goes on with a model call, and the request it answers finds no turn given up in its thread
    /// any more.
    fn prepared(
        &mut self,
        tool_sets: Vec<ToolSet>,
        parts: Vec<PromptPart>,
        knowledge: Vec<KnowledgeRef>,
        answered: Option<Envelope>,
    ) {
        let prepared = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )
        .map(|mut turn| {
            turn.offer_tools(tool_sets);
            turn.set_context(parts, knowledge);
        });
        match prepared {
            Ok(()) => {
                if let Some(answered) = answered {
                    self.given_up_for.remove(&answered.context.thread_id);
                }
            }
            Err(e) => self.fail_turn(&e),
        }
    }

    // --- A turn's steps -----------------------------------------------------------------------

    /// Before a model call: a turn that may make no more - `MAX_MODEL_CALLS` - is given up as
    /// `CallLimit` (issue 411), before its context is compacted for a call it will not make;
    /// else what was said meanwhile in its `thread` is taken in first (`Next::Hear`).
    fn plan(&mut self, thread: ThreadId) -> Moved {
        let under_way =
            TurnUnderWay::of_step(self.agent_channel, Some(thread), Arc::clone(&self.body.runtime));
        match under_way.and_then(|turn| Ok(turn.running_loop()?.may_call_model())) {
            Ok(true) => self.moved(Next::Hear(thread)),
            Ok(false) => {
                warn!(
                    "Agent {} {} asked its model {} times in one turn; the turn is given up",
                    self.body.id(),
                    self.body.scoped_name(),
                    MAX_MODEL_CALLS
                );
                self.give_up(GivenUpReason::CallLimit { calls: MAX_MODEL_CALLS });
                self.handled()
            }
            Err(e) => {
                self.fail_turn(&e);
                self.handled()
            }
        }
    }

    /// What was said since the last call was taken in, if `heard` (issue 431) - once the call is
    /// sure to be made, and before the size of the context is judged -, followed by a prompt part
    /// that tells the model so: it is to go on with its work rather than lose its thread, and to
    /// answer what it was asked there, since no other turn follows for it. Then an activity due
    /// goes first: told as it begins (`ActivityStarted`), then carried out on the turn's branch,
    /// the agent busy while it runs (issue 688); else the call is counted - and stored so - before
    /// it is made.
    fn heard_during_turn(&mut self, heard: bool) -> Moved {
        let under_way = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        );
        let prepared = under_way.and_then(|mut turn| {
            if heard {
                let text = self.body.runtime.prompts().render(HEARD_WHILE_WORKING, ())?;
                turn.place_turn_prompt(MessageRole::System, text);
            }
            if let Some(activity) = due_activity(self.activities, &turn)? {
                let name = self.activities[activity].activity().to_string();
                let started =
                    ActorEvent::ActivityStarted { turn_id: turn.turn_id(), activity: name };
                turn.tell(started, &mut self.moving.telling);
                let agent_channel = Box::new(turn.agent_channel().clone());
                return Ok(Step::CarryOut { activity, thread: turn.thread(), agent_channel });
            }
            turn.running_loop_mut()?.count_model_call();
            let request = turn.model_request()?;
            Ok(Step::CallModel { request, turn: Arc::new(turn.snapshot()) })
        });
        self.moving.change();
        match prepared {
            Ok(step) => self.started(step),
            Err(e) => {
                self.fail_turn(&e);
                self.handled()
            }
        }
    }

    /// A person's call was made and admitted: its call turn offered `tool_sets` - what the person
    /// may invoke there, by which the call finds its tool as it runs -, and `message`, the agent's
    /// message carrying the call `admitted`, said as a model's answer with calls is (`answered`).
    fn invoked(
        &mut self,
        tool_sets: Vec<ToolSet>,
        message: Message,
        admitted: ToolCallState,
    ) -> Result<()> {
        let mut turn = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )?;
        turn.offer_tools(tool_sets);
        self.answered(Some(message), vec![admitted], &[])
    }

    /// The model answered `message` - `None` if the emit processors dropped it or its stream ended
    /// without one (issue 688) -, after the turn saw what the call was given along (`seen`, issue
    /// 282): said with its calls, as the tool guard `admitted` them, their approvals asked for. A
    /// message the emit processors drop is not said, and its calls are not run: a call runs only
    /// with the message that carries it (issue 557). An answer without calls ends a step of a
    /// plan, the next one beginning with another model call, or the answer
    /// (`TurnUnderWay::answered`); one with calls goes on to run them.
    fn answered(
        &mut self,
        message: Option<Message>,
        admitted: Vec<ToolCallState>,
        seen: &[Classification],
    ) -> Result<()> {
        let mut turn = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )?;
        let telling = &mut self.moving.telling;
        turn.see(seen);
        let calls = message.as_ref().is_some_and(|m| !m.tool_calls.is_empty());
        if let Some(message) = message {
            if calls {
                for request in turn.register_calls(message.id, admitted) {
                    turn.tell(request, telling);
                }
            }
            turn.say(message, telling);
        }
        if !calls {
            for event in turn.answered()? {
                turn.tell(event, telling);
            }
        }
        Ok(())
    }

    /// The activity at `activity` was carried out: what it brought taken over
    /// (`TurnUnderWay::take_activity_output`) and tried - once it is done, not as it began: one
    /// cut short by a stop is carried out again before the resumed turn calls its model -, the
    /// call follows,
    /// after any other activity due. It is told as finished once stored (issue 405): whoever
    /// reacts to it - a user interface reading what the agent uses - reads the context as it is
    /// now. A failure ends the turn - of a compaction, the call it was to make room for would not
    /// fit.
    fn activity_done(&mut self, activity: usize, output: ToolOutput) -> Result<()> {
        let component = &self.activities[activity];
        let name = component.activity().to_string();
        let mut turn = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )?;
        let said = turn
            .take_activity_output(&name, output)
            .map_err(ActivityFailed)
            .with_context(|| format!("component '{}' failed at {}", component.id, name))?;
        turn.running_loop_mut()?.try_activity(&component.id);
        let finished =
            ActorEvent::ActivityFinished { turn_id: turn.turn_id(), activity: name, output: said };
        turn.tell(finished, &mut self.moving.telling);
        Ok(())
    }

    /// The tool calls that may run now (`ToolStep::to_run`: every earlier call they conflict with
    /// has ended), started at once (`start_calls`). The turn's end, a stop or leaving starts no
    /// further call (issue 161): those left without a result are abandoned as the turn ends, or -
    /// stopped - told the model as not executed when the turn resumes (issues 75, 377). A user may
    /// interrupt one call alone, running or still to run in this step - also behind a call waiting
    /// for a person -, and the step goes on (issue 276); one interrupted before it ran is answered
    /// without running.
    ///
    /// Once every call has its result, the turn keeps the tool message for the model (issue 83),
    /// internal as the message that made the calls - a step of a plan, not its final answer -;
    /// then what came during the step, then what the successful calls ask of the course - a plan
    /// adopted after the message that answers its `create_plan` call, never between that call and
    /// its result, or the turn's end asked by a turn-end tool (issue 668). While a call waits for
    /// a person, the turn waits.
    fn next_call(&mut self) -> Moved {
        let mut turn = match TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        ) {
            Ok(turn) => turn,
            Err(e) => {
                self.fail_turn(&e);
                return self.handled();
            }
        };
        let to_run = turn.tool_step().map(ToolStep::to_run).unwrap_or_default();
        if !to_run.is_empty() {
            return self.start_calls(to_run);
        }
        let Some(calls) = turn.collect_step(&mut self.moving.telling) else {
            // It waits for a person: so does the turn, and the agent goes on between turns.
            self.doing = Doing::Nothing;
            return self.handled();
        };
        match turn.collected(&calls) {
            Ok(events) => {
                for event in events {
                    turn.tell(event, &mut self.moving.telling);
                }
            }
            Err(e) => self.fail_turn(&e),
        }
        self.handled()
    }

    /// Starts the calls `to_run` of the turn it works on (`ToolStep::to_run`), each with its place
    /// in the step and the answers to its questions, at once, reading the turn as it stood as they
    /// started (issue 667): each stored as running before it starts (issue 20), so that a cut-off
    /// leaves a call that may have run, not one told as not executed.
    fn start_calls(&mut self, to_run: Vec<(usize, ToolCall, Option<GivenAnswers>)>) -> Moved {
        let snapshot = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )
        .map(|mut turn| {
            if let Some(step) = turn.tool_step_mut() {
                to_run.iter().for_each(|(index, ..)| step.start(*index));
            }
            // A call that rewrites the transcript is given the branch it rewrites.
            let calls = turn.tool_step().map(ToolStep::calls).unwrap_or_default();
            let rewrites = |index: usize| {
                calls.get(index).is_some_and(|call| call.accesses.writes(TRANSCRIPT))
            };
            let rewriting: BTreeSet<usize> =
                to_run.iter().map(|(index, ..)| *index).filter(|index| rewrites(*index)).collect();
            let rewritten = (!rewriting.is_empty())
                .then(|| (rewriting, Box::new(turn.agent_channel().clone())));
            (Arc::new(turn.snapshot()), rewritten)
        });
        let (turn, rewritten) = match snapshot {
            Ok(taken) => taken,
            Err(e) => {
                self.fail_turn(&e);
                return self.handled();
            }
        };
        self.moving.change();
        let steps = to_run.into_iter().map(|(index, call, answers)| {
            let call = Box::new(call);
            let agent_channel = rewritten
                .as_ref()
                .filter(|(rewriting, _)| rewriting.contains(&index))
                .map(|(_, agent_channel)| agent_channel.clone());
            let turn = Arc::clone(&turn);
            (StepId::Call(index), Step::RunCall { call, answers, turn, agent_channel })
        });
        self.hand_over(Next::Await, steps.collect())
    }

    /// While calls of the turn it works on run, starts those that may run now beside them - none
    /// once the turn's end is decided, the run is to end, its channel was lowered or it failed,
    /// which the move after the last call's end carries out (issue 152) - and else waits for what
    /// they bring.
    fn calls_running(&mut self) -> Moved {
        let lowered = self.under_way().and_then(|turn| self.body.lowered(&turn.work));
        let goes_on = self.life == Life::Running
            && self.ending().is_none()
            && lowered.is_none()
            && !self.doing.failing();
        let to_run = match TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        ) {
            Ok(turn) if goes_on => turn.tool_step().map(ToolStep::to_run).unwrap_or_default(),
            _ => Vec::new(),
        };
        match to_run.is_empty() {
            true => self.moved(Next::Await),
            false => self.start_calls(to_run),
        }
    }

    // --- A turn's end -------------------------------------------------------------------------

    /// Takes the turn it works on over and ends it - reflected on, or cancelled: nothing of it is
    /// reflected on -, and works on nothing then: it lands asleep once the turn's answer is done
    /// and a turn-end tool asked for it (`stop`, `bye`: `Ending::Done` landing asleep), else idle -
    /// a cancelled turn whatever was asked.
    ///
    /// What the turn staged for a system service - its notes, its memory - is committed by the
    /// kernel (`WorkRuntime::commit_staged`, issues 518, 607), which announces it, and the turn
    /// is stored, before what it said and its `TurnFinished` are told (issue 65): whoever reacts
    /// to it - another agent whose turn it starts, a user interface reloading notes - reads the
    /// state as the turn left it. The requests of the calls it abandoned are withdrawn (issue
    /// 148). The end is told even with no final messages - a plan cancelled before any step
    /// produced a visible answer still has to tell observers that generation stopped.
    fn end_turn(&mut self, cancelled: bool) -> Result<()> {
        let turn = TurnUnderWay::of_step(
            self.agent_channel,
            self.doing.thread(),
            Arc::clone(&self.body.runtime),
        )?;
        // Read before the turn is taken over, which ends it.
        let asleep = !cancelled && turn.ending() == Some(Ending::Done { then: Landing::Asleep });
        let turn_id = turn.turn_id();
        let CommittedTurn { final_messages, answering, abandoned_calls, staged } =
            turn.commit(cancelled, &mut self.moving.telling);
        self.moving.commit([staged]);
        withdraw_inquiries(&answering, &abandoned_calls, &mut self.moving.telling);
        let finished =
            ActorEvent::TurnFinished { turn_id, messages: final_messages, deferred: false };
        self.moving.telling.tell(&answering, finished);
        if asleep {
            self.agent_channel.sleep();
        }
        self.doing = Doing::Nothing;
        self.moving.change();
        debug!(
            "Agent {} {} ended its turn{}",
            self.body.id(),
            self.body.scoped_name(),
            if cancelled { ", cancelled" } else { "" }
        );
        Ok(())
    }

    /// Gives up the turn under way after `error`: logs the full error and gives the turn up as
    /// failed (issue 145), so that users see what went wrong instead of a turn that never ends -
    /// while calls of its tool step run, once the last has ended, the others broken off, so that no
    /// end of a call comes after the turn is gone (issue 667). Between turns there is no turn to
    /// end, nor a request to answer in: it is logged only.
    fn fail_turn(&mut self, error: &Error) {
        let body = self.body;
        error!("Turn of agent {} {} failed: {:#}", body.id(), body.scoped_name(), error);
        let message = failure_message_with(error, judged);
        if self.doing.hold_failure(message.clone()) {
            self.abort_running(Interruption::TurnEnded);
            return;
        }
        self.give_up(GivenUpReason::Failed { message });
    }

    /// Gives up every turn under way (issue 602) - the one it works on and those that wait -, as
    /// it leaves the channel.
    fn give_up_every_turn(&mut self) {
        for thread in self.threads_under_way() {
            self.give_up_in(thread, GivenUpReason::Left);
        }
    }

    /// Gives the turn it works on up for `reason` (`give_up_in`); between turns there is nothing
    /// to give up.
    fn give_up(&mut self, reason: GivenUpReason) {
        let Some(thread) = self.doing.thread() else { return };
        self.give_up_in(thread, reason);
    }

    /// Gives up the person's call of the turn of `thread`, whose call was never made (issue 645):
    /// its first step cut off by a stop or a restart, or not begun as the run stops - as a call
    /// cut off before it was made, which tells the person why.
    fn give_up_uncalled(&mut self, thread: ThreadId) {
        info!(
            "Agent {} {} gives up its turn: the person's call was cut off before it was made",
            self.body.id(),
            self.body.scoped_name()
        );
        let message = "the call was cut off before it was made".to_string();
        self.give_up_in(thread, GivenUpReason::Failed { message });
    }

    /// Gives up the turn of `thread` for `reason` (issue 145) - failed, lowered, stopped, asked
    /// for again: its messages stay where they were said, followed by its end (issue 258) -
    /// recorded as lowered once the turn no longer flows into the channel (issue 141), whatever
    /// ended it, so that its model is given only which tools it called. The requests it still
    /// waited for are withdrawn (issue 148), and the channel's users are told with `TurnGivenUp`,
    /// with the reason recorded - also by an agent that was stopped or is leaving: the channel's
    /// run loop lets in what an actor sends until its task has ended (`handle_actor_event`, issue
    /// 262) - a channel that stops waits for its actors' tasks (`ChannelLoop::end_actors`, issue
    /// 187) -, and the shell sends what a move tells before it exits. Nothing if no turn is there.
    /// It no longer works on that turn.
    fn give_up_in(&mut self, thread: ThreadId, reason: GivenUpReason) {
        if self.doing.thread() == Some(thread) {
            self.doing = Doing::Nothing;
        }
        let Some(under_way) = self.agent_channel.state().turn(thread) else { return };
        let recorded = match self.body.lowered(&under_way.work) {
            Some(channel) => GivenUpReason::Lowered { channel },
            None => reason,
        };
        let turn_id = under_way.work.turn_id;
        let Some(turn) =
            TurnUnderWay::of(self.agent_channel, thread, Arc::clone(&self.body.runtime))
        else {
            return;
        };
        let (answering, abandoned_calls) = turn.give_up(recorded.clone(), &mut self.moving.telling);
        withdraw_inquiries(&answering, &abandoned_calls, &mut self.moving.telling);
        self.moving.telling.tell(&answering, ActorEvent::TurnGivenUp { turn_id, reason: recorded });
        self.moving.change();
    }
}

/// The first of `activities` due before the next model call of `turn` that the turn did not try
/// since its last call (issue 464), by its place among them.
///
/// # Errors
/// If the turn carries out a person's call: it runs no loop
/// (`TurnUnderWay::running_loop`).
fn due_activity(
    activities: &[ComponentImpl<dyn ActivityProvider>],
    turn: &TurnUnderWay<'_>,
) -> Result<Option<usize>> {
    let running = turn.running_loop()?;
    let situation = turn.situation();
    let branch = turn.branch();
    Ok(activities
        .iter()
        .position(|activity| !running.tried(&activity.id) && activity.is_due(&situation, &branch)))
}

/// Records the approver's `decision` on the approval `verdict` names, with whose answers made it
/// (issue 419), and returns the inquiries it leads to; `None` if no call waits for it - one
/// answered while the approver decided, whose request it withdrew (issue 482), is left out as an
/// answer no longer open is.
fn decided(
    agent: ActorId,
    turn: &mut TurnUnderWay<'_>,
    verdict: ApprovalVerdict,
    decision: ApprovalStatus,
) -> Option<Vec<ActorEvent>> {
    let id = verdict.id;
    let unrun = turn.unrun_results();
    let step = turn.tool_step_mut();
    let decided = step.and_then(|step| step.decide(id, decision, verdict.decisions, &unrun));
    let Some(asks) = decided.map(ToolCallState::question_id) else {
        info!("Agent {} leaves out a decision on approval {}: no call waits for it", agent, id);
        return None;
    };
    // An approved call that asks questions now: the turn asks them.
    Some(asks.and_then(|asks| turn.inquiry(asks)).into_iter().collect())
}

/// Withdraws the inquiries of the calls a turn `abandoned` as it ended, in its contexts
/// (`answering`), so that nobody is asked any longer to decide on, or answer for, a call that will
/// not run (issue 148): every abandoned call that waited for an approval - the approver ignores
/// what it does not hold - and every one that waited for answers, whose questions are closed for
/// those they were shown to (issue 165).
fn withdraw_inquiries(answering: &Answering, abandoned: &[ToolCallState], telling: &mut Telling) {
    for withdrawn in abandoned.iter().filter_map(ToolCallState::withdrawal) {
        telling.tell(answering, withdrawn);
    }
}

/// The agent's machine, as its shell drives it: one step of a turn at a time, the calls of a tool
/// step at once where they do not conflict.
impl Machine for AgentMachine<'_> {
    type EffectId = StepId;
    type Effect = Step;
    type Brought = StepEnd;

    /// One move from where the agent stands. What a signal decided is carried out here, by the
    /// next move once no step runs (issue 152): told to leave, the actor is leaving the channel -
    /// a turn under way is not resumed later, so every turn is given up rather than stored to be
    /// resumed (issues 75, 145), and the channel told, its farewell, which the channel takes until
    /// its task has ended (issue 262); told to stop, it ends with every turn stored where it
    /// stands, resumed when the channel runs again (issue 377); a turn whose end a cancel or a
    /// retry decided is ended, whatever step it stands at - as is one whose answer is done.
    fn advance(&mut self) -> Moved {
        // Between turns, a rest of a batch that may be answered is taken in first - while the run
        // goes on: one that ends begins no turn for it. What is held is stored with the state,
        // and the next run answers it (`Batch`, issue 645); leaving, it is let go below.
        let between_turns = !self.doing.stepping() && self.doing.thread().is_none();
        let goes_on = self.life == Life::Running;
        if between_turns
            && goes_on
            && self.agent_channel.state().batch.is_ready(&self.waiting_threads())
        {
            return self.moved(Next::TakeIn);
        }
        // Calls of its turn run: what else it does waits until none runs.
        if self.doing.calling() {
            return self.calls_running();
        }
        // The one step of its turn runs: nothing goes on before its end.
        if self.doing.stepping() {
            return self.moved(Next::Await);
        }
        match self.life {
            // Gone, it sleeps no more and answers nothing it was asked (`AgentChannel::left`).
            Life::Leaving => {
                self.give_up_every_turn();
                self.agent_channel.left();
                self.moving.change();
                self.ended = true;
                return self.moved(Next::Advance);
            }
            Life::Stopping => {
                self.moving.change();
                self.ended = true;
                return self.moved(Next::Advance);
            }
            Life::Running => {}
        }
        // Between turns. A turn that waits whose end a signal decided, or
        // one that goes on, comes first (issue 602).
        let Some(thread) = self.doing.thread() else {
            return match self.take_up_waiting() {
                true => self.handled(),
                false => self.moved(Next::Wait { until: None }),
            };
        };
        // Before every step of a turn: a turn that no longer flows into its channel - lowered
        // meanwhile - is given up, whatever it was about to do; nothing of it is run or taken
        // over (issue 141).
        if let Some(channel) = self.under_way().and_then(|turn| self.body.lowered(&turn.work)) {
            info!(
                "Agent {} {} gives up its turn: the channel was lowered to {}",
                self.body.id(),
                self.body.scoped_name(),
                channel
            );
            self.give_up(GivenUpReason::Lowered { channel });
            return self.handled();
        }
        if let Some(ending) = self.ending() {
            match ending {
                // Its answer asked for again, it is given up (issue 235), nothing of it having
                // reached the channel's history, and the request on its way begins the next one.
                Ending::Retried => {
                    if let Some(turn) = self.under_way().map(|turn| turn.work.turn_id) {
                        self.given_up_for.insert(thread, turn);
                    }
                    self.give_up(GivenUpReason::Retried);
                }
                // Cancelled, it is taken over as it stands.
                Ending::Cancelled => self.or_failed(|machine| machine.end_turn(true)),
                // A request to respond that is the very next event, in the turn's authority, the
                // turn answered too, and it is dropped (issue 567) - not by a person's call, which
                // answers nobody.
                Ending::Done { .. } => {
                    let answer = self.under_way().filter(|turn| !turn.is_call());
                    let initiator = answer.map(|t| t.work.event_context.initiator_id);
                    self.or_failed(|machine| machine.end_turn(false));
                    if let Some(initiator) = initiator {
                        self.moving.answered(thread, initiator);
                    }
                }
            }
            return self.handled();
        }
        // A person's call whose call was never made - its first step cut off by a stop or a
        // restart - is given up: nothing stands there to run, and the call is not made again.
        if self.under_way().is_some_and(|turn| turn.course.is_call_cut_off()) {
            self.give_up_uncalled(thread);
            return self.handled();
        }
        // A person's call goes on while the agent sleeps (issue 645), at the step of its turn.
        let standing = match self.under_way() {
            Some(turn) if self.agent_channel.goes_on_in(thread) => turn.standing(),
            _ => self.standing(),
        };
        match standing {
            // A turn that waits for a person waits, stored at that step, and the agent goes on
            // between turns (issue 602): what settles it is taken in there.
            ActorState::WaitingForUser => {
                self.doing = Doing::Nothing;
                self.handled()
            }
            ActorState::Planning => self.plan(thread),
            ActorState::ExecutingTools => self.next_call(),
            // No turn there any more: nothing to work on. Busy only while an activity runs, which
            // is a step awaited.
            ActorState::Idle | ActorState::Sleeping | ActorState::Busy => {
                self.doing = Doing::Nothing;
                self.handled()
            }
        }
    }

    /// Takes `input`, taken in by the shell.
    fn take(&mut self, input: Input) -> Moved {
        match input {
            Input::Closed => {
                self.ended = true;
                self.handled()
            }
            Input::TakenIn(taken) => self.taken_in(*taken),
            Input::HeardDuringTurn(heard) => self.heard_during_turn(heard),
            // It waits until no time: nothing comes due.
            Input::Due => self.moved(Next::Advance),
        }
    }

    fn brought(&mut self, step: StepId, end: StepEnd) -> Moved {
        self.step_ended(step, end)
    }

    /// Takes `signal`, left by a method of its actor (issue 152), decided on its state as it is: a
    /// cancel or a retry decides how a turn under way ends - the first decision stands, a retry
    /// giving it up (`Ending::Retried`) -, carried out by the next move that comes to it once no
    /// step of it runs; a call of the turn under way is interrupted alone, the one that runs broken
    /// off, one still to run answered at once without running (issue 276); a stop or leaving ends
    /// the run (issue 377); a wakeup ends a sleep. A step it ends is broken off (`Moved::abort`).
    fn on_signal(&mut self, signal: Signal) -> Moved {
        let abort = match signal {
            Signal::Cancel(thread) => {
                let threads = self.threads_under_way();
                let there = threads.into_iter().filter(|of| thread.is_none_or(|t| t == *of));
                let mut abort = None;
                for thread in there.collect::<Vec<_>>() {
                    if self.decide(thread, Ending::Cancelled) && self.doing.steps_in(thread) {
                        abort = Some(Interruption::TurnEnded);
                    }
                }
                abort
            }
            Signal::Retry(turn) => {
                let thread = self.agent_channel.thread_of(turn);
                let decided = thread.filter(|thread| self.decide(*thread, Ending::Retried));
                decided
                    .filter(|thread| self.doing.steps_in(*thread))
                    .map(|_| Interruption::TurnEnded)
            }
            Signal::InterruptCall { turn, call, by } => {
                self.interrupt_call(turn, &call, by);
                None
            }
            Signal::Stop => {
                self.life = self.life.max(Life::Stopping);
                self.doing.stepping().then_some(Interruption::Stopped)
            }
            Signal::End => {
                self.life = Life::Leaving;
                self.doing.stepping().then_some(Interruption::TurnEnded)
            }
            Signal::Wakeup => {
                if self.agent_channel.wake() {
                    self.moving.change();
                }
                None
            }
        };
        if let Some(why) = abort {
            self.abort_running(why);
        }
        // While a step runs, nothing goes on before its end: the shell waits for it. A signal
        // starts nothing: what the last move started stays what it started.
        let started = mem::take(&mut self.started);
        let moved = self.moved(Next::Advance);
        self.started = started;
        moved
    }

    /// What could not be told costs the turn it works on, which is given up; between turns
    /// nothing does.
    fn untold(&mut self, error: Error) -> Result<Moved, Error> {
        if self.under_way().is_none() {
            return Err(error);
        }
        let started = mem::take(&mut self.started);
        // The one step the move started never ran: what preparing held back comes back with it.
        if started.contains(&StepId::Turn) {
            return Ok(self.step_ended(StepId::Turn, StepEnd::Failed(error)));
        }
        // The calls the move started never ran: they run no longer, and are answered as not
        // executed with the turn given up (`TurnUnderWay::give_up`). Calls that run - started by
        // an earlier move - are broken off, and the turn is given up once their ends have come
        // (`fail_turn`); with none, at once.
        let mut failed = None;
        let mut taken = Vec::new();
        for id in started {
            let StepId::Call(index) = id else { continue };
            match self.doing.end_call(index, None) {
                CallEnd::Stale => {}
                CallEnd::Others(ended) => taken.extend(ended),
                CallEnd::Last { failed: held, taken: ended } => {
                    taken.extend(ended);
                    failed = held;
                }
            }
        }
        // What calls that ended brought and no call it never started holds back any more.
        if let Err(e) = self.take_over_calls(taken) {
            warn!("Agent {} cannot take over what its calls brought: {:#}", self.body.id(), e);
        }
        match failed {
            Some(message) => self.give_up(GivenUpReason::Failed { message }),
            None => self.fail_turn(&error),
        }
        Ok(self.handled())
    }

    /// The threads of its turns that wait (`Doing::waiting`): what happens there waits too, and
    /// what settles one is taken alone (`Intake::take_in`).
    fn waiting(&self) -> Waiting {
        self.doing.waiting(self.agent_channel)
    }

    /// The state the machine works on, for the shell to take in into or store.
    fn agent_channel(&mut self) -> &mut AgentChannel {
        self.agent_channel
    }

    /// The agent's span, where it stands, in the context of the turn it works on.
    fn span(&self) -> Span {
        let body = self.body;
        let work = self.under_way().map(|turn| &turn.work.event_context);
        agent_span(body.agent_id(), &body.scoped_name(), self.standing(), work)
    }
}

/// What is shown of `e`, if it is an error of a facet only an agent run here has: a tool's or an
/// activity's, each written to be read.
fn judged(e: &(dyn StdError + 'static)) -> Option<String> {
    match e.downcast_ref::<ToolError>() {
        Some(e) => Some(e.to_string()),
        None => e.downcast_ref::<ActivityFailed>().map(ToString::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::detached_actor_runtime;
    use anyhow::anyhow;
    use caelumora_domain::actor::{EventContext, RequestReason};
    use caelumora_domain::agent::testing::{asked_in, requested_operation};
    use caelumora_domain::agent::{AgentChannelState, AgentId, BatchTaken};
    use caelumora_domain::approval::Approval;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::course::testing::{in_tools, proposing};
    use caelumora_domain::course::Course;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::operation::{Access, Accesses};
    use caelumora_domain::plan::{Plan, PlanProgress};
    use caelumora_domain::tool::testing::{make_ready_call, make_tool_call, make_waiting_call};
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_domain::work::Work;
    use serde_json::Value;

    /// The body of an agent with a turn under way in its line, standing at `step` - a model call
    /// or a call waiting for a person -, and its state.
    fn under_way(step: ActorState) -> (AgentBody, AgentChannel) {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        let line = ThreadId::default();
        agent_channel.begin_turn(line, work);
        match step {
            ActorState::Planning => {}
            ActorState::WaitingForUser => {
                let asks = ToolCallState::pending(make_tool_call("ask"), Approval::default(), None);
                agent_channel.turn_mut(line).expect("begun").course = in_tools(vec![asks]);
            }
            step => panic!("no turn made to stand at {step:?}"),
        }
        assert_eq!(agent_channel.state().turn(line).map(TurnState::standing), Some(step));
        (body, agent_channel)
    }

    /// The control of an agent with `agent_channel` as it resumes.
    fn control_of(agent_channel: &AgentChannel) -> AgentControl {
        AgentControl::new(Doing::resuming(agent_channel).published(agent_channel))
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
        let started = moved.start.iter().map(|(_, step)| match step {
            Step::Prepare { .. } => "prepare",
            Step::CallModel { .. } => "call the model",
            Step::CarryOut { .. } => "carry out",
            Step::RunCall { .. } => "run a call",
            Step::Invoke { .. } => "make the call",
        });
        kinds.extend(started.map(str::to_string));
        let next = match moved.next {
            Next::Advance | Next::Await => None,
            Next::Hear(_) => Some("hear"),
            Next::Wait { .. } => Some("wait"),
            Next::TakeIn => Some("take in"),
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
    fn a_tool_s_and_an_activity_s_errors_are_told_as_they_say() {
        let failed = || ToolError::ExecutionFailed("the disk is full".to_string());
        let told = failure_message_with(&Error::new(failed()).context("calling"), judged);
        assert_eq!(told, failed().to_string(), "the tool's error, written to be read");
        let activity = Error::new(ActivityFailed(failed())).context("compacting");
        let told = failure_message_with(&activity, judged);
        assert_eq!(told, ActivityFailed(failed()).to_string(), "the activity's, before its cause");
    }

    #[test]
    fn a_model_call_is_counted_and_stored_before_it_is_made() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(kinds(&machine.advance()), ["tell []", "hear"], "what was said first");
        assert_eq!(
            kinds(&machine.take(Input::HeardDuringTurn(false))),
            ["store", "tell []", "call the model"]
        );
    }

    #[test]
    fn what_the_model_is_given_along_the_turn_sees_with_its_answer_and_only_then() {
        let internal = Classification::general(Confidentiality::Internal);
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let label = |machine: &mut AgentMachine<'_>| {
            let line = Some(ThreadId::default());
            TurnUnderWay::of_step(machine.agent_channel(), line, Arc::clone(&body.runtime))
                .unwrap()
                .situation()
                .label()
        };
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let before = label(&mut machine);
        assert_ne!(before, internal);
        machine.step_ended(StepId::Turn, StepEnd::Interrupted);
        assert_eq!(label(&mut machine), before, "a call broken off saw nothing");
        let seen = vec![internal.clone()];
        let moved = machine.step_ended(
            StepId::Turn,
            StepEnd::Answered { message: Some(answer("done")), admitted: Vec::new(), seen },
        );
        assert_eq!(
            kinds(&moved),
            ["store", "tell [\"CompleteMessageGenerated\"]"],
            "where it stands not told while it ends (issue 667)"
        );
        assert_eq!(label(&mut machine), internal, "seen with the answer");
        let done = Some(Ending::Done { then: Landing::Awake });
        assert_eq!(
            machine.under_way().and_then(|turn| turn.ending),
            done,
            "an answer without calls ends it"
        );
        assert_eq!(machine.standing(), ActorState::Planning, "where it stood");
    }

    #[test]
    fn a_turn_begun_is_stored_and_told_once_it_is_prepared() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken = TakenIn::Batch(BatchTaken {
            asked: ToAnswer { request: Some(request), ..ToAnswer::default() },
            ..BatchTaken::default()
        });
        let moved = machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(kinds(&moved), ["tell []", "prepare"], "nothing stored, nothing told yet");
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        assert_eq!(
            kinds(&machine.step_ended(StepId::Turn, prepared)),
            ["store", "tell [\"ResponseStarted\", \"StateChanged\"]"],
            "where it stands told after the turn began"
        );
        assert_eq!(machine.standing(), ActorState::Planning);
    }

    #[test]
    fn a_turn_is_committed_and_stored_before_its_end_is_told() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let line = ThreadId::default();
        agent_channel.turn_mut(line).unwrap().end_as(Ending::Done { then: Landing::Awake });
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let moved = machine.advance();
        assert_eq!(
            kinds(&moved),
            ["commit", "store", "tell [\"TurnFinished\", \"StateChanged\"]", "drop the answered"],
            "and the request it answered too is dropped (issue 567)"
        );
        assert_eq!(machine.standing(), ActorState::Idle);
        assert!(machine.agent_channel().state().turn(ThreadId::default()).is_none(), "taken over");
    }

    /// Issue 688: an answer without a message - dropped by the emit processors, or a stream that
    /// ended without one - ends the plain loop, and moves a plan on to its next step rather than
    /// ending the turn.
    #[test]
    fn an_answer_without_a_message_ends_the_plain_loop_and_moves_a_plan_on() {
        let silent = || StepEnd::Answered { message: None, admitted: Vec::new(), seen: Vec::new() };
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let moved = machine.step_ended(StepId::Turn, silent());
        assert_eq!(kinds(&moved), ["store", "tell []"]);
        let done = Some(Ending::Done { then: Landing::Awake });
        assert_eq!(machine.under_way().and_then(|turn| turn.ending), done, "not another call");

        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let course = agent_channel.turn_mut(ThreadId::default()).map(|turn| &mut turn.course);
        let words = |_: &Plan, _: PlanProgress| Ok(String::new());
        let adopted = course.expect("a turn").collected(&[proposing(&["first", "second"])], words);
        adopted.expect("worded");
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.step_ended(StepId::Turn, silent());
        let turn = machine.under_way().expect("it goes on");
        assert!(turn.ending.is_none(), "the turn goes on");
        let at = turn.course.plan().map(|(_, at)| at);
        assert_eq!(at, Some(PlanProgress::Step(1)), "with the plan's next step");
    }

    /// The model's answer making `calls`, each of a tool of its name touching what its accesses
    /// name (issue 667).
    fn calling(calls: &[(&str, Vec<Access>)]) -> StepEnd {
        let call = |id: &str| ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let tool_calls = calls.iter().map(|(id, _)| call(id)).collect();
        let message = Message { tool_calls, ..answer("calls") };
        let touching = |(id, accesses): &(&str, Vec<Access>)| {
            ToolCallState::approved(call(id)).touching(Accesses::Declared(accesses.clone()))
        };
        let admitted = calls.iter().map(touching).collect();
        StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() }
    }

    /// The model's answer calling `a` and `b`, which read what they name alike - and so run at
    /// once (issue 667).
    fn reading_both() -> StepEnd {
        calling(&[("a", vec![Access::read("notes://**")]), ("b", vec![Access::read("notes://**")])])
    }

    /// The model's answer calling `a`, which writes a note, `b`, which reads a workspace - and so
    /// runs beside it -, and `c`, which reads the note `a` writes, and so waits for it (issue 667).
    fn writing_then_reading() -> StepEnd {
        calling(&[
            ("a", vec![Access::write("notes://n")]),
            ("b", vec![Access::read("workspace://w/**")]),
            ("c", vec![Access::read("notes://n")]),
        ])
    }

    /// A machine of `body`, its turn standing in the tool step `answered` makes, the
    /// calls that may run started: what they were started as.
    fn started_calls(machine: &mut AgentMachine<'_>, answered: StepEnd) -> Vec<StepId> {
        machine.start(&[]);
        machine.step_ended(StepId::Turn, answered);
        machine.advance().start.iter().map(|(id, _)| *id).collect()
    }

    /// The result of the call `id` of the step, as its tool gave it.
    fn ran(id: &str) -> StepEnd {
        let call = ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let result =
            ToolCallResult::of(&call, Default::default(), "done".into(), Default::default());
        StepEnd::CallDone { result, changes: TurnChanges::default() }
    }

    /// Issue 667: calls that do not conflict run at once, each stored as running before it starts,
    /// and the step is collected once the last has its result.
    #[test]
    fn calls_that_do_not_conflict_run_at_once_and_the_step_is_collected_after_the_last() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.step_ended(StepId::Turn, reading_both());
        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell []", "run a call", "run a call"], "both, stored");
        let started: Vec<StepId> = moved.start.iter().map(|(id, _)| *id).collect();
        assert_eq!(started, [StepId::Call(0), StepId::Call(1)]);
        assert_eq!(kinds(&machine.step_ended(StepId::Call(1), ran("b"))), ["store", "tell []"]);
        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["tell []"], "the other runs: nothing else goes on");
        assert!(matches!(moved.next, Next::Await), "it waits for the other");
        machine.step_ended(StepId::Call(0), ran("a"));
        machine.advance();
        assert_eq!(machine.standing(), ActorState::Planning, "the step collected after the last");
        let messages =
            machine.agent_channel().state().record.transcript.messages(ThreadId::default());
        let results = &messages.last().unwrap().tool_results;
        let ids: Vec<&str> = results.iter().map(|r| r.tool_name.as_str()).collect();
        assert_eq!(ids, ["a", "b"], "the results in the order the model made the calls");
    }

    /// Issue 645: a call whose changes cannot be taken over - a compaction whose replacement does
    /// not apply to the transcript - is recorded as failed, saying why, not as what it would have
    /// done; nothing of its changes is taken over, nor what it read recorded, and the turn goes on.
    #[test]
    fn a_call_whose_changes_cannot_be_taken_over_is_recorded_as_failed() {
        use caelumora_domain::agent::BranchReplacement;
        use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
        use caelumora_domain::digest::Encoder;
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        let compacting = calling(&[("a", vec![Access::write(TRANSCRIPT)])]);
        let started = started_calls(&mut machine, compacting);
        assert_eq!(started, [StepId::Call(0)]);
        let StepEnd::CallDone { mut result, mut changes } = ran("a") else { unreachable!() };
        let read = KnowledgeRef {
            channel: Default::default(),
            session: Default::default(),
            source: KnowledgeSource::History { digest: None, from: None },
            classification: None,
            private: false,
        };
        result.knowledge.push(read);
        let nowhere = Some(Encoder::new("on no branch").finish());
        changes.replace(BranchReplacement {
            messages: vec![(answer("summary"), None)],
            further_calls: Vec::new(),
            keep_from: nowhere,
        });
        changes.give(answer("of a"), None);
        machine.step_ended(StepId::Call(0), StepEnd::CallDone { result, changes });
        let step = machine.under_way().and_then(TurnState::tool_step).expect("a tool step");
        let failed = step.calls()[0].result().expect("recorded");
        assert_eq!(failed.status, ToolResultStatus::Failed, "{failed:?}");
        let why = "nothing of its context could be replaced";
        assert!(failed.content.contains(why), "saying why: {failed:?}");
        assert!(failed.knowledge.is_empty(), "nothing it read kept");
        let work = &machine.under_way().expect("under way").work;
        assert!(work.context.frame.knowledge.is_empty(), "nor recorded with the turn");
        machine.advance();
        assert_eq!(machine.standing(), ActorState::Planning, "the turn goes on");
        let given = machine.agent_channel().state().record.transcript.messages(ThreadId::default());
        assert!(given.iter().all(|m| m.content.as_deref() != Some("of a")), "nothing taken over");
    }

    /// The result of the call `id` of the step, which gives the agent `text` to read.
    fn giving(id: &str, text: &str) -> StepEnd {
        let StepEnd::CallDone { result, mut changes } = ran(id) else { unreachable!() };
        changes.give(answer(text), None);
        StepEnd::CallDone { result, changes }
    }

    /// Issue 667: what calls that run at once bring is taken over in the order the model made
    /// them, whichever ends first: the end of a call is held until every earlier call that runs has
    /// ended - its result too, so that a restart meanwhile finds it running.
    #[test]
    fn what_calls_running_at_once_bring_is_taken_over_in_the_order_they_were_made() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        started_calls(&mut machine, reading_both());
        machine.step_ended(StepId::Call(1), giving("b", "of b"));
        let step = machine.under_way().and_then(TurnState::tool_step).expect("a tool step");
        assert!(step.calls()[1].result().is_none(), "held while the earlier call runs");
        let turn = machine.under_way().map(|turn| turn.work.turn_id).expect("a turn");
        let interrupt = Signal::InterruptCall { turn, call: "b".into(), by: "alice".into() };
        assert!(!control.signal(interrupt), "a call that ended is none to interrupt");
        machine.step_ended(StepId::Call(0), giving("a", "of a"));
        let step = machine.under_way().and_then(TurnState::tool_step).expect("a tool step");
        assert!(step.calls().iter().all(|call| call.result().is_some()), "both taken over");
        machine.advance();
        let messages =
            machine.agent_channel().state().record.transcript.messages(ThreadId::default());
        let [.., tool, of_a, of_b] = messages.as_slice() else { panic!("{messages:?}") };
        assert_eq!(tool.role, MessageRole::Tool, "written after the step's tool message");
        let given = [of_a, of_b].map(|m| m.content.as_deref());
        assert_eq!(given, [Some("of a"), Some("of b")], "in the order the model made the calls");
    }

    /// Issue 667: while calls run, the agent takes in nothing but the signals - an approval or an
    /// answer for another call of the step, which waits for a person, is taken in once they have
    /// ended.
    #[test]
    fn what_settles_a_call_is_taken_in_only_once_the_calls_that_run_have_ended() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        let call = |id: &str| ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let touching = |pattern: &str| Accesses::Declared(vec![Access::read(pattern)]);
        let message = Message { tool_calls: vec![call("a"), call("b")], ..answer("calls") };
        let admitted = vec![
            ToolCallState::approved(call("a")).touching(touching("notes://**")),
            ToolCallState::pending(call("b"), Approval::default(), None)
                .touching(touching("workspace://**")),
        ];
        let answered = StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() };
        let started = started_calls(&mut machine, answered);
        assert_eq!(started, [StepId::Call(0)], "the other waits for a person");
        assert_eq!(machine.standing(), ActorState::ExecutingTools, "not waiting while one runs");
        let moved = machine.advance();
        assert!(matches!(moved.next, Next::Await), "nothing taken in but the signals");
        machine.step_ended(StepId::Call(0), ran("a"));
        let mut moved = machine.advance();
        for _ in 0..3 {
            if !matches!(moved.next, Next::Advance) {
                break;
            }
            moved = machine.advance();
        }
        assert!(matches!(moved.next, Next::Wait { .. }), "then what settles the other is taken in");
        assert_eq!(machine.standing(), ActorState::WaitingForUser);
    }

    /// Issue 667: a call waiting for an earlier one it conflicts with starts as that one ends,
    /// while another still runs.
    #[test]
    fn a_call_starts_as_the_earlier_one_it_conflicts_with_ends_while_another_runs() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        let started = started_calls(&mut machine, writing_then_reading());
        assert_eq!(started, [StepId::Call(0), StepId::Call(1)], "the reader of the note waits");
        machine.step_ended(StepId::Call(0), ran("a"));
        let moved = machine.advance();
        let started: Vec<StepId> = moved.start.iter().map(|(id, _)| *id).collect();
        assert_eq!(started, [StepId::Call(2)], "the note written, while the other runs");
    }

    /// Issue 667: a cancel, a stop or leaving while calls run breaks them off, starts no call
    /// meanwhile, and is carried out once the last has ended.
    #[test]
    fn a_cancel_a_stop_or_leaving_while_calls_run_is_carried_out_once_the_last_ended() {
        for signal in [Signal::Cancel(None), Signal::Stop, Signal::End] {
            let (body, mut agent_channel) = under_way(ActorState::Planning);
            let control = control_of(&agent_channel);
            let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
            started_calls(&mut machine, writing_then_reading());
            let moved = signalled(&mut machine, &control, signal.clone());
            assert_eq!(moved.abort.len(), 2, "both broken off: {signal:?}");
            machine.step_ended(StepId::Call(0), ran("a"));
            let moved = machine.advance();
            assert!(moved.start.is_empty(), "the call it let run does not start: {signal:?}");
            assert!(matches!(moved.next, Next::Await), "it waits for the other: {signal:?}");
            machine.step_ended(StepId::Call(1), ran("b"));
            let moved = machine.advance();
            let kinds = kinds(&moved);
            match signal {
                Signal::Cancel(_) => assert!(kinds.iter().any(|k| k.contains("TurnFinished"))),
                _ => assert_eq!(kinds.last().unwrap(), "exit", "the run ends: {signal:?}"),
            }
        }
    }

    /// Issue 667: what started calls cannot be told: those calls never ran, the one that runs
    /// beside them is broken off, and the turn is given up as failed once it ended - an end of a
    /// call that came after is nothing.
    #[test]
    fn what_could_not_be_told_gives_the_turn_up_once_the_calls_that_run_ended() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        started_calls(&mut machine, writing_then_reading());
        machine.step_ended(StepId::Call(0), ran("a"));
        machine.advance();
        let moved = machine.untold(anyhow!("the channel is gone")).unwrap();
        assert_eq!(moved.abort, [(StepId::Call(1), Interruption::TurnEnded)], "the one that runs");
        assert!(machine.under_way().is_some(), "kept while it runs");
        let moved = machine.step_ended(StepId::Call(1), ran("b"));
        assert!(kinds(&moved).iter().any(|k| k.contains("TurnGivenUp")), "given up once it ended");
        assert!(machine.under_way().is_none());
        let messages =
            machine.agent_channel().state().record.transcript.messages(ThreadId::default());
        let results = &messages.last().unwrap().tool_results;
        let statuses: Vec<ToolResultStatus> = results.iter().map(|r| r.status).collect();
        let ran_and_not =
            [ToolResultStatus::Ok, ToolResultStatus::Ok, ToolResultStatus::NotExecuted];
        assert_eq!(statuses, ran_and_not, "the call that never started: not executed");
        let late = machine.step_ended(StepId::Call(2), ran("c"));
        assert_eq!(kinds(&late), ["tell []"], "of a call it no longer runs: nothing");
    }

    /// Issue 667: what a move told while calls run - one of them ended - cannot be told: the
    /// turn is kept while the other runs, which is broken off, and given up once it ended.
    #[test]
    fn what_could_not_be_told_while_calls_run_breaks_them_off_and_waits_for_their_ends() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        started_calls(&mut machine, reading_both());
        machine.step_ended(StepId::Call(1), ran("b"));
        let moved = machine.untold(anyhow!("the channel is gone")).unwrap();
        assert_eq!(moved.abort, [(StepId::Call(0), Interruption::TurnEnded)], "the one that runs");
        assert!(machine.under_way().is_some(), "kept while it runs");
        let moved = machine.step_ended(StepId::Call(0), ran("a"));
        assert!(kinds(&moved).iter().any(|k| k.contains("TurnGivenUp")), "given up once it ended");
    }

    /// Issue 667: once the turn failed while calls run, no call starts any more - not one the end
    /// of another lets run.
    #[test]
    fn no_call_starts_once_the_turn_failed_while_calls_run() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        let answered = calling(&[
            ("a", vec![Access::read("workspace://w/**")]),
            ("b", vec![Access::write("notes://n")]),
            ("c", vec![Access::read("notes://n")]),
        ]);
        let started = started_calls(&mut machine, answered);
        assert_eq!(started, [StepId::Call(0), StepId::Call(1)], "the reader of the note waits");
        machine.step_ended(StepId::Call(1), ran("b"));
        machine.untold(anyhow!("the channel is gone")).unwrap();
        let moved = machine.advance();
        assert!(moved.start.is_empty(), "the reader of the note, free now, does not start");
        assert!(matches!(moved.next, Next::Await), "it waits for the call that runs");
    }

    /// Issue 667: of calls that run at once, a user interrupts one alone, and the turn's end breaks
    /// off every one that runs.
    #[test]
    fn of_calls_that_run_at_once_one_is_interrupted_alone_and_the_turns_end_breaks_off_all() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let turn = agent_channel.state().turn(ThreadId::default()).unwrap().work.turn_id;
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.step_ended(StepId::Turn, reading_both());
        machine.advance();
        let interrupt = Signal::InterruptCall { turn, call: "b".into(), by: "alice".into() };
        let moved = signalled(&mut machine, &control, interrupt);
        let alone = [(StepId::Call(1), Interruption::ByUser("alice".into()))];
        assert_eq!(moved.abort, alone, "the one interrupted alone");
        let moved = signalled(&mut machine, &control, Signal::Cancel(None));
        let every = [
            (StepId::Call(0), Interruption::TurnEnded),
            (StepId::Call(1), Interruption::TurnEnded),
        ];
        assert_eq!(moved.abort, every, "every call that runs");
    }

    #[test]
    fn the_calls_of_a_step_run_one_by_one_each_stored_before_it_starts() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let call = |id: &str| ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let message = Message { tool_calls: vec![call("a"), call("b")], ..answer("calls") };
        let admitted = vec![ToolCallState::approved(call("a")), ToolCallState::approved(call("b"))];
        let answered = StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() };
        machine.step_ended(StepId::Turn, answered);
        assert_eq!(machine.standing(), ActorState::ExecutingTools);
        let turn = machine.agent_channel().state().turn(ThreadId::default()).unwrap().work.turn_id;

        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell []", "run a call"], "the first alone, stored");
        let Some((StepId::Call(index), Step::RunCall { call: first, .. })) =
            moved.start.into_iter().next()
        else {
            panic!("a call to run")
        };
        assert_eq!((index, first.function_name.as_str()), (0, "a"));
        // The second, still to run, a user interrupts on its own (issue 276): answered at once.
        let interrupt = Signal::InterruptCall { turn, call: "b".into(), by: "alice".into() };
        let moved = signalled(&mut machine, &control, interrupt.clone());
        assert_eq!(
            (kinds(&moved), moved.abort),
            (vec!["store".into(), "tell []".into()], Vec::new())
        );
        assert!(!control.signal(interrupt), "once");
        let ran = ToolCallResult::of(&first, Default::default(), "done".into(), Default::default());
        let done = StepEnd::CallDone { result: ran, changes: TurnChanges::default() };
        assert_eq!(
            kinds(&machine.step_ended(StepId::Call(index), done)),
            ["store", "tell []"],
            "its result stored"
        );
        let moved = machine.advance();
        let told = "tell [\"CompleteMessageGenerated\", \"StateChanged\"]";
        assert_eq!(kinds(&moved), ["store", told]);
        assert_eq!(machine.standing(), ActorState::Planning, "the step collected");
        let messages =
            machine.agent_channel().state().record.transcript.messages(ThreadId::default());
        let results = &messages.last().unwrap().tool_results;
        assert_eq!(
            results.iter().map(|r| r.status).collect::<Vec<_>>(),
            [ToolResultStatus::Ok, ToolResultStatus::NotExecuted],
            "the second answered without running"
        );
    }

    #[test]
    fn a_step_that_fails_gives_its_turn_up_and_says_so() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let moved = machine.step_ended(StepId::Turn, StepEnd::Failed(anyhow!("boom")));
        assert_eq!(kinds(&moved), ["store", "tell [\"TurnGivenUp\", \"StateChanged\"]"]);
        assert_eq!(machine.standing(), ActorState::Idle);
    }

    /// The signals a test leaves in `control` as the methods of `Actor` and `Turns` do, each
    /// decided by `machine` as its shell takes it.
    fn signalled(machine: &mut AgentMachine<'_>, control: &AgentControl, signal: Signal) -> Moved {
        assert!(control.signal(signal), "it reaches something");
        let mut taken = control.take();
        assert_eq!(taken.len(), 1);
        machine.on_signal(taken.remove(0))
    }

    #[test]
    fn a_cancel_breaks_off_the_step_that_runs_and_the_next_move_ends_the_turn() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(kinds(&machine.take(Input::HeardDuringTurn(false)))[2], "call the model");
        let moved = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(
            moved.abort,
            [(StepId::Turn, Interruption::TurnEnded)],
            "the model call is broken off"
        );
        assert_eq!(kinds(&moved), ["store", "tell []"], "its end decided and stored at once");
        assert_eq!(machine.under_way().and_then(|turn| turn.ending), Some(Ending::Cancelled));
        assert_eq!(machine.standing(), ActorState::Planning, "not told: no step (issue 667)");
        let moved = machine.step_ended(StepId::Turn, StepEnd::Interrupted);
        assert_eq!(kinds(&moved), ["store", "tell []"]);
        let moved = machine.advance();
        let ended = ["commit", "store", "tell [\"TurnFinished\", \"StateChanged\"]"];
        assert_eq!(kinds(&moved), ended, "ended by the next move");
    }

    #[test]
    fn of_a_cancel_and_a_retry_the_first_decides_and_a_retry_alone_gives_the_turn_up() {
        let turn_of = |agent_channel: &AgentChannel| {
            agent_channel.state().turn(ThreadId::default()).unwrap().work.turn_id
        };
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let turn = turn_of(&agent_channel);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.advance();
        signalled(&mut machine, &control, Signal::Cancel(None));
        let moved = signalled(&mut machine, &control, Signal::Retry(turn));
        assert_eq!(kinds(&moved), ["tell []"], "the cancel came first: nothing decided");
        let moved = machine.advance();
        let finished = "tell [\"TurnFinished\", \"StateChanged\"]";
        assert_eq!(kinds(&moved)[2], finished, "taken over as cancelled");

        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let turn = turn_of(&agent_channel);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.advance();
        signalled(&mut machine, &control, Signal::Retry(turn));
        assert_eq!(machine.under_way().and_then(|turn| turn.ending), Some(Ending::Retried));
        let moved = machine.advance();
        let given_up = ["store", "tell [\"TurnGivenUp\", \"StateChanged\"]"];
        assert_eq!(kinds(&moved), given_up, "given up (issue 235)");
        assert_eq!(machine.standing(), ActorState::Idle);
    }

    /// A user interrupting a call the move just stored as running, before the shell ran it: the
    /// step is broken off, and still ends with the call's result - never `Interrupted`, which
    /// would leave the call running without one.
    #[test]
    fn a_call_interrupted_as_it_starts_is_broken_off_and_still_answered() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let call = ToolCall::new(Some("a".to_string()), "a", serde_json::Value::Null);
        let message = Message { tool_calls: vec![call.clone()], ..answer("calls") };
        let admitted = vec![ToolCallState::approved(call.clone())];
        machine.step_ended(
            StepId::Turn,
            StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() },
        );
        let turn = machine.agent_channel().state().turn(ThreadId::default()).unwrap().work.turn_id;
        assert_eq!(kinds(&machine.advance())[2], "run a call", "stored as running");
        let interrupt = Signal::InterruptCall { turn, call: "a".into(), by: "alice".into() };
        let moved = signalled(&mut machine, &control, interrupt);
        assert_eq!(
            moved.abort,
            [(StepId::Call(0), Interruption::ByUser("alice".into()))],
            "broken off"
        );
        let interrupted = ToolCallResult::of(
            &call,
            ToolResultStatus::Interrupted,
            "interrupted".into(),
            Default::default(),
        );
        let done = StepEnd::CallDone { result: interrupted, changes: TurnChanges::default() };
        machine.step_ended(StepId::Call(0), done);
        machine.advance();
        assert_eq!(
            machine.standing(),
            ActorState::Planning,
            "the step collected, the turn goes on"
        );
    }

    /// A signal while a turn is prepared hands over only what it did itself: what beginning the
    /// turn told and changed waits for the turn to be prepared (issue 667, step 5a).
    #[test]
    fn a_signal_while_a_turn_is_prepared_leaves_its_beginning_held_back() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken = TakenIn::Batch(BatchTaken {
            asked: ToAnswer { request: Some(request), ..ToAnswer::default() },
            ..BatchTaken::default()
        });
        assert_eq!(kinds(&machine.take(Input::TakenIn(Box::new(taken)))), ["tell []", "prepare"]);
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(kinds(&moved), ["tell []"], "nothing of the turn begun stored or told");
        assert_eq!(
            moved.abort,
            [(StepId::Turn, Interruption::Stopped)],
            "preparing does not heed it"
        );
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        let began = ["store", "tell [\"ResponseStarted\", \"StateChanged\"]"];
        assert_eq!(kinds(&machine.step_ended(StepId::Turn, prepared)), began);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []", "exit"], "then it stops");
    }

    /// A cancel reaches a turn while it is prepared (issue 667, step 5c-3): the agent stands in it
    /// from its beginning. Nothing of it is stored or told before it is prepared; then it is
    /// taken over.
    #[test]
    fn a_turn_being_prepared_is_cancelled_once_it_is_prepared() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken = TakenIn::Batch(BatchTaken {
            asked: ToAnswer { request: Some(request), ..ToAnswer::default() },
            ..BatchTaken::default()
        });
        machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(control.standing(), ActorState::Planning, "in the turn from its beginning");
        assert_eq!(control.answering_in(), Some(ThreadId::default()));
        let moved = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(kinds(&moved), ["tell []"], "neither stored nor told before it is prepared");
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        let began = ["store", "tell [\"ResponseStarted\"]"];
        assert_eq!(
            kinds(&machine.step_ended(StepId::Turn, prepared)),
            began,
            "its end decided: not told"
        );
        assert_eq!(machine.under_way().and_then(|turn| turn.ending), Some(Ending::Cancelled));
        let ended = ["commit", "store", "tell [\"TurnFinished\", \"StateChanged\"]"];
        assert_eq!(kinds(&machine.advance()), ended, "taken over: idle, as published in between");
    }

    /// Issues 269, 645: a request of an operation of the agent is a person's call, made in
    /// a turn of its own where it came in what is taken in - begun, then made and admitted as its
    /// first step -, and what came before it is taken in with what follows it once it ended.
    #[test]
    fn a_persons_call_is_made_where_it_came_and_the_batch_goes_on() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let commanded = ActorEvent::CommandRequested {
            command: "unknown".to_string(),
            args: String::new(),
            agent: ActorId::Agent(body.agent_id()),
        };
        let alice = EventContext::new(
            Default::default(),
            Default::default(),
            ActorId::User(UserId::new()),
            "alice",
        );
        let command = Envelope::new(alice, commanded);
        let asked = ToAnswer { request: Some(request), ..ToAnswer::default() };
        let taken = TakenIn::Batch(BatchTaken { asked, command: Some(command) });
        let moved = machine.take(Input::TakenIn(Box::new(taken)));
        let begun = ["store", "tell [\"ResponseStarted\", \"StateChanged\"]", "make the call"];
        assert_eq!(kinds(&moved), begun, "a turn of its own");
        let unknown = ToolCall::new(Some("c".to_string()), "unknown", Value::Null);
        let result = ToolCallResult::of(
            &unknown,
            ToolResultStatus::UnknownTool,
            String::new(),
            Default::default(),
        );
        let made =
            Message { tool_calls: vec![unknown.clone()], ..Message::new(Default::default()) };
        let answered = StepEnd::Answered {
            message: Some(made),
            admitted: vec![ToolCallState::answered(unknown, result)],
            seen: Vec::new(),
        };
        machine.step_ended(StepId::Turn, answered);
        let collected = kinds(&machine.advance());
        assert_eq!(collected, ["store", "tell [\"CompleteMessageGenerated\"]"], "its result said");
        let ended = kinds(&machine.advance());
        assert!(ended.iter().any(|kind| kind.contains("TurnFinished")), "ended: {ended:?}");
        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["tell []", "take in"], "then what came before it");
        let moved = machine.take(Input::TakenIn(Box::default()));
        assert_eq!(
            kinds(&moved),
            ["tell []", "prepare"],
            "the request before it answered after it"
        );
    }

    /// A batch of `asked` ended by alice's request of an operation of the agent of `body`.
    fn ended_by_a_call(body: &AgentBody, asked: ToAnswer) -> Box<TakenIn> {
        ended_by_a_call_of(body, asked, ActorId::User(UserId::new()))
    }

    /// A batch of `asked` ended by `sender`'s request of an operation of the agent of `body`.
    fn ended_by_a_call_of(body: &AgentBody, asked: ToAnswer, sender: ActorId) -> Box<TakenIn> {
        let by = EventContext::new(Default::default(), Default::default(), sender, "alice");
        let command = Some(requested_operation(by, ActorId::Agent(body.agent_id())));
        Box::new(TakenIn::Batch(BatchTaken { asked, command }))
    }

    /// `agent_channel` as its store gives it to the next run.
    fn stored(agent_channel: &AgentChannel) -> AgentChannel {
        let document = serde_json::to_value(agent_channel.state()).expect("stored");
        AgentChannel::new(serde_json::from_value(document).expect("loaded"))
    }

    /// Issue 645: what came before a person's call is held with the state from the move that
    /// takes the batch in, never the call; stopped while the call is made, the next run - built
    /// from what was stored - answers it, once, without anything new reaching it.
    #[test]
    fn a_rest_held_as_the_run_stops_is_answered_once_by_the_next() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let line = ThreadId::default();
        let moved = machine.take(Input::TakenIn(ended_by_a_call(&body, asked_in(line))));
        assert!(kinds(&moved).contains(&"make the call".to_string()), "{:?}", kinds(&moved));
        assert!(moved.store, "stored as the call begins");
        let held =
            serde_json::to_value(&machine.agent_channel().state().batch).unwrap().to_string();
        assert!(held.contains("ResponseRequested"), "and with it what came before: {held}");
        assert!(!held.contains("CommandRequested"), "never the call: {held}");
        signalled(&mut machine, &control, Signal::Stop);
        machine.step_ended(StepId::Turn, StepEnd::Interrupted);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []", "exit"], "stopped");
        drop(machine);

        let mut agent_channel = stored(&agent_channel);
        assert!(!agent_channel.state().batch.is_empty(), "held as stored");
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let mut moved = machine.advance();
        while !kinds(&moved).contains(&"take in".to_string()) {
            assert!(!kinds(&moved).contains(&"wait".to_string()), "{:?}", kinds(&moved));
            moved = machine.advance();
        }
        let moved = machine.take(Input::TakenIn(Box::default()));
        assert_eq!(kinds(&moved), ["tell []", "prepare"], "answered, with nothing new taken in");
        assert!(machine.agent_channel().state().batch.is_empty(), "once");
    }

    /// Issue 645: what was asked in the thread of a turn that waits for a person waits with it,
    /// also across a stop: stored, the next run answers it once that turn ended.
    #[test]
    fn a_rest_that_waits_with_a_turn_waits_on_across_a_stop() {
        let (body, mut agent_channel) = under_way(ActorState::WaitingForUser);
        let line = ThreadId::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let asked = BatchTaken { asked: asked_in(line), ..BatchTaken::default() };
        machine.take(Input::TakenIn(Box::new(TakenIn::Batch(asked))));
        assert!(!machine.agent_channel().state().batch.is_empty(), "it waits with the turn");
        signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []", "exit"], "stopped");
        drop(machine);

        let mut agent_channel = stored(&agent_channel);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "waiting on");
        signalled(&mut machine, &control, Signal::Cancel(None));
        let mut moved = machine.advance();
        while !kinds(&moved).contains(&"take in".to_string()) {
            assert!(!kinds(&moved).contains(&"wait".to_string()), "{:?}", kinds(&moved));
            moved = machine.advance();
        }
        let moved = machine.take(Input::TakenIn(Box::default()));
        assert_eq!(kinds(&moved), ["tell []", "prepare"], "answered once the turn ended");
        assert!(machine.agent_channel().state().batch.is_empty());
    }

    /// Issue 645: what an agent was asked in a thread it was let go from and taken into again
    /// while it was stopped is let go as the next run starts, as taking in the leave would have.
    #[test]
    fn a_rest_held_in_a_thread_left_meanwhile_is_let_go_as_the_run_starts() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let side = ThreadId::new();
        let mut agent_channel = AgentChannel::default();
        let call = ended_by_a_call(&body, asked_in(side));
        let TakenIn::Batch(taken) = *call else { unreachable!() };
        assert!(matches!(agent_channel.take_asked(taken, &BTreeSet::new()), Taking::Command(_)));
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[(side, Some(Position::new(3)))]);
        assert!(machine.agent_channel().state().batch.is_empty(), "let go");
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "nothing to answer");
    }

    /// Issue 645: an agent that leaves its channel answers nothing it was asked there, also what
    /// waits with a turn: a participant that joins again is asked nothing.
    #[test]
    fn an_agent_that_leaves_is_stored_asked_nothing() {
        let (body, mut agent_channel) = under_way(ActorState::WaitingForUser);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let asked = BatchTaken { asked: asked_in(ThreadId::default()), ..BatchTaken::default() };
        machine.take(Input::TakenIn(Box::new(TakenIn::Batch(asked))));
        assert!(!machine.agent_channel().state().batch.is_empty(), "it waits with the turn");
        signalled(&mut machine, &control, Signal::End);
        let mut moved = machine.advance();
        while !kinds(&moved).contains(&"exit".to_string()) {
            moved = machine.advance();
        }
        assert!(machine.agent_channel().state().batch.is_empty(), "stored asked nothing");
    }

    /// Issue 645 (question 41): an agent stopped between turns while a rest it holds may be
    /// answered takes nothing in before the run ends - it begins no turn - and leaves it stored,
    /// for the next run to answer once; one that leaves its channel lets go of it at once.
    #[test]
    fn a_run_that_ends_between_turns_takes_no_rest_in() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let call = ended_by_a_call(&body, asked_in(ThreadId::default()));
        let TakenIn::Batch(taken) = *call else { unreachable!() };
        assert!(matches!(agent_channel.take_asked(taken, &BTreeSet::new()), Taking::Command(_)));
        for (signal, held) in [(Signal::Stop, true), (Signal::End, false)] {
            let mut agent_channel = stored(&agent_channel);
            let control = control_of(&agent_channel);
            let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
            machine.start(&[]);
            signalled(&mut machine, &control, signal);
            let mut moves = Vec::new();
            while !moves.contains(&"exit".to_string()) && moves.len() < 10 {
                let moved = kinds(&machine.advance());
                assert!(!moved.contains(&"take in".to_string()), "{held}: {moves:?} {moved:?}");
                moves.extend(moved);
            }
            assert!(moves.contains(&"exit".to_string()), "{held}: the run ends: {moves:?}");
            assert!(moves.contains(&"store".to_string()), "{held}: {moves:?}");
            assert_eq!(!machine.agent_channel().state().batch.is_empty(), held, "{moves:?}");
        }
    }

    /// The moves of `machine` until its run ends, none of which may take in or start a step.
    fn until_it_ends(machine: &mut AgentMachine<'_>) -> Vec<String> {
        let moves: Vec<String> = moved_until_it_ends(machine).iter().flat_map(kinds).collect();
        let started = ["take in", "prepare", "make the call"];
        assert!(!moves.iter().any(|kind| started.contains(&kind.as_str())), "{moves:?}");
        moves
    }

    /// What `machine` moves until its run ends, at most 20 moves.
    fn moved_until_it_ends(machine: &mut AgentMachine<'_>) -> Vec<Moved> {
        let mut moves = Vec::new();
        while !moves.last().is_some_and(|moved: &Moved| matches!(moved.next, Next::Exit)) {
            assert!(
                moves.len() < 20,
                "the run ends: {:?}",
                moves.iter().map(kinds).collect::<Vec<_>>()
            );
            moves.push(machine.advance());
        }
        moves
    }

    /// Issue 645 (question 48): a batch taken in after a stop landed - in the moment between the
    /// shell's receiving it and its taking the signal - is handed out to nothing: what it asked is
    /// held and stored, and the next run answers it once; a person's request in it begins its turn
    /// without making the call, given up at once by the stopping run as a call cut off, which
    /// tells the person why - nothing of it is stored for the next run.
    #[test]
    fn a_batch_taken_in_as_the_run_stops_is_handed_out_by_the_next() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let line = ThreadId::default();
        for with_a_call in [false, true] {
            let mut agent_channel = AgentChannel::default();
            let control = control_of(&agent_channel);
            let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
            machine.start(&[]);
            signalled(&mut machine, &control, Signal::Stop);
            let taken = match with_a_call {
                true => ended_by_a_call(&body, asked_in(line)),
                false => Box::new(TakenIn::Batch(BatchTaken {
                    asked: asked_in(line),
                    ..BatchTaken::default()
                })),
            };
            let mut moves = kinds(&machine.take(Input::TakenIn(taken)));
            assert!(!moves.contains(&"prepare".to_string()), "{with_a_call}: {moves:?}");
            assert!(!moves.contains(&"make the call".to_string()), "{with_a_call}: {moves:?}");
            let given_up = moves.iter().any(|kind| kind.contains("TurnGivenUp"));
            assert_eq!(given_up, with_a_call, "the call given up in the same move: {moves:?}");
            moves.extend(until_it_ends(&mut machine));
            assert!(moves.contains(&"store".to_string()), "{with_a_call}: {moves:?}");
            let given_up = moves.iter().filter(|kind| kind.contains("TurnGivenUp")).count();
            assert_eq!(given_up, usize::from(with_a_call), "and once: {moves:?}");
            drop(machine);

            let mut agent_channel = stored(&agent_channel);
            assert!(!agent_channel.state().batch.is_empty(), "{with_a_call}: held as stored");
            let held = serde_json::to_value(&agent_channel.state().batch).unwrap().to_string();
            assert!(!held.contains("CommandRequested"), "never the call: {held}");
            assert!(
                agent_channel.state().turn(line).is_none(),
                "{with_a_call}: no turn of the call stored"
            );
            let control = control_of(&agent_channel);
            let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
            machine.start(&[]);
            let mut moves: Vec<String> = Vec::new();
            let mut moved = kinds(&machine.advance());
            while !moved.contains(&"take in".to_string()) {
                assert!(!moved.contains(&"wait".to_string()), "{with_a_call}: {moved:?}");
                moves.extend(moved);
                moved = kinds(&machine.advance());
            }
            let given_up = moves.iter().any(|kind| kind.contains("TurnGivenUp"));
            assert!(!given_up, "{with_a_call}: nothing left to give up: {moves:?}");
            let moved = machine.take(Input::TakenIn(Box::default()));
            assert_eq!(kinds(&moved), ["tell []", "prepare"], "{with_a_call}: answered");
            assert!(machine.agent_channel().state().batch.is_empty(), "{with_a_call}: once");
        }
    }

    /// Issue 645 (question 48): a batch taken in after the agent was told to leave is handed out
    /// to nothing: what it asked is let go with what is held, and a person's request in it begins
    /// its turn without making the call, given up at once as every turn of a leave is (`Left`) -
    /// which tells the person why, and is not answered again -, nothing told of a call under way.
    #[test]
    fn a_batch_taken_in_as_the_agent_leaves_is_let_go() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let line = ThreadId::default();
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        signalled(&mut machine, &control, Signal::End);
        let moved = machine.take(Input::TakenIn(ended_by_a_call(&body, asked_in(line))));
        let given_up = |moved: &Moved| -> Vec<GivenUpReason> {
            moved
                .told
                .events()
                .filter_map(|event| match event {
                    ActorEvent::TurnGivenUp { reason, .. } => Some(reason.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(given_up(&moved), [GivenUpReason::Left], "at once, as every turn of a leave");
        let under_way = moved
            .told
            .events()
            .any(|event| matches!(event, ActorEvent::StateChanged(ActorState::ExecutingTools)));
        assert!(!under_way, "nothing told of a call never made: {:?}", kinds(&moved));
        assert!(!kinds(&moved).contains(&"make the call".to_string()), "{:?}", kinds(&moved));
        assert!(
            machine.agent_channel().state().turn(line).is_none(),
            "the call's turn gone in the same move"
        );
        let rest = moved_until_it_ends(&mut machine);
        assert!(rest.iter().all(|moved| given_up(moved).is_empty()), "given up once");
        assert!(!rest.iter().flat_map(kinds).any(|kind| kind == "make the call"));
        assert!(machine.agent_channel().state().batch.is_empty(), "stored asked nothing");
        assert!(machine.agent_channel().state().turn(line).is_none(), "nor the call's turn");
    }

    /// Issue 645: a request of a call by someone who is no person, taken in as the run stops, is
    /// refused by the body, and the run ends without taking in again, what the batch asked held
    /// and stored for the next run.
    #[test]
    fn a_call_refused_as_the_run_stops_ends_the_run() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let line = ThreadId::default();
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        signalled(&mut machine, &control, Signal::Stop);
        let agent = ActorId::Agent(AgentId::new());
        let taken = ended_by_a_call_of(&body, asked_in(line), agent);
        let moved = kinds(&machine.take(Input::TakenIn(taken)));
        assert!(!moved.iter().any(|kind| kind == "take in" || kind.contains("TurnGivenUp")));
        until_it_ends(&mut machine);
        drop(machine);
        let agent_channel = stored(&agent_channel);
        assert!(!agent_channel.state().batch.is_empty(), "what it asked held as stored");
        assert!(agent_channel.state().turn(line).is_none(), "no turn begun");
    }

    /// Issue 667: a stop breaks off the step that runs, and nothing between a turn's steps.
    #[test]
    fn a_stop_breaks_off_nothing_between_a_turns_steps() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert!(moved.abort.is_empty(), "between the turn's steps: nothing to break off");
    }

    #[test]
    fn a_stop_ends_the_run_with_the_turn_kept_where_it_stands() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.take(Input::HeardDuringTurn(false));
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(
            moved.abort,
            [(StepId::Turn, Interruption::Stopped)],
            "told apart from a cancel"
        );
        machine.step_ended(StepId::Turn, StepEnd::Interrupted);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []", "exit"]);
        assert_eq!(machine.standing(), ActorState::Planning, "to be resumed there");
        assert!(
            machine.agent_channel().state().turn(ThreadId::default()).is_some(),
            "nothing given up"
        );
    }

    /// Issue 667: a turn that waits, its end decided by a cancel, is taken up between turns and
    /// ended by the next move, as every turn whose end is decided - nothing told before it ended.
    #[test]
    fn a_turn_that_waits_cancelled_is_taken_up_and_ended_by_the_next_move() {
        let (body, mut agent_channel) = under_way(ActorState::WaitingForUser);
        let line = ThreadId::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(machine.waiting_threads(), BTreeSet::from([line]));
        let decided = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(kinds(&decided), ["store", "tell []"], "its end decided and stored");
        assert_eq!(kinds(&machine.advance()), ["store", "tell []"], "taken up, nothing told");
        assert_eq!(machine.under_way().and_then(|turn| turn.ending), Some(Ending::Cancelled));
        let moved = machine.advance();
        let told = kinds(&moved).pop().unwrap();
        assert!(told.ends_with("\"TurnFinished\", \"StateChanged\"]"), "ended next: {told}");
        assert_eq!(machine.standing(), ActorState::Idle);
    }

    /// Issue 667: asleep, an agent takes up a turn that waits only to end it, its end decided -
    /// and stays asleep meanwhile, as published and told, so that a wakeup still reaches it.
    #[test]
    fn a_sleeping_agent_ends_a_turn_that_waits_cancelled_asleep() {
        let (body, mut agent_channel) = under_way(ActorState::WaitingForUser);
        agent_channel.sleep();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(kinds(&machine.advance()), ["store", "tell []"], "taken up, nothing told");
        assert!(machine.under_way().is_some(), "the agent works on it");
        assert_eq!(control.standing(), ActorState::Sleeping, "and stays asleep");
        let told = kinds(&machine.advance()).pop().unwrap();
        assert!(told.ends_with("\"TurnFinished\"]"), "ended, still asleep as told: {told}");
        assert!(machine.under_way().is_none());
        assert_eq!(control.standing(), ActorState::Sleeping);
    }

    /// Issue 602: a turn whose step comes to wait for a person waits, and the agent goes on
    /// between turns, waiting for a person as a whole; the turn is still under way, and stored
    /// waiting, it waits as the agent resumes.
    #[test]
    fn a_turn_that_comes_to_wait_for_a_person_waits_and_the_agent_goes_on_between_turns() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let line = ThreadId::default();
        let turn = agent_channel.state().turn(line).unwrap().work.turn_id;
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        let call = ToolCall::new(Some("a".to_string()), "a", serde_json::Value::Null);
        let message = Message { tool_calls: vec![call.clone()], ..answer("calls") };
        let admitted = vec![ToolCallState::pending(call, Approval::default(), None)];
        let answered = StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() };
        machine.step_ended(StepId::Turn, answered);
        assert_eq!(machine.standing(), ActorState::WaitingForUser, "its call waits");
        assert_eq!(kinds(&machine.advance()), ["store", "tell []"], "it waits, nothing to tell");
        assert!(machine.under_way().is_none(), "the agent works on it no longer");
        assert_eq!(machine.waiting_threads(), BTreeSet::from([line]));
        assert_eq!(control.turn_under_way(line), Some(turn), "still under way");
        assert_eq!(control.answering_in(), None, "answering nowhere");
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "it waits between turns");
        drop(machine);

        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(machine.standing(), ActorState::WaitingForUser, "resumed waiting");
        assert_eq!(kinds(&machine.take(Input::Closed)), ["store", "tell []", "exit"]);
    }

    /// Issue 602: an agent that went to sleep after a turn resumes asleep, as it stood - not as any
    /// thread's part says -, and takes up no turn that goes on before it is woken.
    #[test]
    fn asleep_it_resumes_asleep_and_takes_no_turn_up_before_it_is_woken() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        agent_channel.sleep();
        let control = control_of(&agent_channel);
        assert_eq!(control.standing(), ActorState::Sleeping, "asleep again");
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "the turn waits");
        machine.on_signal(Signal::Wakeup);
        assert_eq!(kinds(&machine.advance()), ["store", "tell [\"StateChanged\"]"], "taken up");
        assert_eq!(machine.standing(), ActorState::Planning);
    }

    /// Issue 645: a person's call whose first step was cut off - by a stop, or a restart - before
    /// it brought the call is given up as the agent resumes, also asleep: it asks no model, and
    /// the call is not made again.
    #[test]
    fn a_persons_call_cut_off_before_it_was_made_is_given_up_as_it_resumes() {
        for asleep in [false, true] {
            let (body, mut agent_channel) = under_way(ActorState::Planning);
            let turn = agent_channel.turn_mut(ThreadId::default()).expect("begun");
            turn.course = Course::call();
            assert_eq!(turn.standing(), ActorState::ExecutingTools, "it is being made");
            if asleep {
                agent_channel.sleep();
            }
            let control = control_of(&agent_channel);
            let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
            machine.start(&[]);
            let moved = kinds(&machine.advance());
            assert!(moved.iter().any(|kind| kind.contains("TurnGivenUp")), "{asleep}: {moved:?}");
            assert!(!moved.iter().any(|kind| kind == "hear"), "{asleep}: no model asked");
            assert!(machine.agent_channel().state().turns().next().is_none(), "{asleep}: given up");
            assert_eq!(machine.agent_channel().state().asleep, asleep, "it sleeps on as it slept");
        }
    }

    /// Issue 645: asleep, an agent takes up a person's call that goes on, also where a model's
    /// turn that goes on too stands in a thread before it - that one waits until it is woken.
    #[test]
    fn asleep_it_takes_up_a_persons_call_past_a_models_turn_that_goes_on() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let there = ThreadId::new();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        agent_channel.begin_turn(there, work);
        let models = there.min(ThreadId::default());
        let persons = there.max(ThreadId::default());
        let call = |made: ToolCallState| {
            let mut course = Course::call();
            course.enter_tools(MessageId::new(), vec![made]);
            course
        };
        agent_channel.turn_mut(models).unwrap().course = in_tools(vec![make_ready_call("run")]);
        agent_channel.turn_mut(persons).unwrap().course = call(make_waiting_call("ask"));
        agent_channel.sleep();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "the call waits, asleep");
        machine.agent_channel().turn_mut(persons).unwrap().course = call(make_ready_call("ask"));
        machine.advance();
        let taken = machine.under_way().map(|turn| turn.work.turn_id);
        assert_eq!(taken, control.turn_under_way(persons), "the person's call is taken up");
        assert_eq!(control.standing(), ActorState::Sleeping, "and the agent sleeps on");
    }

    /// A turn whose answer is done and that a turn-end tool asked to land asleep has the agent
    /// asleep, kept in its state (issue 667).
    #[test]
    fn a_turn_that_lands_asleep_has_the_agent_asleep() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        agent_channel
            .turn_mut(ThreadId::default())
            .unwrap()
            .end_as(Ending::Done { then: Landing::Asleep });
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        machine.advance();
        assert_eq!(machine.standing(), ActorState::Sleeping);
        assert!(machine.agent_channel().state().asleep, "kept in its state, stored with it");
    }

    /// Its first move tells where it stands, as a whole (issue 602) - after the turns of the
    /// threads whose membership ended were given up (issue 659).
    #[test]
    fn its_first_move_tells_where_it_stands_after_what_it_gave_up() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let mut agent_channel = AgentChannel::default();
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        assert_eq!(kinds(&machine.start(&[])), ["tell [\"StateChanged\"]"]);

        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        let moved = machine.start(&[(ThreadId::default(), None)]);
        assert_eq!(kinds(&moved), ["store", "tell [\"TurnGivenUp\", \"StateChanged\"]"]);
        assert_eq!(machine.standing(), ActorState::Idle, "the turn it went on with given up");
    }

    /// An agent that leaves its channel asleep is stored awake, and tells so: a participant that
    /// joins again opens where it stood, awake.
    #[test]
    fn a_sleeping_agent_that_leaves_is_stored_awake() {
        let body = AgentBody::detached(detached_actor_runtime(AgentId::new()));
        let asleep = AgentChannelState { asleep: true, ..AgentChannelState::default() };
        let mut agent_channel = AgentChannel::new(asleep);
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        signalled(&mut machine, &control, Signal::End);
        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell [\"StateChanged\"]", "exit"]);
        assert!(!machine.agent_channel().state().asleep);
    }

    /// Issue 602: of two turns stored that go on by themselves, the agent goes on with one; the
    /// other waits - what happens in its thread waits with it -, and is taken up once the first
    /// ended.
    #[test]
    fn of_two_turns_that_go_on_one_runs_and_the_other_waits_for_it() {
        let (body, mut agent_channel) = under_way(ActorState::Planning);
        let there = ThreadId::new();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        agent_channel.begin_turn(there, work);
        let first = agent_channel.resumes_in().expect("one goes on");
        let other = if first == there { ThreadId::default() } else { there };
        agent_channel.turn_mut(first).unwrap().end_as(Ending::Done { then: Landing::Awake });
        let control = control_of(&agent_channel);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut agent_channel);
        machine.start(&[]);
        assert_eq!(machine.waiting_threads(), BTreeSet::from([other]), "the other waits");
        assert!(control.turn_under_way(other).is_some(), "under way all the same");
        machine.advance();
        assert_eq!(machine.standing(), ActorState::WaitingForUser, "not taken up yet");
        machine.advance();
        assert_eq!(
            machine.under_way().map(|turn| turn.work.turn_id),
            control.turn_under_way(other)
        );
        assert_eq!(machine.standing(), ActorState::Planning, "taken up once the first ended");
        assert!(machine.waiting_threads().is_empty());
    }
}
