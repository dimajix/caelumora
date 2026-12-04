//! The agent's state machine (issue 667): what the agent does next, decided from where it stands
//! and what reaches it, without awaiting anything - what takes long is a step that it asks its
//! shell to run, whose end comes back to it.
//!
//! The machine always holds the agent's stored state: a step is given its input as data - a model
//! call its context, a tool's call what it reads of its turn (`TurnView`) - and brings its output
//! as data, which the machine writes as it takes the step's end. So several calls of a step run at
//! once while the machine writes the result of each that ends, and a signal (`on_signal`) is
//! decided on the state as it is. Of its own the machine holds only its life, what it does, and
//! where it last told it stands. What it wants done it writes, in order, as `Act`s; it stores
//! nothing itself - its shell stores after every move (`Act::Stored`).

use crate::course::{Call, CallResult, CallStatus, LoopStep, Outcome, Progress, ToolStep};
use crate::state::{
    ActorId, AgentState, CallId, Ending, Entry, GivenUp, Landing, ThreadId, ThreadPart, Turn,
    TurnId, TurnKind, TurnView,
};
use std::mem;
use std::sync::Arc;

/// What the model is told before a call after what was said while it worked (issue 431).
pub const HEARD_WHILE_WORKING: &str = "you heard more while you worked: go on, and answer it too";

/// How the agent is made: the limit of its model calls and its activities.
#[derive(Debug, Clone)]
pub struct Config {
    /// How often a turn - or a step of its plan - may ask the model (issues 411, 412).
    pub max_model_calls: u32,
    /// What it does of its own accord before a model call, in order (issue 284).
    pub activities: Vec<Activity>,
}

/// An activity of the agent (issue 284), due before a model call once the branch of the turn's
/// thread holds more than `due_above` entries - standing in for `ActivityProvider::is_due`.
#[derive(Debug, Clone)]
pub struct Activity {
    pub id: String,
    pub due_above: usize,
}

/// What reaches the agent through its channel, in order: taken between steps alone, and only what
/// the machine takes (`AgentMachine::takes`) - the rest waits in its order.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Said {
        thread: ThreadId,
        from: ActorId,
        text: String,
    },
    Request {
        thread: ThreadId,
        from: ActorId,
    },
    RetryRequested {
        thread: ThreadId,
        from: ActorId,
        turn: TurnId,
    },
    Command {
        thread: ThreadId,
        from: ActorId,
        command: String,
    },
    /// A person decided on a call that waits for an approval.
    Decided {
        thread: ThreadId,
        call: CallId,
        approved: bool,
    },
}

/// What is asked of the agent past its channel's events, at once, from another task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// End the turns under way in a thread, or in every thread.
    Cancel(Option<ThreadId>),
    /// Give a turn up, its answer asked for again (issue 235).
    Retry(TurnId),
    /// Interrupt one call of the turn under way alone (issue 276).
    InterruptCall(TurnId, CallId),
    /// The channel stops: end the run, every turn kept where it stands (issue 377).
    Stop,
    /// The agent left the channel: give every turn up and end the run.
    End,
    Wakeup,
}

/// How a step ended, with what it brought.
#[derive(Debug, Clone, PartialEq)]
pub enum StepEnd {
    /// The model answered, its calls admitted: ready, or waiting for a person.
    Answered {
        text: String,
        calls: Vec<Call>,
    },
    /// An activity was carried out: what it says of it, and what replaces the branch of the turn's
    /// thread (a compaction, issue 284).
    ActivityDone {
        activity: String,
        summary: String,
        replacement: Vec<Entry>,
    },
    /// A call ran, with its result and what it asks to change: what it staged for system services,
    /// committed with the turn (issue 518), and what it gives the agent to read (issue 389). A call
    /// broken off brings no changes.
    CallDone {
        call: CallId,
        result: CallResult,
        staged: Vec<String>,
        given: Vec<Entry>,
    },
    /// A command was carried out, with what it staged (issue 269), or failed.
    CommandDone(Result<Vec<String>, String>),
    /// A model call or an activity broken off: nothing of it is kept.
    Interrupted,
    Failed(String),
}

/// Why a step is broken off: what an interrupted call is answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interruption {
    TurnEnded,
    Stopped,
    /// A user interrupted the call alone (issue 276): the turn goes on.
    ByUser,
}

