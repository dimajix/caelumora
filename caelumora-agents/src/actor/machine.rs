//! What an agent run here decides (issue 667): where it stands, and what comes next from there
//! and from what reaches it - a move at a time, none of which awaits anything.
//!
//! The machine works on the agent's state in its channel. A move changes the state, tells what it
//! did (`Telling`) and hands its shell what it leaves to do (`Moved`): what a turn staged, to be
//! committed, whether to store, what to tell - which the shell carries out in this order -, and
//! what comes next (`Next`) - the next move, a step (`Step`: of the turn under way, or a command),
//! taking in what was said while a turn worked or what the inbox holds already, or waiting for what
//! reaches the agent. What takes long or reaches out is the shell's: a step's end comes back to the
//! machine (`step_ended`), as what was taken in does (`take`).
//!
//! A step borrows nothing of the state: what it reads the move that starts it copies (`Step`). A
//! signal - a cancel, a retry, a stop, leaving, a wakeup, a call interrupted alone - is an input
//! decided on the state as it is (`on_signal`), and what it ends the next move carries out (issue
//! 152). After every move the machine publishes what it is (`AgentControl::publish`).
//!
//! Of its own it keeps what it works on, and how far its step is (`Doing`): where the agent stands
//! is derived from that and its state, never kept (`Doing::standing`), and told as it changes
//! (`ActorEvent::StateChanged`).
//! In this stage the shell runs one step at a time.

use super::agent_control::{AgentControl, Published, Signal};
use super::body::{retry_target, AgentBody};
use super::intake::TakenIn;
use crate::activity::{ActivityOutput, ActivityProvider};
use crate::command::AgentCommandOutput;
use crate::error::failure_message;
use crate::telling::Telling;
use crate::tool::Interruption;
use crate::turn::{
    CommittedTurn, ModelRequest, StagedCommit, TurnChanges, TurnSnapshot, TurnUnderWay,
    MAX_MODEL_CALLS,
};
use anyhow::{Context, Error, Result};
use caelumora_api::actor::Answering;
use caelumora_api::command::CommandResult;
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::envelope_span;
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope, RetryTarget};
use caelumora_domain::agent::AgentThreadState;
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
use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::sync::Arc;
use tracing::{debug, error, info, warn};

/// The text of what the model is told after what was said while it worked (issue 431), in the
/// prompt catalogue.
const HEARD_WHILE_WORKING: &str = "agents.heard_while_working";

/// What the shell took in for the machine while it waited, or before a model call.
pub(super) enum Input {
    /// A batch taken in between turns (`AgentBody::take_in`): the request to answer, the retries,
    /// what settles a turn that waits, and the command that ended it.
    TakenIn(Box<TakenIn>),
    /// Whether what was said in the turn's thread while it worked was taken in, before its next
    /// model call (issue 431).
    HeardDuringTurn(bool),
    /// The agent's input is closed: the run ends.
    Closed,
}

/// A step for the shell to run - of the turn under way, or a command -, with what it reads, copied
/// as it starts (issue 667): it borrows nothing of the agent's state.
pub(super) enum Step {
    /// Offer the new turn in `thread` the tools of its work and assemble its context
    /// (`StepEnd::Prepared`), from `state`, a copy of the agent's state with the turn begun.
    Prepare { thread: ThreadId, state: Box<AgentChannelState> },
    /// Ask the model with `request`, labelling what it produces and admitting its calls as `turn`
    /// is (`StepEnd::Answered`, `StepEnd::StreamEnded`).
    CallModel { request: ModelRequest, turn: Arc<TurnSnapshot> },
    /// Carry out the activity at `activity` among the agent's on the branch and the view of its
    /// turn in `thread` of `state`, a copy of the agent's state (`StepEnd::ActivityDone`).
    CarryOut { activity: usize, thread: ThreadId, state: Box<AgentChannelState> },
    /// Carry out the command `request` asks for (`AgentCommand::execute`), on its branch and the
    /// view of its turn in `state`, a copy of the agent's state (`StepEnd::CommandDone`).
    Command { request: Box<Envelope>, state: Box<AgentChannelState> },
    /// Run the call at `index` of the turn's tool step with the answers to its questions, reading
    /// `turn` as it stood when the call started.
    RunCall { index: usize, call: Box<ToolCall>, answers: Option<Answers>, turn: Arc<TurnSnapshot> },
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
    /// The command was carried out - or failed (`AgentCommand::execute`).
    CommandDone(CommandResult<AgentCommandOutput>),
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
    /// What comes after the move - while a step runs, nothing before its end.
    pub(super) next: Next,
    /// How the step that runs is to be broken off, if it is (`AgentMachine::on_signal`).
    pub(super) abort: Option<Interruption>,
}

/// What comes after a move: exactly one.
#[derive(Default)]
pub(super) enum Next {
    /// The next move from where the agent stands (`AgentMachine::advance`).
    #[default]
    Advance,
    /// A step of the turn under way, whose end the machine takes (`AgentMachine::step_ended`).
    Start(Step),
    /// Take in what was said in the thread of the turn while it worked (`Input::HeardDuringTurn`).
    Hear(ThreadId),
    /// Wait for what reaches the agent (`AgentMachine::take`).
    Wait,
    /// Take in what the inbox holds already between turns, without waiting: the rest of a batch a
    /// command ended (`Input::TakenIn`, empty if nothing waits).
    TakeIn,
    /// The run has ended.
    Exit,
}

/// A turn begun and being prepared (`Step::Prepare`): the request it answers, and what beginning
/// it told and whether it changed what is stored - held back until the turn is prepared, so that
/// a turn without its tools and context is never stored, and what is told follows what is stored
/// (issue 667).
#[derive(Debug)]
pub(super) struct Preparing {
    request: Envelope,
    telling: Telling,
    changed: bool,
}

/// How far an agent's run has come: it runs, or it is to end as a signal asked (issue 377).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Life {
    /// It runs.
    Running,
    /// Its channel stops: it ends, every turn kept where it stands, to be resumed.
    Stopping,
    /// It left its channel: it gives every turn up and ends.
    Leaving,
}

/// What an agent run here works on, and how far its step is (issue 667): nothing, a turn - from its
/// beginning to its end, or until it waits for a person -, or a command. Where the agent stands is
/// derived from it and the agent's state (`standing`), never kept.
#[derive(Debug)]
pub(super) enum Doing {
    /// Nothing: it is between turns, and its turns under way, if any, wait.
    Nothing,
    /// The turn under way in `thread`, at `at`.
    Turn { thread: ThreadId, at: TurnAt },
    /// The command a request asks for, carried out as a step from its beginning (issue 269).
    Command(Box<Envelope>),
}

/// How far the turn an agent works on is with its step.
#[derive(Debug)]
pub(super) enum TurnAt {
    /// Being prepared (`Step::Prepare`), what beginning it told and changed held back.
    Preparing(Box<Preparing>),
    /// A step of it runs, whose end the machine has not taken.
    Stepping,
    /// Between its steps: the next move goes on with it.
    Between,
}

impl Doing {
    /// What an agent whose state in its channel is `state` works on as it resumes: the turn it
    /// goes on with (`AgentChannelState::resumes_in`), between its steps, else nothing.
    pub(super) fn resuming(state: &AgentChannelState) -> Self {
        let between = |thread| Doing::Turn { thread, at: TurnAt::Between };
        state.resumes_in().map_or(Doing::Nothing, between)
    }

    /// The thread of the turn it works on.
    pub(super) fn thread(&self) -> Option<ThreadId> {
        match self {
            Doing::Turn { thread, .. } => Some(*thread),
            Doing::Nothing | Doing::Command(_) => None,
        }
    }

