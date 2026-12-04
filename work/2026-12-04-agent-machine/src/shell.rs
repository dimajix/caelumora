//! A deterministic shell around the agent's machine, for the prototype's scenarios: it keeps what
//! reaches the agent until the machine takes it, lends the agent's state to the step that runs,
//! and plays the world a step meets - the model, the tools, the activities, the commands.
//!
//! Where the real shell would await a step and the signals together, a scenario says when a step
//! ends (`Shell::finish_step`) and when a signal comes (`Shell::signal`), so that every order of
//! the two can be written down. While a step runs the shell holds no state to give the machine:
//! the state is the step's (`Held::Lent`), which reads it and writes none of it - what it brings
//! comes back as data, for the machine to write.

use crate::course::{Args, CREATE_PLAN, Call, CallResult, CallStatus, LoopStep, MAX_PLAN_STEPS};
use crate::course::{Outcome, ToolStep};
use crate::machine::{Act, AgentMachine, Announced, Config, Event, Interruption, Signal, StepEnd};
use crate::state::{AgentState, CallId, Entry, ThreadId, TurnId, TurnKind};
use std::collections::VecDeque;
use std::mem;

/// The shell of one agent's run.
#[derive(Debug)]
pub struct Shell {
    machine: AgentMachine,
    held: Held,
    /// What reached the agent and was not taken yet, in order.
    queue: VecDeque<Event>,
    world: World,
    acts: Vec<Act>,
    /// The last id the model gave a call.
    last_call: u32,
}

/// The agent's state: here, or lent to the step that runs.
#[derive(Debug)]
enum Held {
    Here(AgentState),
    Lent(Box<Lent>),
}

/// A step that runs, with the state lent to it, and what broke it off so far.
#[derive(Debug)]
struct Lent {
    state: AgentState,
    step: Step,
    aborted: Option<Interruption>,
}

#[derive(Debug, Clone)]
enum Step {
    Model,
    Activity(ThreadId, String),
    Call(ThreadId, CallId),
    Command,
}