/// What the machine asks its shell to do, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// The agent's state as it was stored: by the shell, after every move of the machine - after
    /// what the move committed, before what it tells and the steps it starts (issues 65, 85, 405).
    Stored(AgentState),
    Announced(Announced),
    /// Commit what a turn staged (issue 518).
    Committed {
        turn: TurnId,
        staged: Vec<String>,
    },
    /// Ask the model, for the turn in `thread`, with `context`.
    RunModel {
        thread: ThreadId,
        context: Vec<Entry>,
    },
    /// Carry out `activity` on `context`, the branch of the turn's thread.
    RunActivity {
        thread: ThreadId,
        activity: String,
        context: Vec<Entry>,
    },
    /// Run `call`, which reads `view` of its turn - shared by the calls that start with it.
    RunCall {
        thread: ThreadId,
        call: Call,
        view: Arc<TurnView>,
    },
    CarryOut {
        thread: ThreadId,
        command: String,
    },
    /// Break off every step of the turn that runs.
    Abort(Interruption),
    /// Break off the call `call` alone, for a user (issue 276).
    AbortCall(CallId),
    /// The run has ended.
    Exit,
}

/// What the agent tells its channel.
#[derive(Debug, Clone, PartialEq)]
pub enum Announced {
    StateChanged(Standing),
    Message { turn: TurnId, text: String, internal: bool },
    ApprovalRequested { turn: TurnId, call: CallId },
    ApprovalWithdrawn { turn: TurnId, call: CallId },
    ToolResults { turn: TurnId, internal: bool },
    PlanStepStarted { turn: TurnId, index: usize, total: usize },
    PlanStepFinished { turn: TurnId, index: usize, total: usize },
    ActivityStarted { turn: TurnId, activity: String },
    ActivityFinished { turn: TurnId, activity: String, summary: String },
    TurnFinished { turn: TurnId, cancelled: bool },
    TurnGivenUp { turn: TurnId, reason: GivenUp },
    RetryAccepted { turn: TurnId },
    RetryRefused { turn: TurnId },
    CommandExecuted { command: String },
    CommandFailed { command: String },
}

/// Where the agent stands as a whole, as it tells it: the projection of its state that 643's
/// facet would give out, in today's words of `ActorState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Idle,
    Sleeping,
    Planning,
    Busy,
    ExecutingTools,
    WaitingForUser,
    CarryingOutCommand,
}

/// The agent's state machine.
#[derive(Debug)]
pub struct AgentMachine {
    config: Config,
    life: Life,
    doing: Doing,
    /// Where it last told that it stands (issue 243).
    published: Option<Standing>,
}

/// Whether the run goes on, is to end, or has ended; a later one wins over an earlier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Life {
    Running,
    /// The channel stops: the run ends once no step runs, every turn kept.
    Stopping,
    /// The agent left: every turn is given up once no step runs.
    Leaving,
    Ended,
}

/// What the agent does.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Doing {
    /// It waits for what reaches it.
    Nothing,
    /// It works on the turn `turn` of `thread`, which runs the steps `running`.
    Turn { thread: ThreadId, turn: TurnId, running: Running },
    /// It carries out a command, which always runs.
    Command { thread: ThreadId },
}

/// The steps of the turn worked on that run.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Running {
    Nothing,
    Model,
    Activity,
    /// The calls of the tool step that run.
    Calls(Vec<CallId>),
}

/// The next thing to do with the turn worked on.
enum Next {
    End(Ending),
    GiveUp(GivenUp),
    CallModel,
    Activity,
    RunCalls,
    Collect,
    Wait,
}

impl AgentMachine {
    /// The machine of an agent whose stored state is `state`, as it starts (issue 75): a command
    /// turn stored under way is dropped; a call of a tool step that may run is answered as not
    /// executed, one that ran as the agent was cut off as maybe run (issue 20); and the approvals
    /// the turns wait for are asked for again (issue 172). It does nothing until it is told to go
    /// on (`advance`).
    pub fn resume(config: Config, state: &mut AgentState, out: &mut Vec<Act>) -> Self {
        for part in state.threads.values_mut() {
            if part.turn.as_ref().is_some_and(|turn| turn.course().is_none()) {
                part.turn = None;
            }
            let Some(turn) = part.turn.as_mut() else { continue };
            let id = turn.id;
            let Some(course) = turn.course_mut() else { continue };
            let LoopStep::Tools(step) = &mut course.active_mut().step else { continue };
            for call in &mut step.calls {
                if call.status == CallStatus::AwaitsPerson {
                    let requested = Announced::ApprovalRequested { turn: id, call: call.id };
                    out.push(Act::Announced(requested));
                } else if let Some(result) = call.unanswered() {
                    call.status = CallStatus::Finished(result);
                }
            }
        }
        Self { config, life: Life::Running, doing: Doing::Nothing, published: None }
    }

