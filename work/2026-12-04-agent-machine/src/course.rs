//! How an answering turn works towards its answer (issue 668): the plain loop of model calls and
//! tools, or a plan worked through step by step, each holding its own part of the turn's state.
//!
//! A course is told what a step brought - an answer without calls, the results of a tool step -
//! and says how the turn goes on (`Progress`); the machine knows no course by name. A plan comes
//! into being from the plain loop: a `create_plan` call that succeeded is adopted once its tool
//! step is collected, so that the tool itself changes nothing of the turn.

use crate::access::Accesses;
use crate::state::{CallId, Entry, Landing};
use std::mem;

/// The tool whose successful call makes a plan of the plain loop, or adds steps to a plan.
pub const CREATE_PLAN: &str = "create_plan";

/// What a call that never ran is answered with as its turn ends or resumes (issues 20, 148).
const NOT_EXECUTED: &str = "it did not run";

/// What a call that ran as the agent was cut off is answered with as its turn resumes (issue 20).
const MAY_HAVE_RUN: &str = "it ran as the agent was cut off: it may have had its effect";

/// How many steps a plan may have, those added included (issue 412).
pub const MAX_PLAN_STEPS: usize = 20;

/// The tools whose successful call ends the turn with its tool step, and where the agent lands.
pub const TURN_END_TOOLS: [(&str, Landing); 2] =
    [("stop", Landing::Asleep), ("silence", Landing::Awake)];

/// How an answering turn works towards its answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Course {
    /// Model calls and tools, until an answer without calls.
    Loop(Loop),
    /// A plan worked through: each step, and then the final answer, a loop of its own.
    Plan(Plan),
}

/// The plain loop: where it stands and what it counted since it began.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loop {
    /// How often it asked the model (issue 411).
    pub model_calls: u32,
    /// The activities tried since its last model call, each once (issue 464).
    pub activities_tried: Vec<String>,
    /// Whether something was heard since its last model call (issue 431): the next call is told.
    pub heard: bool,
    pub step: LoopStep,
}

/// Where a loop stands: the step that comes next.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum LoopStep {
    /// The model is to be asked - after any activity due.
    #[default]
    CallModel,
    /// An activity due is to be carried out before the call (issue 284).
    Activity,
    /// The calls of the model's last answer: run, waiting for a person, or with their results.
    Tools(ToolStep),
}

/// A tool step: its calls, and what came to the turn while they had no results yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolStep {
    pub calls: Vec<Call>,
    /// Written after the step's tool message (issue 389).
    pub after_step: Vec<Entry>,
}

/// A tool call, as the turn keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: CallId,
    pub tool: String,
    pub args: Args,
    pub status: CallStatus,
    /// What it reads and writes, as its tool says of a call with its arguments: it runs beside
    /// the other calls of its step unless it conflicts with one made before it.
    pub accesses: Accesses,
}

/// The arguments of a call, as far as the prototype reads them.
#[derive(Debug, Clone, PartialEq)]
pub enum Args {
    None,
    /// The steps of a plan, for `create_plan`.
    Plan(Vec<String>),
    /// A path, for the file tools.
    Path(String),
}

/// Where a call stands.
#[derive(Debug, Clone, PartialEq)]
pub enum CallStatus {
    /// It waits for a person's approval.
    AwaitsPerson,
    /// It may run.
    Ready,
    /// It runs: stored so before it starts, so that a cut-off leaves a call that may have had its
    /// effect, not one told as never run (issue 20).
    Running,
    Finished(CallResult),
}

/// The result of a call.
#[derive(Debug, Clone, PartialEq)]
pub struct CallResult {
    pub outcome: Outcome,
    pub text: String,
}

/// How a call came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Failed,
    Denied,
    Interrupted,
    NotExecuted,
    /// It ran as the agent was cut off: it may have had its effect.
    Unknown,
}

/// A plan worked through: its steps, where it stands, and the loop of the step under way.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub steps: Vec<String>,
    pub at: PlanAt,
    /// The loop of the step under way, or of the final answer: each its own count (issue 412).
    pub inner: Loop,
}