    /// Whether a step of what it works on runs - preparing a turn included, a command always.
    fn stepping(&self) -> bool {
        match self {
            Doing::Turn { at, .. } => !matches!(at, TurnAt::Between),
            Doing::Command(_) => true,
            Doing::Nothing => false,
        }
    }

    /// Whether a step of the turn in `thread` runs.
    fn steps_in(&self, thread: ThreadId) -> bool {
        self.thread() == Some(thread) && self.stepping()
    }

    /// Whether the turn it works on is being prepared: neither stored nor told before it is.
    fn preparing(&self) -> bool {
        matches!(self, Doing::Turn { at: TurnAt::Preparing(_), .. })
    }

    /// A step it asked for starts: the turn it works on steps - one being prepared is that step.
    fn start_step(&mut self) {
        if let Doing::Turn { at: at @ TurnAt::Between, .. } = self {
            *at = TurnAt::Stepping;
        }
    }

    /// The step it ran ended: the turn it works on is between its steps again; what preparing it
    /// held back, if it was being prepared.
    fn end_step(&mut self) -> Option<Preparing> {
        let Doing::Turn { at, .. } = self else { return None };
        match mem::replace(at, TurnAt::Between) {
            TurnAt::Preparing(preparing) => Some(*preparing),
            TurnAt::Stepping | TurnAt::Between => None,
        }
    }

    /// Where the agent stands as a whole, its state in its channel `state`: asleep, whatever it
    /// works on - a command carried out asleep (issue 299), or a turn that waited ended asleep, the
    /// only turn it takes up asleep (issue 667) -, else at the step of the turn it works on
    /// (`TurnState::standing`), carrying out a command, waiting for a person while a turn of it
    /// waits (issue 602), or idle.
    pub(super) fn standing(&self, state: &AgentChannelState) -> ActorState {
        match self {
            _ if state.asleep => ActorState::Sleeping,
            Doing::Turn { thread, .. } => {
                state.turn(*thread).map_or(ActorState::Idle, TurnState::standing)
            }
            Doing::Command(_) => ActorState::CarryingOutCommand,
            Doing::Nothing if !self.waiting(state).is_empty() => ActorState::WaitingForUser,
            Doing::Nothing => ActorState::Idle,
        }
    }