    /// Whether a step runs.
    pub fn is_stepping(&self) -> bool {
        match &self.doing {
            Doing::Nothing => false,
            Doing::Turn { running, .. } => *running != Running::Nothing,
            Doing::Command { .. } => true,
        }
    }

    /// Whether the run has ended.
    pub fn has_ended(&self) -> bool {
        self.life == Life::Ended
    }

    /// Whether it takes `event` now; what it does not take waits. Between turns everything - but
    /// what happens in the thread of a turn that waits for a person, of which only what settles it
    /// (issue 602), and nothing while a turn goes on by itself or is to end, which come first.
    /// During a turn, what is said in its thread, before a model call (issue 431).
    pub fn takes(&self, state: &AgentState, event: &Event) -> bool {
        if self.life != Life::Running || self.is_stepping() {
            return false;
        }
        match &self.doing {
            Doing::Turn { thread, .. } => {
                let before_call = matches!(self.next(state, *thread), Next::CallModel);
                before_call && matches!(event, Event::Said { thread: of, .. } if of == thread)
            }
            Doing::Nothing => {
                self.runnable(state).is_none()
                    && state.turn(event.thread()).is_none_or(|turn| settles(turn, event))
            }
            Doing::Command { .. } => false,
        }
    }

    /// Takes `event`, which it takes (`takes`).
    pub fn on_event(&mut self, state: &mut AgentState, event: Event, out: &mut Vec<Act>) {
        if let Doing::Turn { thread, .. } = self.doing {
            if let Event::Said { text, .. } = event {
                state.note(thread, Entry::Heard(text));
                if let Some(course) = state.course_mut(thread) {
                    course.active_mut().heard = true;
                }
            }
            return;
        }
        let thread = event.thread();
        // Anything in the thread after a turn ended there is something it did not answer.
        let answered_by = state.part(thread).answered_by.take();
        match event {
            Event::Said { text, .. } => state.note(thread, Entry::Heard(text)),
            Event::Request { from, .. } => {
                let answered = answered_by.is_some_and(|(_, initiator)| initiator == from);
                if !state.asleep && !answered {
                    self.begin_answer(state, thread, from);
                }
            }
            Event::RetryRequested { from, turn, .. } => {
                if state.part(thread).given_up_for == Some(turn) {
                    out.push(Act::Announced(Announced::RetryAccepted { turn }));
                    self.begin_answer(state, thread, from);
                } else {
                    out.push(Act::Announced(Announced::RetryRefused { turn }));
                }
            }
            Event::Command { from, command, .. } => {
                self.begin_command(state, thread, from, command, out)
            }
            Event::Decided { call, approved, .. } => approve(state, thread, call, approved),
        }
    }

    /// Takes `signal`, at once, and answers whether it reached what it is about: for a cancel, a
    /// turn under way whose end is not decided yet; for a retry, the turn under way; a call of the
    /// turn under way that runs or is still to run; a sleep. Stop and leaving always reach it.
    /// What it decides of a turn is carried out once no step of the turn runs - the steps that run
    /// are broken off.
    pub fn on_signal(
        &mut self,
        state: &mut AgentState,
        signal: Signal,
        out: &mut Vec<Act>,
    ) -> bool {
        match signal {
            Signal::Cancel(thread) => {
                let there = |of: &ThreadId| thread.is_none_or(|thread| thread == *of);
                let threads: Vec<ThreadId> = state.threads.keys().copied().filter(there).collect();
                let mut reached = false;
                for thread in threads {
                    reached |= self.decide(state, thread, Ending::Cancelled, out);
                }
                reached
            }
            Signal::Retry(turn) => {
                let of_turn = |(thread, part): (&ThreadId, &ThreadPart)| {
                    part.turn.as_ref().filter(|of| of.id == turn).map(|_| *thread)
                };
                let Some(thread) = state.threads.iter().find_map(of_turn) else { return false };
                // Under way all the same if a cancel decided its end first: the request on its way
                // is delivered, and refused.
                self.decide(state, thread, Ending::GivenUp(GivenUp::Retried), out);
                true
            }
            Signal::InterruptCall(turn, call) => self.interrupt_call(state, turn, call, out),
            Signal::Stop => {
                self.end_life(Life::Stopping, Interruption::Stopped, out);
                true
            }
            Signal::End => {
                self.end_life(Life::Leaving, Interruption::TurnEnded, out);
                true
            }
            Signal::Wakeup => mem::replace(&mut state.asleep, false),
        }
    }