/// Where a plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAt {
    Step(usize),
    /// Every step is done: the next answer without calls is the final answer.
    Finalizing,
}

/// How a turn goes on, as its course says after a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// An instruction for the model, placed after the turn's messages so far.
    Instruction(String),
    PlanStepStarted {
        index: usize,
        total: usize,
    },
    PlanStepFinished {
        index: usize,
        total: usize,
    },
    /// The answer is done: the turn ends, and the agent lands as `then` says.
    Done {
        then: Landing,
    },
}

impl Default for Course {
    fn default() -> Self {
        Course::Loop(Loop::default())
    }
}

impl Course {
    /// The loop that runs now.
    pub fn active(&self) -> &Loop {
        match self {
            Course::Loop(plain) => plain,
            Course::Plan(plan) => &plan.inner,
        }
    }

    /// The loop that runs now, to change.
    pub fn active_mut(&mut self) -> &mut Loop {
        match self {
            Course::Loop(plain) => plain,
            Course::Plan(plan) => &mut plan.inner,
        }
    }

    /// Whether what the turn says now is internal: a step of a plan, not its final answer.
    pub fn internal(&self) -> bool {
        matches!(self, Course::Plan(Plan { at: PlanAt::Step(_), .. }))
    }

    /// The model answered with `calls`: they are the next step.
    pub fn tools_called(&mut self, calls: Vec<Call>) {
        self.active_mut().step = LoopStep::Tools(ToolStep { calls, after_step: Vec::new() });
    }

    /// The model answered without calls: the answer is done, or the plan moves on.
    pub fn answered(&mut self) -> Vec<Progress> {
        match self {
            Course::Loop(_) | Course::Plan(Plan { at: PlanAt::Finalizing, .. }) => {
                vec![Progress::Done { then: Landing::Awake }]
            }
            Course::Plan(plan) => {
                let PlanAt::Step(index) = plan.at else { return Vec::new() };
                let total = plan.steps.len();
                let mut progress = vec![Progress::PlanStepFinished { index, total }];
                progress.extend(plan.advance(index + 1));
                progress
            }
        }
    }

    /// The tool step `step` was collected: the loop asks the model next, and what its successful
    /// calls ask of the course is taken, in their order - a plan adopted or extended, the turn
    /// ended by a turn-end tool.
    pub fn collected(&mut self, step: &ToolStep) -> Vec<Progress> {
        self.active_mut().step = LoopStep::CallModel;
        let mut progress = Vec::new();
        for call in step.calls.iter().filter(|call| call.succeeded()) {
            if let (CREATE_PLAN, Args::Plan(steps)) = (call.tool.as_str(), &call.args) {
                progress.extend(self.adopt(steps.clone()));
            } else if let Some(then) = turn_end(&call.tool) {
                progress.push(Progress::Done { then });
            }
        }
        progress
    }

    /// The steps of a plan in play, none without one.
    pub fn plan_steps(&self) -> usize {
        match self {
            Course::Loop(_) => 0,
            Course::Plan(plan) => plan.steps.len(),
        }
    }

    /// Adopts `steps`: a plan of the plain loop, beginning with its first step, or steps added to
    /// the plan in play - worked on at once if it was finalizing.
    fn adopt(&mut self, steps: Vec<String>) -> Vec<Progress> {
        match self {
            Course::Loop(_) => {
                let mut plan = Plan { steps, at: PlanAt::Step(0), inner: Loop::default() };
                let progress = plan.advance(0);
                *self = Course::Plan(plan);
                progress
            }
            Course::Plan(plan) => {
                let start = plan.steps.len();
                plan.steps.extend(steps);
                match plan.at {
                    PlanAt::Finalizing => plan.advance(start),
                    PlanAt::Step(_) => Vec::new(),
                }
            }
        }
    }
}

impl Plan {
    /// Moves on to step `next`, or to the final answer once there is none, with a loop of its own.
    fn advance(&mut self, next: usize) -> Vec<Progress> {
        self.inner = Loop::default();
        let total = self.steps.len();
        match self.steps.get(next) {
            Some(step) => {
                self.at = PlanAt::Step(next);
                let text = format!("work on step {} of {total}: {step}", next + 1);
                vec![Progress::Instruction(text), Progress::PlanStepStarted { index: next, total }]
            }
            None => {
                self.at = PlanAt::Finalizing;
                vec![Progress::Instruction("every step is done: write the final answer".into())]
            }
        }
    }
}

