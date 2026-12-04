//! A deterministic shell around the agent's machine, for the prototype's scenarios: it keeps what
//! reaches the agent until the machine takes it, runs the steps the machine starts, and plays the
//! world a step meets - the model, the tools, the activities, the commands.
//!
//! Where the real shell would await its steps and the signals together, a scenario says when a
//! step ends (`Shell::finish_step`, `Shell::finish_call`) and when a signal comes
//! (`Shell::signal`), so that every order of them can be written down. A step is given its input
//! as data and brings its output as data: the shell holds the agent's state for the machine alone.

use crate::access::{Access, Accesses};
use crate::course::Outcome;
use crate::course::{Args, CREATE_PLAN, Call, CallResult, CallStatus, LoopStep, MAX_PLAN_STEPS};
use crate::machine::{Act, AgentMachine, Announced, Config, Event, Interruption, Signal, StepEnd};
use crate::state::{AgentState, CallId, Entry, ThreadId, TurnId, TurnView};
use std::collections::VecDeque;
use std::sync::Arc;

/// The shell of one agent's run.
#[derive(Debug)]
pub struct Shell {
    machine: AgentMachine,
    state: AgentState,
    /// What reached the agent and was not taken yet, in order.
    queue: VecDeque<Event>,
    /// The steps that run, in the order they started.
    running: Vec<Running>,
    world: World,
    acts: Vec<Act>,
    /// The last id the model gave a call.
    last_call: u32,
}

/// A step that runs, and what broke it off so far.
#[derive(Debug)]
struct Running {
    step: Step,
    aborted: Option<Interruption>,
}

/// A step, with its input.
#[derive(Debug, Clone)]
enum Step {
    Model,
    Activity { activity: String, context: Vec<Entry> },
    Call { call: Call, view: Arc<TurnView> },
    Command { command: String },
}

/// The world a step meets, played from a script.
#[derive(Debug, Default)]
pub struct World {
    /// The model's answers, in the order it is asked; asked once more, it fails.
    pub answers: VecDeque<Answer>,
    /// The tools whose calls wait for a person's approval.
    pub approval: Vec<String>,
    /// Whether the tools say what their calls read and write (`accesses`); else nothing is known
    /// of any call, and the calls of a step run one after another.
    pub declares: bool,
    /// The commands that fail.
    pub failing_commands: Vec<String>,
    /// Whether a step broken off ends as it would have all the same: the abort came as it ended.
    pub ends_despite_abort: bool,
}

/// An answer of the model: its text and its calls.
#[derive(Debug, Clone)]
pub struct Answer {
    pub text: String,
    pub calls: Vec<(String, Args)>,
}

impl Answer {
    /// An answer without calls.
    pub fn text(text: &str) -> Self {
        Self { text: text.to_string(), calls: Vec::new() }
    }

    /// An answer calling `tools`, without arguments.
    pub fn calling(tools: &[&str]) -> Self {
        let calls = tools.iter().map(|tool| (tool.to_string(), Args::None)).collect();
        Self { text: String::new(), calls }
    }

    /// An answer making `calls`, each of a tool with its arguments.
    pub fn making(calls: Vec<(&str, Args)>) -> Self {
        let calls = calls.into_iter().map(|(tool, args)| (tool.to_string(), args)).collect();
        Self { text: String::new(), calls }
    }

    /// An answer calling `create_plan` with each of `plans`.
    pub fn planning(plans: &[&[&str]]) -> Self {
        let plan = |steps: &&[&str]| steps.iter().map(|step| step.to_string()).collect();
        let calls = plans.iter().map(|steps| (CREATE_PLAN.to_string(), Args::Plan(plan(steps))));
        Self { text: String::new(), calls: calls.collect() }
    }
}

impl Shell {
    /// Starts the run of an agent whose stored state is `state`, in `world`.
    pub fn start(config: Config, mut state: AgentState, world: World) -> Self {
        let mut acts = Vec::new();
        let machine = AgentMachine::resume(config, &mut state, &mut acts);
        let mut shell = Self {
            machine,
            state,
            queue: VecDeque::new(),
            running: Vec::new(),
            world,
            acts,
            last_call: 1000,
        };
        shell.finish_move(0);
        shell.settle();
        shell
    }