    /// Takes the end of a step that ran.
    pub fn on_step_end(&mut self, state: &mut AgentState, end: StepEnd, out: &mut Vec<Act>) {
        match self.doing.clone() {
            Doing::Command { thread } => self.command_done(state, thread, end, out),
            Doing::Turn { thread, turn, running } if running != Running::Nothing => {
                let running = match (running, &end) {
                    (Running::Calls(mut calls), StepEnd::CallDone { call, .. }) => {
                        calls.retain(|of| of != call);
                        if calls.is_empty() { Running::Nothing } else { Running::Calls(calls) }
                    }
                    _ => Running::Nothing,
                };
                self.doing = Doing::Turn { thread, turn, running };
                self.step_done(state, thread, end, out);
            }
            Doing::Nothing | Doing::Turn { .. } => {}
        }
    }

    /// Goes on by one move without what reaches it, and returns whether it moved - nor once it
    /// waits. While calls of the turn run, it only starts those that may start now; while another
    /// step runs, nothing. The run's end comes first, then the turn worked on, then a turn that
    /// goes on by itself. One move at a time, so that its shell offers what it takes in between:
    /// what was said before a model call (issue 431).
    pub fn advance(&mut self, state: &mut AgentState, out: &mut Vec<Act>) -> bool {
        if let Doing::Turn { thread, running: Running::Calls(_), .. } = self.doing {
            return self.start_more_calls(state, thread, out);
        }
        if self.is_stepping() {
            return false;
        }
        match self.life {
            Life::Ended => return false,
            Life::Leaving => {
                self.leave(state, out);
                return true;
            }
            Life::Stopping => {
                self.end_run(out);
                return true;
            }
            Life::Running => {}
        }
        match self.doing {
            Doing::Turn { thread, .. } => {
                self.work_on(state, thread, out);
                true
            }
            Doing::Nothing => match self.runnable(state) {
                Some((thread, turn)) => {
                    self.doing = Doing::Turn { thread, turn, running: Running::Nothing };
                    true
                }
                None => {
                    self.publish_between(state, out);
                    false
                }
            },
            Doing::Command { .. } => false,
        }
    }

    /// Starts the calls of the turn in `thread` that may start now beside those that run - unless
    /// the run is to end, or the turn's end is decided, or it no longer flows into its channel;
    /// whether it started one.
    fn start_more_calls(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        out: &mut Vec<Act>,
    ) -> bool {
        let goes_on = self.life == Life::Running
            && !state.lowered
            && state.turn(thread).is_some_and(|turn| turn.ending().is_none());
        let startable = tool_step(state, thread).is_some_and(|step| !step.startable().is_empty());
        if goes_on && startable {
            self.run_calls(state, thread, out);
        }
        goes_on && startable
    }

    /// The turn whose steps run, if any.
    fn running_turn(&self) -> Option<TurnId> {
        match &self.doing {
            Doing::Turn { turn, running, .. } if *running != Running::Nothing => Some(*turn),
            Doing::Nothing | Doing::Turn { .. } | Doing::Command { .. } => None,
        }
    }

    /// Decides that the answering turn in `thread` ends as `ending` says, unless its end is decided
    /// already - the first wins -, and breaks its steps off if they run; whether it decided.
    fn decide(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        ending: Ending,
        out: &mut Vec<Act>,
    ) -> bool {
        let Some(turn) = state.turn(thread).map(|turn| turn.id) else { return false };
        let decided = decide_ending(state, thread, ending);
        if decided && self.running_turn() == Some(turn) {
            out.push(Act::Abort(Interruption::TurnEnded));
        }
        decided
    }

    /// Interrupts the call `call` of the turn `turn` alone, if it is the turn under way (issue
    /// 276): breaks it off if it runs, answers it as skipped if it is still to run; whether it was
    /// either.
    fn interrupt_call(
        &mut self,
        state: &mut AgentState,
        turn: TurnId,
        call: CallId,
        out: &mut Vec<Act>,
    ) -> bool {
        let Doing::Turn { thread, turn: of, running } = &self.doing else { return false };
        if *of != turn {
            return false;
        }
        if matches!(running, Running::Calls(calls) if calls.contains(&call)) {
            out.push(Act::AbortCall(call));
            return true;
        }
        let Some(step) = tool_step(state, *thread) else { return false };
        let to_run = step.calls.iter().any(|of| of.id == call && of.status == CallStatus::Ready);
        if to_run {
            step.record(call, CallResult::of(Outcome::NotExecuted, "a user skipped it"));
        }
        to_run
    }