impl Loop {
    /// A model call is made: counted, and every activity may be tried again before the next.
    pub fn count_model_call(&mut self) {
        self.model_calls += 1;
        self.activities_tried.clear();
        self.heard = false;
    }

    /// Takes the tool step out, the loop standing at `CallModel`; `None` in another step.
    pub fn take_tools(&mut self) -> Option<ToolStep> {
        match mem::take(&mut self.step) {
            LoopStep::Tools(step) => Some(step),
            other => {
                self.step = other;
                None
            }
        }
    }
}

impl ToolStep {
    /// The calls that may start now, in the order the model made them: each that may run and
    /// conflicts with no call made before it that has not ended - running, still to run, or
    /// waiting for a person. What the model asks for in one answer cannot depend on another
    /// call's result, but may count on the order of their effects: so a call waits for the earlier
    /// calls it conflicts with, and runs beside all others.
    pub fn startable(&self) -> Vec<Call> {
        let startable = self.calls.iter().enumerate().filter(|(at, call)| {
            let earlier = self.calls[..*at].iter().filter(|earlier| !earlier.is_finished());
            call.status == CallStatus::Ready
                && !earlier.into_iter().any(|earlier| earlier.accesses.conflict(&call.accesses))
        });
        startable.map(|(_, call)| call.clone()).collect()
    }

    /// The call `call` begins to run.
    pub fn start(&mut self, call: CallId) {
        if let Some(of) = self.calls.iter_mut().find(|of| of.id == call) {
            of.status = CallStatus::Running;
        }
    }

    /// Whether every call of it has its result.
    pub fn finished(&self) -> bool {
        self.calls.iter().all(Call::is_finished)
    }

    /// Every call with its result - one without answered as `Call::unanswered` says -, for the
    /// step's tool message.
    pub fn results(&self) -> Vec<(CallId, CallResult)> {
        let result = |call: &Call| call.result().cloned().or_else(|| call.unanswered());
        self.calls.iter().filter_map(|call| result(call).map(|result| (call.id, result))).collect()
    }

    /// Records `result` for the call `call`.
    pub fn record(&mut self, call: CallId, result: CallResult) {
        if let Some(of) = self.calls.iter_mut().find(|of| of.id == call) {
            of.status = CallStatus::Finished(result);
        }
    }
}

impl Call {
    pub fn is_finished(&self) -> bool {
        matches!(self.status, CallStatus::Finished(_))
    }

    pub fn result(&self) -> Option<&CallResult> {
        match &self.status {
            CallStatus::Finished(result) => Some(result),
            CallStatus::AwaitsPerson | CallStatus::Ready | CallStatus::Running => None,
        }
    }

    /// What it is answered with as its turn ends or resumes without its result: not executed if
    /// it never ran, unknown if it ran as the agent was cut off; `None` if it has its result.
    pub fn unanswered(&self) -> Option<CallResult> {
        match self.status {
            CallStatus::AwaitsPerson | CallStatus::Ready => {
                Some(CallResult::of(Outcome::NotExecuted, NOT_EXECUTED))
            }
            CallStatus::Running => Some(CallResult::of(Outcome::Unknown, MAY_HAVE_RUN)),
            CallStatus::Finished(_) => None,
        }
    }

    pub fn succeeded(&self) -> bool {
        self.result().is_some_and(|result| result.outcome == Outcome::Ok)
    }
}

impl CallResult {
    pub fn of(outcome: Outcome, text: &str) -> Self {
        Self { outcome, text: text.to_string() }
    }
}

/// Where the agent lands after a successful call of `tool`, if it is a turn-end tool.
fn turn_end(tool: &str) -> Option<Landing> {
    TURN_END_TOOLS.iter().find(|(name, _)| *name == tool).map(|(_, landing)| *landing)
}