/// The world a step meets, played from a script.
#[derive(Debug, Default)]
pub struct World {
    /// The model's answers, in the order it is asked; asked once more, it fails.
    pub answers: VecDeque<Answer>,
    /// The tools whose calls wait for a person's approval.
    pub approval: Vec<String>,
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
        let held = Held::Here(state);
        let queue = VecDeque::new();
        let mut shell = Self { machine, held, queue, world, acts, last_call: 1000 };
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
        let reached = self.machine.on_signal(signal, &mut self.acts);
        self.carry_out_signal(from);
        self.settle();
        reached
    }

    /// The step that runs ends, as the world plays it.
    pub fn finish_step(&mut self) {
        let Some(lent) = self.take_lent() else { return };
        let Lent { state, step, aborted } = *lent;
        let end = self.world.run(&state, step, aborted, &mut self.last_call);
        self.held = Held::Here(state);
        let from = self.acts.len();
        if let Held::Here(state) = &mut self.held {
            self.machine.on_step_end(state, end, &mut self.acts);
        }
        self.finish_move(from);
        self.settle();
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
        match &mut self.held {
            Held::Here(state) => state.lowered = true,
            Held::Lent(lent) => lent.state.lowered = true,
        }
    }

    /// The agent's state, wherever it is held.
    pub fn state(&self) -> &AgentState {
        match &self.held {
            Held::Here(state) => state,
            Held::Lent(lent) => &lent.state,
        }
    }

    /// The turn under way in `thread`.
    pub fn turn_in(&self, thread: ThreadId) -> Option<TurnId> {
        self.state().turn(thread).map(|turn| turn.id)
    }

    /// The calls of the tool step the turn in `thread` stands in.
    pub fn calls_in(&self, thread: ThreadId) -> Vec<Call> {
        let course = self.state().turn(thread).and_then(|turn| turn.course());
        match course.map(|course| &course.active().step) {
            Some(LoopStep::Tools(step)) => step.calls.clone(),
            _ => Vec::new(),
        }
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
        matches!(self.held, Held::Lent(_))
    }

    pub fn has_ended(&self) -> bool {
        self.machine.has_ended()
    }

    /// The model's answers not asked for yet.
    pub fn answers_left(&self) -> usize {
        self.world.answers.len()
    }

    /// Carries out the acts of a signal from `from` on: breaks the step that runs off.
    fn carry_out_signal(&mut self, from: usize) {
        let Held::Lent(lent) = &mut self.held else { return };
        for act in &self.acts[from..] {
            if let Act::Abort(why) = act {
                lent.aborted = Some(*why);
            }
        }
    }

    /// Gives the machine the first event it takes, then lets it move on by one, until a step runs
    /// or neither happens.
    fn settle(&mut self) {
        loop {
            let Held::Here(state) = &mut self.held else { return };
            let at = self.queue.iter().position(|event| self.machine.takes(state, event));
            let event = at.and_then(|at| self.queue.remove(at));
            let taken = event.is_some();
            let from = self.acts.len();
            if let Some(event) = event {
                self.machine.on_event(state, event, &mut self.acts);
            }
            let moved = self.machine.advance(state, &mut self.acts);
            if taken || moved || self.acts.len() > from {
                self.finish_move(from);
            }
            if self.machine.is_stepping() {
                return self.lend();
            }
            if !taken && !moved {
                return;
            }
        }
    }

    /// Carries out the move whose acts begin at `from`, in the shell's one order: what it
    /// committed, then the agent's state stored, then what it tells, then the step it runs or the
    /// run's end - so that what a cut-off leaves is where the move left it (issue 85), and whoever
    /// reacts to what is told reads the state as it is (issues 65, 405).
    fn finish_move(&mut self, from: usize) {
        let Held::Here(state) = &self.held else { return };
        let stored = Act::Stored(state.clone());
        let moved: Vec<Act> = self.acts.drain(from..).collect();
        let (committed, rest): (Vec<Act>, Vec<Act>) =
            moved.into_iter().partition(|act| matches!(act, Act::Committed { .. }));
        let (told, orders): (Vec<Act>, Vec<Act>) =
            rest.into_iter().partition(|act| matches!(act, Act::Announced(_)));
        self.acts.extend(committed);
        self.acts.push(stored);
        self.acts.extend(told);
        self.acts.extend(orders);
    }

    /// Lends the state to the step the machine asked for last.
    fn lend(&mut self) {
        let step = self.acts.iter().rev().find_map(|act| match act {
            Act::RunModel { .. } => Some(Step::Model),
            Act::RunActivity { thread, activity } => {
                Some(Step::Activity(*thread, activity.clone()))
            }
            Act::RunCall { thread, call } => Some(Step::Call(*thread, *call)),
            Act::CarryOut { .. } => Some(Step::Command),
            _ => None,
        });
        let Some(step) = step else { return };
        if let Held::Here(state) = mem::replace(&mut self.held, Held::Here(AgentState::default())) {
            let lent = Lent { state, step, aborted: None };
            self.held = Held::Lent(Box::new(lent));
        }
    }

    fn take_lent(&mut self) -> Option<Box<Lent>> {
        match mem::replace(&mut self.held, Held::Here(AgentState::default())) {
            Held::Lent(lent) => Some(lent),
            here @ Held::Here(_) => {
                self.held = here;
                None
            }
        }
    }
}

impl World {
    /// Plays `step`, which reads `state`, broken off as `aborted` says; the model numbers its calls
    /// on from `last_call`.
    fn run(
        &mut self,
        state: &AgentState,
        step: Step,
        aborted: Option<Interruption>,
        last_call: &mut u32,
    ) -> StepEnd {
        let aborted = aborted.filter(|_| !self.ends_despite_abort);
        match (step, aborted) {
            (Step::Model | Step::Activity(..), Some(_)) => StepEnd::Interrupted,
            (Step::Model, None) => self.answer(last_call),
            (Step::Activity(thread, activity), None) => {
                let entries = state.entries(thread).count();
                let summary = format!("a summary of {entries} entries");
                let replacement = vec![Entry::Prompt(summary.clone())];
                StepEnd::ActivityDone { activity, summary, replacement }
            }
            (Step::Call(_, call), Some(why)) => {
                let result = CallResult::of(Outcome::Interrupted, interrupted_by(why));
                StepEnd::CallDone { call, result, staged: Vec::new(), given: Vec::new() }
            }
            (Step::Call(thread, call), None) => execute(state, thread, call),
            (Step::Command, _) => StepEnd::CommandDone(self.carry_out(state)),
        }
    }