    /// The threads of the turns that wait (issue 602), its state in its channel `state`: every
    /// answering turn under way but the one it works on - one that waits for a person, and one
    /// that goes on by itself and is not taken up yet.
    pub(super) fn waiting(&self, state: &AgentChannelState) -> BTreeSet<ThreadId> {
        let is_answer = |turn: &TurnState| turn.course().is_some();
        let waits = |(thread, part): (&ThreadId, &AgentThreadState)| {
            let waits = Some(*thread) != self.thread() && part.turn.as_ref().is_some_and(is_answer);
            waits.then_some(*thread)
        };
        state.threads.iter().filter_map(waits).collect()
    }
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
    state: &'a mut AgentChannelState,
    /// How far its run has come.
    life: Life,
    /// What it works on.
    doing: Doing,
    /// Where it last told it stands (`ActorEvent::StateChanged`, issue 243), as long as it
    /// published it standing nowhere else since (`AgentControl::publish`): `None` before its first
    /// move, and once it was published standing elsewhere while that was held back - which a
    /// reader of `Actor::state` may have seen, and the next telling corrects.
    told: Option<ActorState>,
    /// The turn given up in a thread because its answer was asked for again (issues 235, 602),
    /// until a turn begins there: the request that is on its way finds it so.
    given_up_for: BTreeMap<ThreadId, TurnId>,
    /// The rest of a batch taken in that a command ended - the request to respond and the requests
    /// to answer again that came before it -, taken in with what follows once it is carried out
    /// (`TakenIn::then`, issue 269).
    batch: Option<TakenIn>,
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
    /// The machine of the agent of `body`, with its `activities`, over its `state`, publishing to
    /// `control` - working on the turn it goes on with, if any (`Doing::resuming`).
    pub(super) fn new(
        body: &'a AgentBody,
        activities: &'a [ComponentImpl<dyn ActivityProvider>],
        control: &'a AgentControl,
        state: &'a mut AgentChannelState,
    ) -> Self {
        let doing = Doing::resuming(state);
        Self {
            body,
            activities,
            control,
            state,
            life: Life::Running,
            doing,
            told: None,
            given_up_for: BTreeMap::new(),
            batch: None,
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

    /// Where the agent stands as a whole (`Doing::standing`).
    pub(super) fn standing(&self) -> ActorState {
        self.doing.standing(self.state)
    }

    /// The working state of the turn it works on, if any.
    pub(super) fn under_way(&self) -> Option<&TurnState> {
        self.state.turn(self.doing.thread()?)
    }

    /// The threads of its turns that wait (`Doing::waiting`): what happens there waits too, and
    /// what settles one is taken alone (`AgentBody::take_in`).
    pub(super) fn waiting(&self) -> BTreeSet<ThreadId> {
        self.doing.waiting(self.state)
    }

    /// The first move, as the run starts: in each of `stale` - the threads whose membership ended
    /// or changed since what the agent stored there began (`AgentBody::stale_threads`, issue 659) -
    /// its turn, running or waiting, is given up as one it left, and its part renewed
    /// (`AgentBody::renew`). Then whatever step they resume at, its turns whose end is not
    /// decided ask again for the approvals and answers they wait for (issues 172, 602): the
    /// approver holds them only in memory and starts empty after a restart. Whoever watches learns
    /// where it starts, as a whole (issue 602): its first move tells it - or, if the end of the
    /// turn it goes on with is decided, the move that ends it (`tell_standing`).
    pub(super) fn start(&mut self, stale: &[(ThreadId, Option<Position>)]) -> Moved {
        if !stale.is_empty() {
            for (thread, _) in stale {
                self.give_up_in(*thread, GivenUpReason::Left);
            }
            self.body.renew(self.state, stale);
            self.changed = true;
        }
        if self.under_way().is_some() {
            info!("AgentActor {} resumes a turn in state {:?}", self.body.id(), self.standing());
        }
        let resumed: Vec<ThreadId> = self
            .state
            .threads
            .iter()
            .filter(|(_, part)| part.turn.as_ref().is_some_and(|turn| turn.ending().is_none()))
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

    /// One move from where the agent stands. What a signal decided is carried out here, by the
    /// next move once no step runs (issue 152): told to leave, the actor is leaving the channel -
    /// a turn under way is not resumed later, so every turn is given up rather than stored to be
    /// resumed (issues 75, 145), and the channel told, its farewell, which the channel takes until
    /// its task has ended (issue 262); told to stop, it ends with every turn stored where it
    /// stands, resumed when the channel runs again (issue 377); a turn whose end a cancel or a
    /// retry decided is ended, whatever step it stands at - as is one whose answer is done.
    pub(super) fn advance(&mut self) -> Moved {
        // The rest of a batch a command ended is taken in first, also before the run ends: it was
        // taken from the inbox, and where the agent stands in its history is past it.
        if self.batch.is_some() {
            return self.moved(Next::TakeIn);
        }
        match self.life {
            // Gone, it sleeps no more: a participant that joins again opens awake.
            Life::Leaving => {
                self.give_up_every_turn();
                self.state.asleep = false;
                self.changed = true;
                self.ended = true;
                return self.moved(Next::Advance);
            }
            Life::Stopping => {
                self.changed = true;
                self.ended = true;
                return self.moved(Next::Advance);
            }
            Life::Running => {}
        }
        // Between turns - and after a command. A turn that waits whose end a signal decided, or
        // one that goes on, comes first (issue 602).
        let Some(thread) = self.doing.thread() else {
            return match self.take_up_waiting() {
                true => self.handled(),
                false => self.moved(Next::Wait),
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
                // turn answered too, and it is dropped (issue 567).
                Ending::Done { .. } => {
                    let initiator = self.under_way().map(|t| t.work.event_context.initiator_id);
                    self.or_failed(|machine| machine.end_turn(false));
                    self.answered_by = initiator.map(|initiator| (thread, initiator));
                }
            }
            return self.handled();
        }
        match self.standing() {
            // A turn that waits for a person waits, stored at that step, and the agent goes on
            // between turns (issue 602): what settles it is taken in there.
            ActorState::WaitingForUser => {
                self.doing = Doing::Nothing;
                self.handled()
            }
            ActorState::Planning => self.plan(thread),
            ActorState::Busy => self.busy(thread),
            ActorState::ExecutingTools => self.next_call(),
            // No turn there any more: nothing to work on.
            ActorState::Idle | ActorState::Sleeping | ActorState::CarryingOutCommand => {
                self.doing = Doing::Nothing;
                self.handled()
            }
        }
    }

    /// Takes `input`, taken in by the shell.
    pub(super) fn take(&mut self, input: Input) -> Moved {
        match input {
            Input::Closed => {
                self.ended = true;
                self.handled()
            }
            Input::TakenIn(taken) => self.taken_in(*taken),
            Input::HeardDuringTurn(heard) => self.heard_during_turn(heard),
        }
    }

    /// Takes the end of the step it asked for last.
    pub(super) fn step_ended(&mut self, end: StepEnd) -> Moved {
        // What beginning a turn held back comes with the end of its preparing, however it ended.
        let answered = self.doing.end_step().map(|Preparing { request, telling, changed }| {
            self.telling = telling;
            self.changed |= changed;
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
            // A stream that ended without a complete message ends the answer as well.
            StepEnd::StreamEnded { seen } => self.or_failed(|machine| {
                let mut turn =
                    machine.body.turn_under_way(machine.state, machine.doing.thread())?;
                turn.see(&seen);
                turn.end_as(Ending::Done { then: Landing::Awake });
                Ok(())
            }),
            StepEnd::CommandDone(carried_out) => return self.command_done(carried_out),
            StepEnd::ActivityDone { activity, output } => {
                self.or_failed(|machine| machine.activity_done(activity, output));
            }
            // The calls of a step are one handling of it: the next move goes on with them.
            StepEnd::CallDone { index, result, changes } => {
                self.or_failed(|machine| {
                    let mut turn =
                        machine.body.turn_under_way(machine.state, machine.doing.thread())?;
                    turn.take_call(&result, changes);
                    turn.tool_calls().record(index, result);
                    Ok(())
                });
            }
        }
        self.handled()
    }

    /// What the move leaves its shell to do: what it committed, whether to store, what it told -
    /// then what the agent recorded meanwhile (`AgentBody::tell_recorded`), then where it stands
    /// if that changed (`tell_standing`) -, what the turn it ended answered, and `next` - or the
    /// run's end. While a turn is prepared, where the agent stands is not told and nothing is
    /// stored; while a command is carried out, nothing is stored (issue 269). It publishes what the
    /// agent is (`AgentControl::publish`).
    fn moved(&mut self, next: Next) -> Moved {
        // What the agent recorded meanwhile - in the move, or as the shell took in - after what the
        // move did.
        self.body.tell_recorded(self.state, &mut self.telling);
        let next = if self.ended { Next::Exit } else { next };
        // A turn being prepared is neither stored nor told before it is, nor where the agent
        // stands with it; a command turn is never stored under way (issue 269). What a signal
        // changes meanwhile is stored with the step's end.
        let preparing = self.doing.preparing();
        let held_back = preparing || matches!(self.doing, Doing::Command(_));
        if !preparing {
            self.tell_standing();
        }
        let store = !held_back && mem::take(&mut self.changed);
        if matches!(next, Next::Start(_)) {
            self.doing.start_step();
        }
        if self.told != Some(self.standing()) {
            self.told = None;
        }
        self.control.publish(Published::of(&self.doing, self.state));
        Moved {
            committed: mem::take(&mut self.committed),
            store,
            told: mem::take(&mut self.telling),
            drop_answered: self.answered_by.take(),
            next,
            abort: None,
        }
    }

    /// Tells where the agent stands (`ActorEvent::StateChanged`, issue 243), if it moved since it
    /// last told it, or was published standing elsewhere since (`told`) - in its own context, in
    /// the thread of the turn it works on (`AgentBody::standing_in`). Not while the end of that
    /// turn is decided: its end is no step of its own, and the next move ends it and tells where
    /// the agent stands then (issue 667).
    fn tell_standing(&mut self) {
        if self.ending().is_some() {
            return;
        }
        let standing = self.standing();
        if self.told == Some(standing) {
            return;
        }
        self.told = Some(standing);
        let in_turn = self.doing.thread().filter(|_| standing.in_turn());
        let (own, changed) = self.body.standing_in(standing, in_turn);
        self.telling.tell(&own, changed);
    }

    /// How the turn it works on ends, if that is decided.
    fn ending(&self) -> Option<Ending> {
        self.under_way().and_then(TurnState::ending)
    }

    /// The threads of its turns under way: the one it works on, then those that wait.
    fn threads_under_way(&self) -> Vec<ThreadId> {
        self.doing.thread().into_iter().chain(self.waiting()).collect()
    }

    /// Takes `signal`, left by a method of its actor (issue 152), decided on its state as it is: a
    /// cancel or a retry decides how a turn under way ends - the first decision stands, a retry
    /// giving it up (`Ending::Retried`) -, carried out by the next move that comes to it once no
    /// step of it runs; a call of the turn under way is interrupted alone, the one that runs broken
    /// off, one still to run answered at once without running (issue 276); a stop or leaving ends
    /// the run (issue 377); a wakeup ends a sleep. A step it ends is broken off (`Moved::abort`).
    pub(super) fn on_signal(&mut self, signal: Signal) -> Moved {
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
                let threads = self.threads_under_way();
                let state = &*self.state;
                let of_turn = |thread: &ThreadId| {
                    state.turn(*thread).is_some_and(|of| of.work.turn_id == turn)
                };
                let thread = threads.into_iter().find(of_turn);
                let decided = thread.filter(|thread| self.decide(*thread, Ending::Retried));
                decided
                    .filter(|thread| self.doing.steps_in(*thread))
                    .map(|_| Interruption::TurnEnded)
            }
            Signal::InterruptCall { turn, call, by } => self.interrupt_call(turn, &call, by),
            Signal::Stop => {
                self.life = self.life.max(Life::Stopping);
                self.doing.stepping().then_some(Interruption::Stopped)
            }
            Signal::End => {
                self.life = Life::Leaving;
                self.doing.stepping().then_some(Interruption::TurnEnded)
            }
            Signal::Wakeup => {
                self.changed |= mem::take(&mut self.state.asleep);
                None
            }
        };
        // While a step runs, nothing goes on before its end: the shell waits for it.
        let mut moved = self.moved(Next::Advance);
        moved.abort = abort;
        moved
    }

    /// Decides that the turn in `thread` ends as `ending` says, unless its end is decided already
    /// (`TurnState::end_as`); whether it decided.
    fn decide(&mut self, thread: ThreadId, ending: Ending) -> bool {
        let Some(mut turn) = self.body.turn(self.state, thread) else { return false };
        let decided = turn.end_as(ending);
        self.changed |= decided;
        decided
    }

    /// Interrupts the call `call` of the turn `turn` alone, for `by`, if `turn` is under way and
    /// its end is not decided (issue 276): the call that runs is broken off - what it is to be
    /// broken off by is returned -, one still to run - also behind one that waits for a person -
    /// is answered at once as not executed.
    fn interrupt_call(&mut self, turn: TurnId, call: &str, by: String) -> Option<Interruption> {
        let state = &*self.state;
        let of_turn =
            |thread: &ThreadId| state.turn(*thread).is_some_and(|of| of.work.turn_id == turn);
        let thread = self.threads_under_way().into_iter().find(of_turn)?;
        let runs_there = self.doing.steps_in(thread);
        let mut under_way = self.body.turn(self.state, thread)?;
        if under_way.ending().is_some() {
            return None;
        }
        let (index, runs) = under_way.tool_calls().interruptible(call)?;
        if runs {
            return runs_there.then_some(Interruption::ByUser(by));
        }
        under_way.tool_calls().skip(index, &by);
        self.changed = true;
        None
    }

    /// The acts that follow a handling: the agent is stored - what a crash leaves is the step that
    /// comes next, not the one that is done: resuming it neither repeats a model call whose answer
    /// is already in the turn nor asks the model before a tool result is in (issue 85). What a
    /// signal decided meanwhile the next move carries out (`advance`).
    fn handled(&mut self) -> Moved {
        self.changed = true;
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
    /// whose end is decided (`advance`), or else, awake, one that goes on by itself - settled
    /// meanwhile, or resumed after a restart (`AgentThreadState::has_work_under_way`) -, which it
    /// works on again at the step it stands at. Whether it took one up.
    fn take_up_waiting(&mut self) -> bool {
        let waiting = self.waiting();
        let state = &*self.state;
        let goes_on = |thread: &&ThreadId| {
            state.thread(**thread).is_some_and(|part| part.has_work_under_way())
        };
        let decided = |thread: &&ThreadId| {
            state.turn(**thread).and_then(TurnState::ending).is_some_and(Ending::is_cut_short)
        };
        let asked = waiting.iter().find(decided).copied();
        let going_on = || waiting.iter().find(goes_on).copied().filter(|_| !state.asleep);
        let Some(thread) = asked.or_else(going_on) else { return false };
        self.doing = Doing::Turn { thread, at: TurnAt::Between };
        true
    }

    /// Takes in a batch taken in between turns (`AgentBody::take_in`, issue 222): what others said
    /// was perceived already - no turn, nothing asked of the policy (issues 85, 90). What settles
    /// a turn that waits is recorded (`settle_waiting`). Else at most one turn begins, unless the
    /// agent sleeps, where only `wakeup()` ends the sleep. The channel woke the agent for the
    /// requests to answer again (issues 234, 235): one of them is judged (`retry`) - the one of
    /// the turn `given_up_for` it, whose answer is gone already, else the last - and the others
    /// are refused as asked again. A retry accepted and a request to respond in the same batch are
    /// one turn, answering the conversation as it stands, in the context of the request; a retry
    /// alone begins one in its own - stored, and told, with what preparing it brings. A command
    /// in the batch is carried out where it came (issue 269): what came before it is held back,
    /// and taken in with what follows it once it is carried out (`batch`).
    fn taken_in(&mut self, taken: TakenIn) -> Moved {
        if let Some(settling) = taken.settled {
            // A failure is the waiting turn's, not the agent's: it waits on.
            self.settle_waiting(&settling);
            return self.handled();
        }
        let mut taken = match self.batch.take() {
            Some(held) => held.then(taken),
            None => taken,
        };
        if let Some(command) = taken.command.take() {
            self.batch = Some(taken);
            return self.begin_command(command);
        }
        let (request, mut retries) = (taken.request, taken.retries);
        // Read once taken in, not before waiting: the channel wakes an agent before it delivers
        // the message that asks it, and the request comes in the same batch.
        let request = request.filter(|_| !self.state.asleep);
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
            return self.handled();
        };
        let thread = self.begin_answer(&answered);
        // Neither stored nor told before it is prepared: a turn without its tools and context is
        // not to be resumed, and what is told follows what is stored.
        let telling = mem::take(&mut self.telling);
        let changed = mem::take(&mut self.changed);
        let preparing = Preparing { request: answered, telling, changed };
        self.doing = Doing::Turn { thread, at: TurnAt::Preparing(Box::new(preparing)) };
        let prepare = Step::Prepare { thread, state: Box::new(self.state.clone()) };
        self.moved(Next::Start(prepare))
    }

    /// Begins carrying out the command `request` asks for (`AgentBody::begin_command`): an awake
    /// agent stands at `CarryingOutCommand` meanwhile, a sleeping one carries it out asleep (issue
    /// 299) - and the batch goes on once it is carried out. A command turn is never stored under
    /// way. One not carried out is answered so, and the batch goes on at once.
    fn begin_command(&mut self, request: Envelope) -> Moved {
        if !self.body.begin_command(self.state, &request, &mut self.telling) {
            return self.moved(Next::TakeIn);
        }
        let request = Box::new(request);
        self.doing = Doing::Command(request.clone());
        let state = Box::new(self.state.clone());
        self.moved(Next::Start(Step::Command { request, state }))
    }

    /// The command carried out (`carried_out`): its turn ended (`AgentBody::end_command`) -
    /// committed, stored, then answered -, the agent where it stood before, and the batch it came
    /// in goes on.
    fn command_done(&mut self, carried_out: CommandResult<AgentCommandOutput>) -> Moved {
        if let Doing::Command(request) = mem::replace(&mut self.doing, Doing::Nothing) {
            let (state, telling) = (&mut *self.state, &mut self.telling);
            let staged = self.body.end_command(state, &request, carried_out, telling);
            self.committed.extend(staged);
            self.changed = true;
        }
        self.moved(Next::TakeIn)
    }

    /// Records what `envelope`, taken between turns, settles of the turn that waits in its thread
    /// (issue 602) - a decision on an approval, or the answers to questions, or that they were
    /// declined (issue 165) - or that someone left there, which leaves the questions nobody asked
    /// is left to answer unanswered (issue 482); who left the shell noted as it took it in. What
    /// the event leads to - questions an approved call now asks, the closing of questions
    /// answered, an approval withdrawn - is told; a call that may run now has the turn stand at
    /// `ExecutingTools` (`TurnState::standing`), to run it once it is taken up
    /// (`take_up_waiting`). Answers that do not count - from someone not asked, to questions no
    /// longer open, not of the kind asked - are left out, logged without what they say, and the
    /// turn waits on.
    fn settle_waiting(&mut self, envelope: &Envelope) {
        let thread = envelope.context.thread_id;
        let id = self.body.id();
        let Some(mut turn) = self.body.turn(self.state, thread) else {
            warn!("Agent {} has no turn waiting in thread {} to settle", id, thread);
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
    /// (`Step::Prepare`). Returns its thread.
    fn begin_answer(&mut self, request: &Envelope) -> ThreadId {
        let body = self.body;
        let (_, work) = body.work_for(request);
        let thread = request.context.thread_id;
        let turn_id = self.state.begin_turn(thread, work.given_as(body.profile));
        // A turn begun - for a retry accepted asleep - has the agent awake (issue 235).
        self.state.asleep = false;
        debug!(
            "Starting generating messages for agent {} {} in turn {}",
            body.id(),
            body.scoped_name(),
            turn_id
        );
        if let Some(turn) = body.turn(self.state, thread) {
            turn.tell(ActorEvent::ResponseStarted { turn_id }, &mut self.telling);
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
        let prepared = self.body.turn_under_way(self.state, self.doing.thread()).map(|mut turn| {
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
        match self.body.turn_under_way(self.state, Some(thread)).map(|turn| turn.may_call_model()) {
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
    /// goes first (`Busy`); else the call is counted - and stored so - before it is made.
    fn heard_during_turn(&mut self, heard: bool) -> Moved {
        let under_way = self.body.turn_under_way(self.state, self.doing.thread());
        let prepared = under_way.and_then(|mut turn| {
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
            Ok(None) => self.handled(),
            Ok(Some(call)) => self.moved(Next::Start(call)),
            Err(e) => {
                self.fail_turn(&e);
                self.handled()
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
    ) -> Result<()> {
        let mut turn = self.body.turn_under_way(self.state, self.doing.thread())?;
        let telling = &mut self.telling;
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
        if !calls {
            for event in turn.answered()? {
                turn.tell(event, telling);
            }
        }
        Ok(())
    }

    /// The activity due before the next model call (issue 284) - asked again as before the call;
    /// should none be due any more, the call is made -, told as it begins (`ActivityStarted`),
    /// then carried out, on the branch of `thread`.
    fn busy(&mut self, thread: ThreadId) -> Moved {
        let started = self.body.turn_under_way(self.state, Some(thread)).map(|mut turn| {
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
                self.moved(Next::Start(Step::CarryOut { activity, thread, state }))
            }
            Ok(None) => self.handled(),
            Err(e) => {
                self.fail_turn(&e);
                self.handled()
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
    fn activity_done(&mut self, activity: usize, output: ActivityOutput) -> Result<()> {
        let component = &self.activities[activity];
        let name = component.activity().to_string();
        let mut turn = self.body.turn_under_way(self.state, self.doing.thread())?;
        let said = turn
            .take_activity_output(&name, output)
            .with_context(|| format!("component '{}' failed at {}", component.id, name))?;
        turn.try_activity(&component.id);
        turn.call_model_next();
        let finished =
            ActorEvent::ActivityFinished { turn_id: turn.turn_id(), activity: name, output: said };
        turn.tell(finished, &mut self.telling);
        Ok(())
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
        let mut turn = match self.body.turn_under_way(self.state, self.doing.thread()) {
            Ok(turn) => turn,
            Err(e) => {
                self.fail_turn(&e);
                return self.handled();
            }
        };
        if let Some((index, call, answers)) = turn.tool_calls().to_run().into_iter().next() {
            turn.tool_calls().start(index);
            self.changed = true;
            let call = Box::new(call);
            let turn = Arc::new(turn.snapshot());
            return self.moved(Next::Start(Step::RunCall { index, call, answers, turn }));
        }
        let internal = turn.internal();
        let Some((tool_message, ToolStep { calls, after_step, .. })) =
            turn.tool_calls().collect(internal)
        else {
            // It waits for a person: so does the turn, and the agent goes on between turns.
            self.doing = Doing::Nothing;
            return self.handled();
        };
        turn.close_step(tool_message, after_step, &mut self.telling);
        match turn.collected(&calls) {
            Ok(events) => {
                for event in events {
                    turn.tell(event, &mut self.telling);
                }
            }
            Err(e) => self.fail_turn(&e.into()),
        }
        self.handled()
    }

    // --- A turn's end -------------------------------------------------------------------------

    /// Takes the turn it works on over and ends it - reflected on, or cancelled: nothing of it is
    /// reflected on -, and works on nothing then: it lands asleep once the turn's answer is done
    /// and a turn-end tool asked for it (`stop`, `bye`: `Ending::Done` landing asleep), else idle -
    /// a cancelled turn whatever was asked.
    ///
    /// What the turn staged for a system service - its notes, its memory - is committed by the
    /// kernel (`ActorRuntime::commit_staged`, issues 518, 607), which announces it, and the turn
    /// is stored, before what it said and its `TurnFinished` are told (issue 65): whoever reacts
    /// to it - another agent whose turn it starts, a user interface reloading notes - reads the
    /// state as the turn left it. The requests of the calls it abandoned are withdrawn (issue
    /// 148). The end is told even with no final messages - a plan cancelled before any step
    /// produced a visible answer still has to tell observers that generation stopped.
    fn end_turn(&mut self, cancelled: bool) -> Result<()> {
        let turn = self.body.turn_under_way(self.state, self.doing.thread())?;
        // Read before the turn is taken over, which ends it.
        let asleep = !cancelled && turn.ending() == Some(Ending::Done { then: Landing::Asleep });
        let turn_id = turn.turn_id();
        let CommittedTurn { final_messages, answering, abandoned_calls, staged } =
            turn.commit(cancelled, &mut self.telling);
        self.committed.push(staged);
        withdraw_requests(&answering, &abandoned_calls, &mut self.telling);
        let finished =
            ActorEvent::TurnFinished { turn_id, messages: final_messages, deferred: false };
        self.telling.tell(&answering, finished);
        self.state.asleep |= asleep;
        self.doing = Doing::Nothing;
        self.changed = true;
        debug!(
            "Agent {} {} ended its turn{}",
            self.body.id(),
            self.body.scoped_name(),
            if cancelled { ", cancelled" } else { "" }
        );
        Ok(())
    }

    /// Gives up the turn under way after `error`: logs the full error and gives the turn up as
    /// failed (issue 145), so that users see what went wrong instead of a turn that never ends.
    /// Between turns there is no turn to end, nor a request to answer in: it is logged only.
    fn fail_turn(&mut self, error: &Error) {
        let body = self.body;
        error!("Turn of agent {} {} failed: {:#}", body.id(), body.scoped_name(), error);
        self.give_up(GivenUpReason::Failed { message: failure_message(error) });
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

    /// Gives up the turn of `thread` for `reason` (issue 145) - failed, lowered, stopped, asked
    /// for again: its messages stay where they were said, followed by its end (issue 258) -
    /// recorded as lowered once the turn no longer flows into the channel (issue 141), whatever
    /// ended it, so that its model is given only which tools it called. The requests it still
    /// waited for are withdrawn (issue 148), and the channel's users are told with `TurnGivenUp`,
    /// with the reason recorded - also by an agent that was stopped: it is leaving the channel,
    /// which takes what it says until its task has ended (issue 262). Nothing if no turn is there.
    /// It no longer works on that turn.
    fn give_up_in(&mut self, thread: ThreadId, reason: GivenUpReason) {
        if self.doing.thread() == Some(thread) {
            self.doing = Doing::Nothing;
        }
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
    use crate::command::AgentCommand;
    use crate::turn::Turn;
    use anyhow::anyhow;
    use caelumora_api::command::Command;
    use caelumora_domain::actor::RequestReason;
    use caelumora_domain::agent::{AgentChannelState, Branch};
    use caelumora_domain::command::{CommandDescription, CommandOutput};
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::course::testing::in_tools;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_domain::value::command_name::CommandName;
    use caelumora_domain::work::Work;

    /// The body of an agent with a turn under way in its line, standing at `step` - a model call,
    /// an activity, or a call waiting for a person -, and its state.
    fn under_way(step: ActorState) -> (AgentBody, AgentChannelState) {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        let line = ThreadId::default();
        state.begin_turn(line, work);
        let mut turn = body.turn(&mut state, line).expect("begun");
        match step {
            ActorState::Planning => {}
            ActorState::Busy => turn.take_up_activity(),
            ActorState::WaitingForUser => {
                let asks = ToolCallState::pending(make_tool_call("ask"), false, None, None);
                state.turn_mut(line).expect("begun").kind = in_tools(vec![asks]);
            }
            step => panic!("no turn made to stand at {step:?}"),
        }
        assert_eq!(state.turn(line).map(TurnState::standing), Some(step));
        (body, state)
    }

    /// The control of an agent with `state` as it resumes.
    fn control_of(state: &AgentChannelState) -> AgentControl {
        AgentControl::new(Published::of(&Doing::resuming(state), state))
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
            Next::Start(Step::Command { .. }) => Some("carry out the command"),
            Next::Start(Step::RunCall { .. }) => Some("run a call"),
            Next::Hear(_) => Some("hear"),
            Next::Wait => Some("wait"),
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
    fn a_model_call_is_counted_and_stored_before_it_is_made() {
        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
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
        let (body, mut state) = under_way(ActorState::Planning);
        let label = |machine: &mut AgentMachine<'_>| {
            let line = Some(ThreadId::default());
            body.turn_under_way(machine.state(), line).unwrap().situation().label()
        };
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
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
        assert_eq!(
            kinds(&moved),
            ["store", "tell [\"CompleteMessageGenerated\"]"],
            "where it stands not told while it ends (issue 667)"
        );
        assert_eq!(label(&mut machine), internal, "seen with the answer");
        let done = Some(Ending::Done { then: Landing::Awake });
        assert_eq!(
            machine.under_way().and_then(TurnState::ending),
            done,
            "an answer without calls ends it"
        );
        assert_eq!(machine.standing(), ActorState::Planning, "where it stood");
    }

    /// Issue 667: the turn an agent works on is prepared, then steps, and stands between its
    /// steps; what preparing it held back comes out once, as the preparing ends.
    #[test]
    fn the_turn_it_works_on_hands_back_what_its_preparing_held_back_once() {
        let thread = ThreadId::default();
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        assert!(
            Doing::Command(Box::new(request.clone())).stepping(),
            "a command from its beginning"
        );
        assert!(!Doing::Nothing.stepping(), "nothing worked on, no step");
        let preparing = Preparing { request, telling: Telling::default(), changed: true };
        let mut doing = Doing::Turn { thread, at: TurnAt::Preparing(Box::new(preparing)) };
        assert!(doing.preparing() && doing.steps_in(thread), "preparing is a step");
        doing.start_step();
        assert!(doing.preparing(), "the step it starts");
        assert!(doing.end_step().is_some_and(|held| held.changed), "what it held back");
        assert!(!doing.stepping() && !doing.preparing(), "between its steps");
        assert!(doing.end_step().is_none(), "once");
        doing.start_step();
        assert!(doing.steps_in(thread) && !doing.steps_in(ThreadId::new()), "in its thread alone");
        assert!(doing.end_step().is_none(), "nothing held back");
    }

    #[test]
    fn a_turn_begun_is_stored_and_told_once_it_is_prepared() {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken =
            TakenIn { request: Some(request), retries: Vec::new(), command: None, settled: None };
        let moved = machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(kinds(&moved), ["tell []", "prepare"], "nothing stored, nothing told yet");
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        assert_eq!(
            kinds(&machine.step_ended(prepared)),
            ["store", "tell [\"ResponseStarted\", \"StateChanged\"]"],
            "where it stands told after the turn began"
        );
        assert_eq!(machine.standing(), ActorState::Planning);
    }

    #[test]
    fn a_turn_is_committed_and_stored_before_its_end_is_told() {
        let (body, mut state) = under_way(ActorState::Planning);
        let line = ThreadId::default();
        state.turn_mut(line).unwrap().end_as(Ending::Done { then: Landing::Awake });
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let moved = machine.advance();
        assert_eq!(
            kinds(&moved),
            ["commit", "store", "tell [\"TurnFinished\", \"StateChanged\"]", "drop the answered"],
            "and the request it answered too is dropped (issue 567)"
        );
        assert_eq!(machine.standing(), ActorState::Idle);
        assert!(machine.state().turn(ThreadId::default()).is_none(), "taken over");
    }

    #[test]
    fn a_stream_that_ends_without_an_answer_ends_the_turn() {
        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let moved = machine.step_ended(StepEnd::StreamEnded { seen: Vec::new() });
        assert_eq!(kinds(&moved), ["store", "tell []"]);
        let done = Some(Ending::Done { then: Landing::Awake });
        assert_eq!(machine.under_way().and_then(TurnState::ending), done, "not another call");
    }

    #[test]
    fn the_calls_of_a_step_run_one_by_one_each_stored_before_it_starts() {
        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let call = |id: &str| ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let message = Message { tool_calls: vec![call("a"), call("b")], ..answer("calls") };
        let admitted = vec![ToolCallState::approved(call("a")), ToolCallState::approved(call("b"))];
        let answered = StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() };
        machine.step_ended(answered);
        assert_eq!(machine.standing(), ActorState::ExecutingTools);
        let turn = machine.state().turn(ThreadId::default()).unwrap().work.turn_id;

        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell []", "run a call"], "the first alone, stored");
        let Next::Start(Step::RunCall { index, call: first, .. }) = moved.next else {
            panic!("a call to run")
        };
        assert_eq!((index, first.function_name.as_str()), (0, "a"));
        // The second, still to run, a user interrupts on its own (issue 276): answered at once.
        let interrupt = Signal::InterruptCall { turn, call: "b".into(), by: "alice".into() };
        let moved = signalled(&mut machine, &control, interrupt.clone());
        assert_eq!((kinds(&moved), moved.abort), (vec!["store".into(), "tell []".into()], None));
        assert!(!control.signal(interrupt), "once");
        let ran = ToolCallResult::of(&first, Default::default(), "done".into(), Default::default());
        let done = StepEnd::CallDone { index, result: ran, changes: TurnChanges::default() };
        assert_eq!(kinds(&machine.step_ended(done)), ["store", "tell []"], "its result stored");
        let moved = machine.advance();
        let told = "tell [\"CompleteMessageGenerated\", \"StateChanged\"]";
        assert_eq!(kinds(&moved), ["store", told]);
        assert_eq!(machine.standing(), ActorState::Planning, "the step collected");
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
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let moved = machine.step_ended(StepEnd::Failed(anyhow!("boom")));
        assert_eq!(kinds(&moved), ["store", "tell [\"TurnGivenUp\", \"StateChanged\"]"]);
        assert_eq!(machine.standing(), ActorState::Idle);
    }

    /// The signals a test leaves in `control` as the methods of `Actor` do, each decided by
    /// `machine` as its shell takes it.
    fn signalled(machine: &mut AgentMachine<'_>, control: &AgentControl, signal: Signal) -> Moved {
        assert!(control.signal(signal), "it reaches something");
        let mut taken = control.take();
        assert_eq!(taken.len(), 1);
        machine.on_signal(taken.remove(0))
    }

    #[test]
    fn a_cancel_breaks_off_the_step_that_runs_and_the_next_move_ends_the_turn() {
        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        assert_eq!(kinds(&machine.take(Input::HeardDuringTurn(false)))[2], "call the model");
        let moved = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(moved.abort, Some(Interruption::TurnEnded), "the model call is broken off");
        assert_eq!(kinds(&moved), ["store", "tell []"], "its end decided and stored at once");
        assert_eq!(machine.under_way().and_then(TurnState::ending), Some(Ending::Cancelled));
        assert_eq!(machine.standing(), ActorState::Planning, "not told: no step (issue 667)");
        let moved = machine.step_ended(StepEnd::Interrupted);
        assert_eq!(kinds(&moved), ["store", "tell []"]);
        let moved = machine.advance();
        let ended = ["commit", "store", "tell [\"TurnFinished\", \"StateChanged\"]"];
        assert_eq!(kinds(&moved), ended, "ended by the next move");
    }

    #[test]
    fn of_a_cancel_and_a_retry_the_first_decides_and_a_retry_alone_gives_the_turn_up() {
        let turn_of =
            |state: &AgentChannelState| state.turn(ThreadId::default()).unwrap().work.turn_id;
        let (body, mut state) = under_way(ActorState::Planning);
        let turn = turn_of(&state);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        machine.advance();
        signalled(&mut machine, &control, Signal::Cancel(None));
        let moved = signalled(&mut machine, &control, Signal::Retry(turn));
        assert_eq!(kinds(&moved), ["tell []"], "the cancel came first: nothing decided");
        let moved = machine.advance();
        let finished = "tell [\"TurnFinished\", \"StateChanged\"]";
        assert_eq!(kinds(&moved)[2], finished, "taken over as cancelled");

        let (body, mut state) = under_way(ActorState::Planning);
        let turn = turn_of(&state);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        machine.advance();
        signalled(&mut machine, &control, Signal::Retry(turn));
        assert_eq!(machine.under_way().and_then(TurnState::ending), Some(Ending::Retried));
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
        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let call = ToolCall::new(Some("a".to_string()), "a", serde_json::Value::Null);
        let message = Message { tool_calls: vec![call.clone()], ..answer("calls") };
        let admitted = vec![ToolCallState::approved(call.clone())];
        machine.step_ended(StepEnd::Answered {
            message: Some(message),
            admitted,
            seen: Vec::new(),
        });
        let turn = machine.state().turn(ThreadId::default()).unwrap().work.turn_id;
        assert_eq!(kinds(&machine.advance())[2], "run a call", "stored as running");
        let interrupt = Signal::InterruptCall { turn, call: "a".into(), by: "alice".into() };
        let moved = signalled(&mut machine, &control, interrupt);
        assert_eq!(moved.abort, Some(Interruption::ByUser("alice".into())), "broken off");
        let interrupted = ToolCallResult::of(
            &call,
            ToolResultStatus::Interrupted,
            "interrupted".into(),
            Default::default(),
        );
        let done =
            StepEnd::CallDone { index: 0, result: interrupted, changes: TurnChanges::default() };
        machine.step_ended(done);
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
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken =
            TakenIn { request: Some(request), retries: Vec::new(), command: None, settled: None };
        assert_eq!(kinds(&machine.take(Input::TakenIn(Box::new(taken)))), ["tell []", "prepare"]);
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(kinds(&moved), ["tell []"], "nothing of the turn begun stored or told");
        assert_eq!(moved.abort, Some(Interruption::Stopped), "preparing does not heed it");
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        let began = ["store", "tell [\"ResponseStarted\", \"StateChanged\"]"];
        assert_eq!(kinds(&machine.step_ended(prepared)), began);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []", "exit"], "then it stops");
    }

    /// A cancel reaches a turn while it is prepared (issue 667, step 5c-3): the agent stands in it
    /// from its beginning. Nothing of it is stored or told before it is prepared; then it is
    /// taken over.
    #[test]
    fn a_turn_being_prepared_is_cancelled_once_it_is_prepared() {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let taken =
            TakenIn { request: Some(request), retries: Vec::new(), command: None, settled: None };
        machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(control.standing(), ActorState::Planning, "in the turn from its beginning");
        assert_eq!(control.answering_in(), Some(ThreadId::default()));
        let moved = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(kinds(&moved), ["tell []"], "neither stored nor told before it is prepared");
        let prepared =
            StepEnd::Prepared { tool_sets: Vec::new(), parts: Vec::new(), knowledge: Vec::new() };
        let began = ["store", "tell [\"ResponseStarted\"]"];
        assert_eq!(kinds(&machine.step_ended(prepared)), began, "its end decided: not told");
        assert_eq!(machine.under_way().and_then(TurnState::ending), Some(Ending::Cancelled));
        let ended = ["commit", "store", "tell [\"TurnFinished\", \"StateChanged\"]"];
        assert_eq!(kinds(&machine.advance()), ended, "taken over: idle, as published in between");
    }

    /// Issue 269: a command is carried out where it came in what is taken in - one not carried
    /// out answered so -, and what came before it is taken in with what follows it.
    #[test]
    fn a_command_is_carried_out_where_it_came_and_the_batch_goes_on() {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        let commanded = ActorEvent::CommandRequested {
            command: "unknown".to_string(),
            args: String::new(),
            agent: ActorId::Agent(body.agent_id()),
        };
        let command = Envelope::new(Default::default(), commanded);
        let taken = TakenIn {
            request: Some(request),
            retries: Vec::new(),
            command: Some(command),
            settled: None,
        };
        let moved = machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(kinds(&moved), ["tell [\"CommandFailed\"]", "take in"], "no such command");
        let moved = machine.take(Input::TakenIn(Box::default()));
        assert_eq!(
            kinds(&moved),
            ["tell []", "prepare"],
            "the request before it answered after it"
        );
    }

    /// A command that notes nothing, carried out as `/note` (issue 269).
    #[derive(Debug)]
    struct Noting(CommandDescription);

    impl Command for Noting {
        fn description(&self) -> &CommandDescription {
            &self.0
        }
    }

    #[async_trait::async_trait]
    impl AgentCommand for Noting {
        async fn execute(
            &self,
            _: &str,
            _: &Turn<'_>,
            _: &Branch<'_>,
        ) -> CommandResult<AgentCommandOutput> {
            Ok(CommandOutput::private("Noted.").into())
        }
    }

    /// A body that carries out `/note`, and a batch of a request to respond followed by `/note`.
    fn noting() -> (AgentBody, TakenIn) {
        let description = CommandDescription {
            name: CommandName::fixed("note"),
            aliases: Vec::new(),
            description: "Notes.".to_string(),
            parameters: Vec::new(),
            owners_only: false,
        };
        let body = AgentBody::detached(Vec::new()).commanding(vec![Arc::new(Noting(description))]);
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let commanded = ActorEvent::CommandRequested {
            command: "note".to_string(),
            args: String::new(),
            agent: ActorId::Agent(body.agent_id()),
        };
        let taken = TakenIn {
            request: Some(Envelope::new(Default::default(), asked)),
            retries: Vec::new(),
            command: Some(Envelope::new(Default::default(), commanded)),
            settled: None,
        };
        (body, taken)
    }

    /// Issue 269: a command carried out as a step - shown so meanwhile, never stored under way,
    /// what a signal changed stored with its end -, committed, stored, then answered; the request
    /// that came before it answered after it.
    #[test]
    fn a_command_is_a_step_stored_only_with_its_end_and_the_batch_goes_on_after_it() {
        let (body, taken) = noting();
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let moved = machine.take(Input::TakenIn(Box::new(taken)));
        let started = "tell [\"CommandStarted\", \"StateChanged\"]";
        assert_eq!(kinds(&moved), [started, "carry out the command"], "begun, then shown so");
        assert_eq!(control.standing(), ActorState::CarryingOutCommand, "shown carrying it out");
        assert!(!control.signal(Signal::Cancel(None)), "a cancel reaches no command");
        let done = StepEnd::CommandDone(Ok(CommandOutput::private("Noted.").into()));
        let moved = machine.step_ended(done);
        assert_eq!(
            kinds(&moved),
            ["commit", "store", "tell [\"CommandExecuted\", \"StateChanged\"]", "take in"],
            "committed, stored, then answered"
        );
        assert_eq!(control.standing(), ActorState::Idle, "where it stood");
        let moved = machine.take(Input::TakenIn(Box::default()));
        assert_eq!(
            kinds(&moved),
            ["tell []", "prepare"],
            "the request before it answered after it"
        );
    }

    /// Issue 667: a stop breaks off the step that runs - a command's from its beginning - and
    /// nothing between steps.
    #[test]
    fn a_stop_breaks_off_a_command_that_runs_and_nothing_between_steps() {
        let (body, taken) = noting();
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        machine.take(Input::TakenIn(Box::new(taken)));
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(moved.abort, Some(Interruption::Stopped), "the command runs");

        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(moved.abort, None, "between the turn's steps: nothing to break off");
    }

    /// Issue 299: a sleeping agent carries a command out asleep; a wakeup meanwhile is stored only
    /// with the command's end.
    #[test]
    fn a_sleeping_agent_carries_a_command_out_asleep() {
        let (body, mut taken) = noting();
        taken.request = None;
        let mut state = AgentChannelState { asleep: true, ..AgentChannelState::default() };
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        machine.take(Input::TakenIn(Box::new(taken)));
        assert_eq!(control.standing(), ActorState::Sleeping, "it stays asleep");
        let moved = signalled(&mut machine, &control, Signal::Wakeup);
        assert!(!moved.store, "the command turn is not stored under way");
        let done = StepEnd::CommandDone(Ok(CommandOutput::private("Noted.").into()));
        assert!(machine.step_ended(done).store, "stored with its end");
        assert_eq!(control.standing(), ActorState::Idle, "and woken");
    }

    #[test]
    fn a_stop_ends_the_run_with_the_turn_kept_where_it_stands() {
        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        machine.take(Input::HeardDuringTurn(false));
        let moved = signalled(&mut machine, &control, Signal::Stop);
        assert_eq!(moved.abort, Some(Interruption::Stopped), "told apart from a cancel");
        machine.step_ended(StepEnd::Interrupted);
        assert_eq!(kinds(&machine.advance()), ["store", "tell []", "exit"]);
        assert_eq!(machine.standing(), ActorState::Planning, "to be resumed there");
        assert!(machine.state().turn(ThreadId::default()).is_some(), "nothing given up");
    }

    /// Issue 667: a turn that waits, its end decided by a cancel, is taken up between turns and
    /// ended by the next move, as every turn whose end is decided - nothing told before it ended.
    #[test]
    fn a_turn_that_waits_cancelled_is_taken_up_and_ended_by_the_next_move() {
        let (body, mut state) = under_way(ActorState::WaitingForUser);
        let line = ThreadId::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        assert_eq!(machine.waiting(), BTreeSet::from([line]));
        let decided = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(kinds(&decided), ["store", "tell []"], "its end decided and stored");
        assert_eq!(kinds(&machine.advance()), ["store", "tell []"], "taken up, nothing told");
        assert_eq!(machine.under_way().and_then(TurnState::ending), Some(Ending::Cancelled));
        let moved = machine.advance();
        let told = kinds(&moved).pop().unwrap();
        assert!(told.ends_with("\"TurnFinished\", \"StateChanged\"]"), "ended next: {told}");
        assert_eq!(machine.standing(), ActorState::Idle);
    }

    /// Issue 667: asleep, an agent takes up a turn that waits only to end it, its end decided -
    /// and stays asleep meanwhile, as published and told, so that a wakeup still reaches it.
    #[test]
    fn a_sleeping_agent_ends_a_turn_that_waits_cancelled_asleep() {
        let (body, mut state) = under_way(ActorState::WaitingForUser);
        state.asleep = true;
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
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
        let (body, mut state) = under_way(ActorState::Planning);
        let line = ThreadId::default();
        let turn = state.turn(line).unwrap().work.turn_id;
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        let call = ToolCall::new(Some("a".to_string()), "a", serde_json::Value::Null);
        let message = Message { tool_calls: vec![call.clone()], ..answer("calls") };
        let admitted = vec![ToolCallState::pending(call, false, None, None)];
        let answered = StepEnd::Answered { message: Some(message), admitted, seen: Vec::new() };
        machine.step_ended(answered);
        assert_eq!(machine.standing(), ActorState::WaitingForUser, "its call waits");
        assert_eq!(kinds(&machine.advance()), ["store", "tell []"], "it waits, nothing to tell");
        assert!(machine.under_way().is_none(), "the agent works on it no longer");
        assert_eq!(machine.waiting(), BTreeSet::from([line]));
        assert_eq!(control.turn_under_way(line), Some(turn), "still under way");
        assert_eq!(control.answering_in(), None, "answering nowhere");
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "it waits between turns");
        drop(machine);

        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        assert_eq!(machine.standing(), ActorState::WaitingForUser, "resumed waiting");
        assert_eq!(kinds(&machine.take(Input::Closed)), ["store", "tell []", "exit"]);
    }

    /// Issue 602: an agent that went to sleep after a turn resumes asleep, as it stood - not as any
    /// thread's part says -, and takes up no turn that goes on before it is woken.
    #[test]
    fn asleep_it_resumes_asleep_and_takes_no_turn_up_before_it_is_woken() {
        let (body, mut state) = under_way(ActorState::Planning);
        state.asleep = true;
        let control = control_of(&state);
        assert_eq!(control.standing(), ActorState::Sleeping, "asleep again");
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        assert_eq!(kinds(&machine.advance()), ["tell []", "wait"], "the turn waits");
        machine.on_signal(Signal::Wakeup);
        assert_eq!(kinds(&machine.advance()), ["store", "tell [\"StateChanged\"]"], "taken up");
        assert_eq!(machine.standing(), ActorState::Planning);
    }

    /// A turn whose answer is done and that a turn-end tool asked to land asleep has the agent
    /// asleep, kept in its state (issue 667).
    #[test]
    fn a_turn_that_lands_asleep_has_the_agent_asleep() {
        let (body, mut state) = under_way(ActorState::Planning);
        state.turn_mut(ThreadId::default()).unwrap().end_as(Ending::Done { then: Landing::Asleep });
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        machine.advance();
        assert_eq!(machine.standing(), ActorState::Sleeping);
        assert!(machine.state().asleep, "kept in its state, stored with it");
    }

    /// Its first move tells where it stands, as a whole (issue 602) - after the turns of the
    /// threads whose membership ended were given up (issue 659).
    #[test]
    fn its_first_move_tells_where_it_stands_after_what_it_gave_up() {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState::default();
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        assert_eq!(kinds(&machine.start(&[])), ["tell [\"StateChanged\"]"]);

        let (body, mut state) = under_way(ActorState::Planning);
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        let moved = machine.start(&[(ThreadId::default(), None)]);
        assert_eq!(kinds(&moved), ["store", "tell [\"TurnGivenUp\", \"StateChanged\"]"]);
        assert_eq!(machine.standing(), ActorState::Idle, "the turn it went on with given up");
    }

    /// An agent that leaves its channel asleep is stored awake, and tells so: a participant that
    /// joins again opens where it stood, awake.
    #[test]
    fn a_sleeping_agent_that_leaves_is_stored_awake() {
        let body = AgentBody::detached(Vec::new());
        let mut state = AgentChannelState { asleep: true, ..AgentChannelState::default() };
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        signalled(&mut machine, &control, Signal::End);
        let moved = machine.advance();
        assert_eq!(kinds(&moved), ["store", "tell [\"StateChanged\"]", "exit"]);
        assert!(!machine.state().asleep);
    }

    /// Issue 602: of two turns stored that go on by themselves, the agent goes on with one; the
    /// other waits - what happens in its thread waits with it -, and is taken up once the first
    /// ended.
    #[test]
    fn of_two_turns_that_go_on_one_runs_and_the_other_waits_for_it() {
        let (body, mut state) = under_way(ActorState::Planning);
        let there = ThreadId::new();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        state.begin_turn(there, work);
        let first = state.resumes_in().expect("one goes on");
        let other = if first == there { ThreadId::default() } else { there };
        state.turn_mut(first).unwrap().end_as(Ending::Done { then: Landing::Awake });
        let control = control_of(&state);
        let mut machine = AgentMachine::new(&body, &[], &control, &mut state);
        machine.start(&[]);
        assert_eq!(machine.waiting(), BTreeSet::from([other]), "the other waits");
        assert!(control.turn_under_way(other).is_some(), "under way all the same");
        machine.advance();
        assert_eq!(machine.standing(), ActorState::WaitingForUser, "not taken up yet");
        machine.advance();
        assert_eq!(
            machine.under_way().map(|turn| turn.work.turn_id),
            control.turn_under_way(other)
        );
        assert_eq!(machine.standing(), ActorState::Planning, "taken up once the first ended");
        assert!(machine.waiting().is_empty());
    }
}