    /// `event` reaches the agent.
    pub fn deliver(&mut self, event: Event) {
        self.queue.push_back(event);
        self.settle();
    }

    /// `signal` reaches the agent; whether it reached what it is about.
    pub fn signal(&mut self, signal: Signal) -> bool {
        let from = self.acts.len();
        let reached = self.machine.on_signal(&mut self.state, signal, &mut self.acts);
        self.finish_move(from);
        self.settle();
        reached
    }

    /// The step that started first of those that run ends, as the world plays it.
    pub fn finish_step(&mut self) {
        if !self.running.is_empty() {
            self.finish(0);
        }
    }

    /// The call `call`, which runs, ends, as the world plays it.
    pub fn finish_call(&mut self, call: CallId) {
        let at = self
            .running
            .iter()
            .position(|of| matches!(&of.step, Step::Call { call: c, .. } if c.id == call));
        if let Some(at) = at {
            self.finish(at);
        }
    }

    /// Lets every step end, until none runs.
    pub fn run(&mut self) {
        for _ in 0..100 {
            if !self.runs_step() {
                return;
            }
            self.finish_step();
        }
    }

    /// The channel's classification is lowered below what the turns under way saw (issue 141).
    pub fn lower(&mut self) {
        self.state.lowered = true;
    }

    /// The agent's state.
    pub fn state(&self) -> &AgentState {
        &self.state
    }

    /// The turn under way in `thread`.
    pub fn turn_in(&self, thread: ThreadId) -> Option<TurnId> {
        self.state.turn(thread).map(|turn| turn.id)
    }

    /// The calls of the tool step the turn in `thread` stands in.
    pub fn calls_in(&self, thread: ThreadId) -> Vec<Call> {
        let course = self.state.turn(thread).and_then(|turn| turn.course());
        match course.map(|course| &course.active().step) {
            Some(LoopStep::Tools(step)) => step.calls.clone(),
            _ => Vec::new(),
        }
    }

    /// The calls that run, in the order they started.
    pub fn running_calls(&self) -> Vec<CallId> {
        let calls = self.running.iter().filter_map(|of| match &of.step {
            Step::Call { call, .. } => Some(call.id),
            Step::Model | Step::Activity { .. } | Step::Command { .. } => None,
        });
        calls.collect()
    }

    pub fn acts(&self) -> &[Act] {
        &self.acts
    }

    /// What the agent told its channel, in order.
    pub fn announced(&self) -> Vec<&Announced> {
        let announced = self.acts.iter().filter_map(|act| match act {
            Act::Announced(announced) => Some(announced),
            _ => None,
        });
        announced.collect()
    }

    /// The state stored last.
    pub fn stored(&self) -> Option<&AgentState> {
        self.acts.iter().rev().find_map(|act| match act {
            Act::Stored(state) => Some(state),
            _ => None,
        })
    }