    /// The run is to end as `life` says, unless a later end was asked already; a turn's steps that
    /// run are broken off. A command is carried out to its end.
    fn end_life(&mut self, life: Life, why: Interruption, out: &mut Vec<Act>) {
        if self.life >= life {
            return;
        }
        self.life = life;
        if self.running_turn().is_some() {
            out.push(Act::Abort(why));
        }
    }

    /// The first answering turn that goes on by itself - asleep, only one whose end is decided:
    /// taking it over is no work the agent takes up.
    fn runnable(&self, state: &AgentState) -> Option<(ThreadId, TurnId)> {
        let goes_on = |turn: &Turn| match state.asleep {
            true => turn.ending().is_some(),
            false => turn.runnable(),
        };
        state.threads.iter().find_map(|(thread, part)| {
            part.turn.as_ref().filter(|turn| goes_on(turn)).map(|turn| (*thread, turn.id))
        })
    }

    fn begin_answer(&mut self, state: &mut AgentState, thread: ThreadId, initiator: ActorId) {
        let id = TurnId(state.new_id());
        let part = state.part(thread);
        part.given_up_for = None;
        let kind = TurnKind::Answer { course: Default::default(), ending: None };
        part.turn = Some(Turn { id, initiator, staged: Vec::new(), kind });
        self.doing = Doing::Turn { thread, turn: id, running: Running::Nothing };
    }

    /// Begins carrying out `command` in a turn of its own (issue 269), asleep or not.
    fn begin_command(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        initiator: ActorId,
        command: String,
        out: &mut Vec<Act>,
    ) {
        let id = TurnId(state.new_id());
        let kind = TurnKind::Command { command: command.clone() };
        state.part(thread).turn = Some(Turn { id, initiator, staged: Vec::new(), kind });
        self.doing = Doing::Command { thread };
        let standing = if state.asleep { Standing::Sleeping } else { Standing::CarryingOutCommand };
        self.publish(standing, out);
        out.push(Act::CarryOut { thread, command });
    }

    fn command_done(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        end: StepEnd,
        out: &mut Vec<Act>,
    ) {
        self.doing = Doing::Nothing;
        let Some(turn) = state.part(thread).turn.take() else { return };
        let TurnKind::Command { command } = turn.kind else { return };
        if let StepEnd::CommandDone(Ok(staged)) = end {
            out.push(Act::Committed { turn: turn.id, staged });
            out.push(Act::Announced(Announced::CommandExecuted { command }));
        } else {
            out.push(Act::Announced(Announced::CommandFailed { command }));
        }
    }

    /// Writes what a step of the turn in `thread` brought.
    fn step_done(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        end: StepEnd,
        out: &mut Vec<Act>,
    ) {
        let Some(turn) = state.turn(thread).map(|turn| turn.id) else { return };
        match end {
            StepEnd::Interrupted | StepEnd::CommandDone(_) => {}
            StepEnd::Failed(message) => self.give_up(state, thread, GivenUp::Failed(message), out),
            StepEnd::Answered { text, calls } => self.answered(state, thread, text, calls, out),
            StepEnd::ActivityDone { activity, summary, replacement } => {
                state.compact(thread, replacement);
                if let Some(course) = state.course_mut(thread) {
                    let active = course.active_mut();
                    active.activities_tried.push(activity.clone());
                    active.step = LoopStep::CallModel;
                }
                let finished = Announced::ActivityFinished { turn, activity, summary };
                out.push(Act::Announced(finished));
            }
            StepEnd::CallDone { call, result, staged, given } => {
                if let Some(turn) = state.turn_mut(thread) {
                    turn.staged.extend(staged);
                }
                if let Some(step) = tool_step(state, thread) {
                    step.after_step.extend(given);
                    step.record(call, result);
                }
            }
        }
    }

    /// The model answered `text` with `calls` in the turn of `thread`: its approvals are asked
    /// for, it is said, and its course goes on - to the calls, or past an answer without calls.
    fn answered(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        text: String,
        calls: Vec<Call>,
        out: &mut Vec<Act>,
    ) {
        let Some(turn) = state.turn(thread).map(|turn| turn.id) else { return };
        let Some(course) = state.course_mut(thread) else { return };
        let internal = course.internal();
        let ids: Vec<CallId> = calls.iter().map(|call| call.id).collect();
        for call in calls.iter().filter(|call| call.status == CallStatus::AwaitsPerson) {
            out.push(Act::Announced(Announced::ApprovalRequested { turn, call: call.id }));
        }
        let progress = if calls.is_empty() {
            course.answered()
        } else {
            course.tools_called(calls);
            Vec::new()
        };
        let said = Entry::Said { text: text.clone(), internal, calls: ids };
        state.transcript.push((thread, said));
        out.push(Act::Announced(Announced::Message { turn, text, internal }));
        self.progress(state, thread, progress, out);
    }