    /// The model's next answer, its calls admitted - waiting for a person where their tool needs
    /// an approval.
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
            *last_call += 1;
            admitted.push(Call { id: CallId(*last_call), tool, args, status });
        }
        StepEnd::Answered { text, calls: admitted }
    }

    /// Carries out the command of the command turn in `state`: what it staged, or why it failed.
    fn carry_out(&self, state: &AgentState) -> Result<Vec<String>, String> {
        let command = state.threads.values().find_map(|part| match &part.turn.as_ref()?.kind {
            TurnKind::Command { command } => Some(command.clone()),
            TurnKind::Answer { .. } => None,
        });
        match command {
            Some(command) if self.failing_commands.contains(&command) => Err(command),
            Some(_) => Ok(vec!["command".to_string()]),
            None => Err("no command".to_string()),
        }
    }
}

/// The tool step the turn in `thread` stands in, if it does.
fn tool_step(state: &AgentState, thread: ThreadId) -> Option<&ToolStep> {
    let course = state.turn(thread)?.course()?;
    match &course.active().step {
        LoopStep::Tools(step) => Some(step),
        LoopStep::CallModel | LoopStep::Activity => None,
    }
}

/// Carries out the call `call` of the turn in `thread`, which reads the turn and changes none of
/// it. `create_plan` checks the size of the plan - with those of the calls of the step accepted
/// before it -; `note` stages a note; `count_notes` tells how many the turn staged; `read` gives
/// the agent something to read (issue 389).
fn execute(state: &AgentState, thread: ThreadId, call: CallId) -> StepEnd {
    let step = tool_step(state, thread);
    let of = step.and_then(|step| step.calls.iter().find(|of| of.id == call));
    let Some(of) = of else {
        let result = CallResult::of(Outcome::Failed, "no such call");
        return StepEnd::CallDone { call, result, staged: Vec::new(), given: Vec::new() };
    };
    let (mut staged, mut given) = (Vec::new(), Vec::new());
    let result = match (of.tool.as_str(), &of.args) {
        (CREATE_PLAN, Args::Plan(steps)) => {
            let in_play = state.turn(thread).and_then(|turn| turn.course());
            let in_play = in_play.map_or(0, |course| course.plan_steps());
            let accepted = step.iter().flat_map(|step| &step.calls).filter(|of| of.succeeded());
            let accepted: usize = accepted
                .map(|of| match &of.args {
                    Args::Plan(steps) if of.tool == CREATE_PLAN => steps.len(),
                    _ => 0,
                })
                .sum();
            match in_play + accepted + steps.len() > MAX_PLAN_STEPS {
                true => CallResult::of(Outcome::Failed, "a plan has at most 20 steps"),
                false => CallResult::of(Outcome::Ok, "accepted"),
            }
        }
        ("note", _) => {
            staged.push("note".to_string());
            CallResult::of(Outcome::Ok, "noted")
        }
        ("count_notes", _) => {
            let turn = state.turn(thread);
            let notes = turn.map_or(0, |turn| turn.staged.iter().filter(|s| *s == "note").count());
            CallResult::of(Outcome::Ok, &format!("notes staged: {notes}"))
        }
        ("read", _) => {
            given.push(Entry::Noted("a page it was given to read".to_string()));
            CallResult::of(Outcome::Ok, "read")
        }
        _ => CallResult::of(Outcome::Ok, "done"),
    };
    StepEnd::CallDone { call, result, staged, given }
}

/// What a call broken off is answered with.
fn interrupted_by(why: Interruption) -> &'static str {
    match why {
        Interruption::TurnEnded => "interrupted: its turn ended",
        Interruption::Stopped => "interrupted: the channel stopped",
        Interruption::ByUser => "interrupted: a user",
    }
}