    /// How many events wait to be taken.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn runs_step(&self) -> bool {
        !self.running.is_empty()
    }

    pub fn has_ended(&self) -> bool {
        self.machine.has_ended()
    }

    /// The model's answers not asked for yet.
    pub fn answers_left(&self) -> usize {
        self.world.answers.len()
    }

    /// The step at `at` of those that run ends.
    fn finish(&mut self, at: usize) {
        let Running { step, aborted } = self.running.remove(at);
        let end = self.world.run(step, aborted, &mut self.last_call);
        let from = self.acts.len();
        self.machine.on_step_end(&mut self.state, end, &mut self.acts);
        self.finish_move(from);
        self.settle();
    }

    /// Gives the machine the first event it takes, then lets it move on by one, until a step runs
    /// or neither happens.
    fn settle(&mut self) {
        loop {
            let at = self.queue.iter().position(|event| self.machine.takes(&self.state, event));
            let event = at.and_then(|at| self.queue.remove(at));
            let taken = event.is_some();
            let from = self.acts.len();
            if let Some(event) = event {
                self.machine.on_event(&mut self.state, event, &mut self.acts);
            }
            let moved = self.machine.advance(&mut self.state, &mut self.acts);
            if taken || moved || self.acts.len() > from {
                self.finish_move(from);
            }
            if self.machine.is_stepping() || (!taken && !moved) {
                return;
            }
        }
    }

    /// Carries out the move whose acts begin at `from`, in the shell's one order: what it
    /// committed, then the agent's state stored, then what it tells, then the steps it starts and
    /// breaks off, or the run's end - so that what a cut-off leaves is where the move left it
    /// (issue 85), and whoever reacts to what is told reads the state as it is (issues 65, 405).
    fn finish_move(&mut self, from: usize) {
        let stored = Act::Stored(self.state.clone());
        let moved: Vec<Act> = self.acts.drain(from..).collect();
        let (committed, rest): (Vec<Act>, Vec<Act>) =
            moved.into_iter().partition(|act| matches!(act, Act::Committed { .. }));
        let (told, orders): (Vec<Act>, Vec<Act>) =
            rest.into_iter().partition(|act| matches!(act, Act::Announced(_)));
        self.acts.extend(committed);
        self.acts.push(stored);
        self.acts.extend(told);
        for order in &orders {
            self.carry_out(order);
        }
        self.acts.extend(orders);
    }

    /// Starts the step `order` asks for, or breaks off what it says.
    fn carry_out(&mut self, order: &Act) {
        let step = match order {
            Act::RunModel { .. } => Step::Model,
            Act::RunActivity { activity, context, .. } => {
                Step::Activity { activity: activity.clone(), context: context.clone() }
            }
            Act::RunCall { call, view, .. } => {
                Step::Call { call: call.clone(), view: Arc::clone(view) }
            }
            Act::CarryOut { command, .. } => Step::Command { command: command.clone() },
            Act::Abort(why) => {
                let of_turn =
                    self.running.iter_mut().filter(|of| !matches!(of.step, Step::Command { .. }));
                for running in of_turn {
                    running.aborted.get_or_insert(*why);
                }
                return;
            }
            Act::AbortCall(call) => {
                let of_call = self
                    .running
                    .iter_mut()
                    .find(|of| matches!(&of.step, Step::Call { call: c, .. } if c.id == *call));
                if let Some(running) = of_call {
                    running.aborted.get_or_insert(Interruption::ByUser);
                }
                return;
            }
            Act::Stored(_) | Act::Announced(_) | Act::Committed { .. } | Act::Exit => return,
        };
        self.running.push(Running { step, aborted: None });
    }
}

impl World {
    /// Plays `step`, broken off as `aborted` says; the model numbers its calls on from
    /// `last_call`.
    fn run(&mut self, step: Step, aborted: Option<Interruption>, last_call: &mut u32) -> StepEnd {
        let aborted = aborted.filter(|_| !self.ends_despite_abort);
        match (step, aborted) {
            (Step::Model | Step::Activity { .. }, Some(_)) => StepEnd::Interrupted,
            (Step::Model, None) => self.answer(last_call),
            (Step::Activity { activity, context }, None) => {
                let summary = format!("a summary of {} entries", context.len());
                let replacement = vec![Entry::Prompt(summary.clone())];
                StepEnd::ActivityDone { activity, summary, replacement }
            }
            (Step::Call { call, .. }, Some(why)) => {
                let result = CallResult::of(Outcome::Interrupted, interrupted_by(why));
                StepEnd::CallDone { call: call.id, result, staged: Vec::new(), given: Vec::new() }
            }
            (Step::Call { call, view }, None) => execute(&call, &view),
            (Step::Command { command }, _) => StepEnd::CommandDone(self.carry_out(&command)),
        }
    }