    /// Carries out what the course of the turn in `thread` says of how it goes on.
    fn progress(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        progress: Vec<Progress>,
        out: &mut Vec<Act>,
    ) {
        let Some(turn) = state.turn(thread).map(|turn| turn.id) else { return };
        for step in progress {
            match step {
                Progress::Instruction(text) => state.transcript.push((thread, Entry::Prompt(text))),
                Progress::PlanStepStarted { index, total } => {
                    let started = Announced::PlanStepStarted { turn, index, total };
                    out.push(Act::Announced(started));
                }
                Progress::PlanStepFinished { index, total } => {
                    let finished = Announced::PlanStepFinished { turn, index, total };
                    out.push(Act::Announced(finished));
                }
                Progress::Done { then } => {
                    decide_ending(state, thread, Ending::Done { then });
                }
            }
        }
    }

    /// Does the next thing with the turn in `thread`, which it works on.
    fn work_on(&mut self, state: &mut AgentState, thread: ThreadId, out: &mut Vec<Act>) {
        match self.next(state, thread) {
            Next::End(ending) => self.end_turn(state, thread, ending, out),
            Next::GiveUp(reason) => self.give_up(state, thread, reason, out),
            Next::CallModel => self.call_model(state, thread, out),
            Next::Activity => self.carry_out_activity(state, thread, out),
            Next::RunCalls => self.run_calls(state, thread, out),
            Next::Collect => self.collect(state, thread, out),
            // It waits for a person (issue 602): the agent goes on between turns.
            Next::Wait => self.doing = Doing::Nothing,
        }
    }

    /// The next thing to do with the turn in `thread`: give it up if it no longer flows into its
    /// channel (issue 141) - nothing of it is run or taken over -, else end it if that is decided,
    /// else the step it stands at.
    fn next(&self, state: &AgentState, thread: ThreadId) -> Next {
        let Some(turn) = state.turn(thread) else { return Next::Wait };
        let Some(course) = turn.course() else { return Next::Wait };
        if state.lowered {
            return Next::GiveUp(GivenUp::Lowered);
        }
        if let Some(ending) = turn.ending() {
            return Next::End(ending);
        }
        let active = course.active();
        match &active.step {
            LoopStep::CallModel if active.model_calls >= self.config.max_model_calls => {
                Next::GiveUp(GivenUp::CallLimit)
            }
            LoopStep::CallModel => Next::CallModel,
            LoopStep::Activity => Next::Activity,
            LoopStep::Tools(step) if !step.startable().is_empty() => Next::RunCalls,
            LoopStep::Tools(step) if step.finished() => Next::Collect,
            LoopStep::Tools(_) => Next::Wait,
        }
    }

    /// Calls the model for the turn in `thread` - after an activity due -, telling it first what
    /// it heard since its last call.
    fn call_model(&mut self, state: &mut AgentState, thread: ThreadId, out: &mut Vec<Act>) {
        let due = self.due_activity(state, thread).is_some();
        let Some(course) = state.course_mut(thread) else { return };
        let active = course.active_mut();
        if due {
            active.step = LoopStep::Activity;
            return;
        }
        let heard = active.heard;
        active.count_model_call();
        if heard {
            state.transcript.push((thread, Entry::Prompt(HEARD_WHILE_WORKING.to_string())));
        }
        self.publish(Standing::Planning, out);
        let context = state.entries(thread).cloned().collect();
        self.run(Running::Model);
        out.push(Act::RunModel { thread, context });
    }

    /// Carries out the activity due before the model call of the turn in `thread`; with none due
    /// any more, the call comes next.
    fn carry_out_activity(&mut self, state: &mut AgentState, thread: ThreadId, out: &mut Vec<Act>) {
        let Some(turn) = state.turn(thread).map(|turn| turn.id) else { return };
        let Some(activity) = self.due_activity(state, thread) else {
            if let Some(course) = state.course_mut(thread) {
                course.active_mut().step = LoopStep::CallModel;
            }
            return;
        };
        self.publish(Standing::Busy, out);
        let started = Announced::ActivityStarted { turn, activity: activity.clone() };
        out.push(Act::Announced(started));
        let context = state.entries(thread).cloned().collect();
        self.run(Running::Activity);
        out.push(Act::RunActivity { thread, activity, context });
    }

    /// The first activity due before the next model call of the turn in `thread` that it did not
    /// try since its last call.
    fn due_activity(&self, state: &AgentState, thread: ThreadId) -> Option<String> {
        let course = state.turn(thread)?.course()?;
        let tried = &course.active().activities_tried;
        let due = self.config.activities.iter().find(|activity| {
            !tried.contains(&activity.id) && state.entries(thread).count() > activity.due_above
        });
        due.map(|activity| activity.id.clone())
    }

    /// Starts the calls of the tool step of the turn in `thread` that may start now
    /// (`ToolStep::startable`), beside those that run: each stored as running before it starts
    /// (issue 20), all reading one view of the turn as it stands now.
    fn run_calls(&mut self, state: &mut AgentState, thread: ThreadId, out: &mut Vec<Act>) {
        let Some(view) = state.turn(thread).map(Turn::view) else { return };
        let view = Arc::new(view);
        let Some(step) = tool_step(state, thread) else { return };
        let starting = step.startable();
        for call in &starting {
            step.start(call.id);
        }
        let mut running = match &self.doing {
            Doing::Turn { running: Running::Calls(calls), .. } => calls.clone(),
            Doing::Nothing | Doing::Turn { .. } | Doing::Command { .. } => Vec::new(),
        };
        running.extend(starting.iter().map(|call| call.id));
        self.publish(Standing::ExecutingTools, out);
        self.run(Running::Calls(running));
        for call in starting {
            out.push(Act::RunCall { thread, call, view: Arc::clone(&view) });
        }
    }

    /// Collects the tool step of the turn in `thread`, every call of which has its result: the
    /// tool message, then what came while the calls ran, then how the course goes on.
    fn collect(&mut self, state: &mut AgentState, thread: ThreadId, out: &mut Vec<Act>) {
        let Some(turn) = state.turn(thread).map(|turn| turn.id) else { return };
        let Some(course) = state.course_mut(thread) else { return };
        let internal = course.internal();
        let Some(step) = course.active_mut().take_tools() else { return };
        let progress = course.collected(&step);
        let results = step.results();
        state.transcript.push((thread, Entry::ToolResults { results, internal }));
        state.transcript.extend(step.after_step.into_iter().map(|entry| (thread, entry)));
        out.push(Act::Announced(Announced::ToolResults { turn, internal }));
        self.progress(state, thread, progress, out);
    }

    /// Ends the turn in `thread` as `ending` says: gives it up, or takes it over, before its end
    /// is announced (issue 65).
    fn end_turn(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        ending: Ending,
        out: &mut Vec<Act>,
    ) {
        let cancelled = match ending {
            Ending::GivenUp(reason) => return self.give_up(state, thread, reason, out),
            Ending::Done { then } => {
                state.asleep |= then == Landing::Asleep;
                false
            }
            Ending::Cancelled => true,
        };
        let Some(turn) = state.part(thread).turn.take() else { return };
        self.close_calls(state, thread, &turn, out);
        out.push(Act::Committed { turn: turn.id, staged: turn.staged.clone() });
        state.transcript.push((thread, Entry::TakenOver { turn: turn.id, cancelled }));
        if !cancelled {
            state.part(thread).answered_by = Some((turn.id, turn.initiator));
        }
        self.forget(turn.id);
        out.push(Act::Announced(Announced::TurnFinished { turn: turn.id, cancelled }));
    }

    /// Gives the turn in `thread` up for `reason` - as lowered, whatever the reason, if it no
    /// longer flows into its channel (issue 258).
    fn give_up(
        &mut self,
        state: &mut AgentState,
        thread: ThreadId,
        reason: GivenUp,
        out: &mut Vec<Act>,
    ) {
        let reason = if state.lowered { GivenUp::Lowered } else { reason };
        let Some(turn) = state.part(thread).turn.take() else { return };
        self.close_calls(state, thread, &turn, out);
        let entry = Entry::GaveUp { turn: turn.id, reason: reason.clone() };
        state.transcript.push((thread, entry));
        if reason == GivenUp::Retried {
            state.part(thread).given_up_for = Some(turn.id);
        }
        self.forget(turn.id);
        out.push(Act::Announced(Announced::TurnGivenUp { turn: turn.id, reason }));
    }

    /// Closes the tool step `turn` stood in as it ends: its tool message, every call without its
    /// result answered as not executed, and the approvals still asked for withdrawn (issue 148).
    fn close_calls(
        &self,
        state: &mut AgentState,
        thread: ThreadId,
        turn: &Turn,
        out: &mut Vec<Act>,
    ) {
        let Some(course) = turn.course() else { return };
        let LoopStep::Tools(step) = &course.active().step else { return };
        for call in step.calls.iter().filter(|call| call.status == CallStatus::AwaitsPerson) {
            let withdrawn = Announced::ApprovalWithdrawn { turn: turn.id, call: call.id };
            out.push(Act::Announced(withdrawn));
        }
        let entry = Entry::ToolResults { results: step.results(), internal: course.internal() };
        state.transcript.push((thread, entry));
        state.transcript.extend(step.after_step.iter().map(|entry| (thread, entry.clone())));
    }