    /// The model's next answer, its calls admitted as their tools are described: waiting for a
    /// person where an approval is needed, with what they read and write.
    fn answer(&mut self, last_call: &mut u32) -> StepEnd {
        let Some(Answer { text, calls }) = self.answers.pop_front() else {
            return StepEnd::Failed("the model is unreachable".to_string());
        };
        let mut admitted = Vec::new();
        for (tool, args) in calls {
            let status = match self.approval.contains(&tool) {
                true => CallStatus::AwaitsPerson,
                false => CallStatus::Ready,
            };
            let accesses = if self.declares { accesses(&tool, &args) } else { Accesses::Unknown };
            *last_call += 1;
            admitted.push(Call { id: CallId(*last_call), tool, args, status, accesses });
        }
        StepEnd::Answered { text, calls: admitted }
    }

    /// Carries out `command`: what it staged, or why it failed.
    fn carry_out(&self, command: &str) -> Result<Vec<String>, String> {
        match self.failing_commands.iter().any(|failing| failing == command) {
            true => Err(command.to_string()),
            false => Ok(vec!["command".to_string()]),
        }
    }
}

/// Carries out `call`, which reads `view` of its turn and changes none of it. `create_plan` checks
/// the size of the plan - with those of the calls of the step accepted before it -; `note` stages
/// a note; `count_notes` tells how many the turn staged; `read` gives the agent something to read
/// (issue 389).
fn execute(call: &Call, view: &TurnView) -> StepEnd {
    let (mut staged, mut given) = (Vec::new(), Vec::new());
    let result = match (call.tool.as_str(), &call.args) {
        (CREATE_PLAN, Args::Plan(steps)) => {
            let accepted = view.calls.iter().filter(|of| of.succeeded());
            let accepted: usize = accepted
                .map(|of| match &of.args {
                    Args::Plan(steps) if of.tool == CREATE_PLAN => steps.len(),
                    _ => 0,
                })
                .sum();
            match view.plan_steps + accepted + steps.len() > MAX_PLAN_STEPS {
                true => CallResult::of(Outcome::Failed, "a plan has at most 20 steps"),
                false => CallResult::of(Outcome::Ok, "accepted"),
            }
        }
        ("note", _) => {
            staged.push("note".to_string());
            CallResult::of(Outcome::Ok, "noted")
        }
        ("count_notes", _) => {
            let notes = view.staged.iter().filter(|staged| *staged == "note").count();
            CallResult::of(Outcome::Ok, &format!("notes staged: {notes}"))
        }
        ("read", _) => {
            given.push(Entry::Noted("a page it was given to read".to_string()));
            CallResult::of(Outcome::Ok, "read")
        }
        _ => CallResult::of(Outcome::Ok, "done"),
    };
    StepEnd::CallDone { call: call.id, result, staged, given }
}

/// What a call of `tool` with `args` reads and writes, as the tools of the prototype say: the file
/// tools the file they name in the workspace `w`, `shell` the whole workspace, `search` and `read`
/// the web, the notes tools the notes, `create_plan` the turn's plan, the turn-end tools the whole
/// turn, `calculator` nothing; of any other, nothing is known.
fn accesses(tool: &str, args: &Args) -> Accesses {
    let declared = match (tool, args) {
        ("read_file", Args::Path(path)) => vec![Access::read(&format!("workspace://w/{path}"))],
        ("write_file", Args::Path(path)) => vec![Access::write(&format!("workspace://w/{path}"))],
        ("shell", _) => vec![Access::write("workspace://w/**")],
        ("search" | "read", _) => vec![Access::read("web://**")],
        ("note", _) => vec![Access::write("notes://**")],
        ("count_notes", _) => vec![Access::read("notes://**")],
        (CREATE_PLAN, _) => vec![Access::read("turn://plan"), Access::write("turn://plan")],
        ("stop" | "silence", _) => vec![Access::write("turn://**")],
        ("calculator", _) => Vec::new(),
        _ => return Accesses::Unknown,
    };
    Accesses::Declared(declared)
}

/// What a call broken off is answered with.
fn interrupted_by(why: Interruption) -> &'static str {
    match why {
        Interruption::TurnEnded => "interrupted: its turn ended",
        Interruption::Stopped => "interrupted: the channel stopped",
        Interruption::ByUser => "interrupted: a user",
    }
}