    /// The turn `turn` is no longer under way.
    fn forget(&mut self, turn: TurnId) {
        if matches!(self.doing, Doing::Turn { turn: of, .. } if of == turn) {
            self.doing = Doing::Nothing;
        }
    }

    /// Leaving: every turn under way is given up, then the run ends.
    fn leave(&mut self, state: &mut AgentState, out: &mut Vec<Act>) {
        let answering = |(thread, part): (&ThreadId, &ThreadPart)| {
            part.turn.as_ref().and_then(Turn::course).map(|_| *thread)
        };
        let threads: Vec<ThreadId> = state.threads.iter().filter_map(answering).collect();
        for thread in threads {
            self.give_up(state, thread, GivenUp::Left, out);
        }
        self.end_run(out);
    }

    /// The run ends, every turn stored where it stands (issue 377).
    fn end_run(&mut self, out: &mut Vec<Act>) {
        out.push(Act::Exit);
        self.life = Life::Ended;
    }

    /// The turn worked on runs `running`.
    fn run(&mut self, running: Running) {
        if let Doing::Turn { thread, turn, .. } = self.doing {
            self.doing = Doing::Turn { thread, turn, running };
        }
    }

    /// Tells where it stands between turns: asleep, waiting for a person, or idle.
    fn publish_between(&mut self, state: &AgentState, out: &mut Vec<Act>) {
        let answering =
            state.threads.values().any(|part| part.turn.as_ref().and_then(Turn::course).is_some());
        let standing = if state.asleep {
            Standing::Sleeping
        } else if answering {
            Standing::WaitingForUser
        } else {
            Standing::Idle
        };
        self.publish(standing, out);
    }

    /// Tells that it stands at `standing`, unless it told so last.
    fn publish(&mut self, standing: Standing, out: &mut Vec<Act>) {
        if self.published != Some(standing) {
            self.published = Some(standing);
            out.push(Act::Announced(Announced::StateChanged(standing)));
        }
    }
}

impl Event {
    /// The thread it happened in.
    pub fn thread(&self) -> ThreadId {
        match self {
            Event::Said { thread, .. }
            | Event::Request { thread, .. }
            | Event::RetryRequested { thread, .. }
            | Event::Command { thread, .. }
            | Event::Decided { thread, .. } => *thread,
        }
    }
}

/// Whether `event` settles `turn`, which waits for a person: a decision on a call that waits.
fn settles(turn: &Turn, event: &Event) -> bool {
    let Event::Decided { call, .. } = event else { return false };
    let Some(course) = turn.course() else { return false };
    let LoopStep::Tools(step) = &course.active().step else { return false };
    step.calls.iter().any(|of| of.id == *call && of.status == CallStatus::AwaitsPerson)
}

/// The tool step the answering turn in `thread` stands in, if it does.
fn tool_step(state: &mut AgentState, thread: ThreadId) -> Option<&mut ToolStep> {
    match &mut state.course_mut(thread)?.active_mut().step {
        LoopStep::Tools(step) => Some(step),
        LoopStep::CallModel | LoopStep::Activity => None,
    }
}

/// Decides that the answering turn in `thread` ends as `ending` says, unless its end is decided
/// already - the first wins; whether it decided. Stored so, it is ended by the move that next
/// comes to it, also after a cut-off (issue 85).
fn decide_ending(state: &mut AgentState, thread: ThreadId, ending: Ending) -> bool {
    match state.turn_mut(thread) {
        Some(Turn { kind: TurnKind::Answer { ending: decided @ None, .. }, .. }) => {
            *decided = Some(ending);
            true
        }
        _ => false,
    }
}

/// Records a person's decision on the call `call` of the turn in `thread`: it may run, or it is
/// answered as denied.
fn approve(state: &mut AgentState, thread: ThreadId, call: CallId, approved: bool) {
    let Some(step) = tool_step(state, thread) else { return };
    let Some(of) = step.calls.iter_mut().find(|of| of.id == call) else { return };
    of.status = if approved {
        CallStatus::Ready
    } else {
        CallStatus::Finished(CallResult::of(Outcome::Denied, "the approver denied it"))
    };
}
