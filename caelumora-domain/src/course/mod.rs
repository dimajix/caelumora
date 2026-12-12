//! What kind of turn an agent's turn is and how it goes (`TurnKind`): a command, or an answer
//! with its course (`Course`, issue 668) - the plain loop of model calls and tools, a plan worked
//! through step by step, each holding its own part of the turn's stored state, or a person's call
//! (`CallStep`, issue 645) - and how it ends once that is decided (`Ending`).
//!
//! A loop stands at the step that comes next and goes on by transitions of its own (`Loop`, issue
//! 688), the calls of its tool step by theirs (`ToolStep`, issue 687), and the course by its own as
//! a step ends (issue 688): a plan adopted as a successful call asks (`Steering`), the next step of
//! a plan, the turn's end asked for. The course does nothing to its turn: it returns what happened
//! (`CourseEvent`) for the turn to place and tell, the texts of its plan worded by whoever hands
//! them in. It is kept with the turn, so that a turn resumes where it stood after a restart (issue
//! 85).

mod call;
mod tool_step;
mod turn_loop;

pub use call::CallStep;
pub use tool_step::{AfterStep, ToolStep, TurnEnd, Unrun, UnrunResults};
pub use turn_loop::{Loop, LoopStep, MAX_MODEL_CALLS};

use crate::actor::ActorState;
use crate::message::MessageId;
use crate::plan::{Plan, PlanProgress};
use crate::prompt_catalogue::PromptError;
use crate::tool::ToolCallState;
use crate::turn::CommandRequest;
use serde::{Deserialize, Serialize};
use std::mem;

/// The two kinds of turn (issue 269): an answer, which works towards it by its course, or a
/// command carried out, without a model or tools.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TurnKind {
    /// It answers: how it works towards its answer, and how it ends once that is decided - kept,
    /// so that a turn cut off between deciding its end and being taken over is ended as it
    /// resumes.
    Answer {
        course: Course,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ending: Option<Ending>,
    },
    /// It carries out the command it was asked for; never resumed.
    Command { command: CommandRequest },
}

/// How an answering turn ends, once decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Ending {
    /// Its answer is done; the agent lands as `then` says.
    Done { then: Landing },
    /// It was cancelled: taken over as it stands.
    Cancelled,
    /// Its answer was asked for again (issue 235): it is given up, and a turn of its own answers
    /// instead - decided as the request came, carried out once no step of it runs (issue 667).
    Retried,
}

impl Ending {
    /// Whether it ends the turn short of its answer - cancelled, or asked for again -, as a signal
    /// decides: taken over before its answer is done, or given up.
    pub fn is_cut_short(self) -> bool {
        matches!(self, Ending::Cancelled | Ending::Retried)
    }
}

/// Where the agent lands after a turn whose answer is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Landing {
    /// Awake: it waits idle for what comes.
    Awake,
    /// Asleep, as a turn-end tool asks (`stop`, `bye`): it answers nothing until it is woken.
    Asleep,
}

/// What a successful call asks of its turn's course (issue 668): to adopt a plan, or to end the
/// turn with its step - kept with the call's result (`ToolCallResult::steering`), which the
/// course reads as the step is collected, after a restart too. Only what a tool's output asks
/// (`ToolOutput::steer`), never what a call is named.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Steering {
    /// A plan proposed: adopted as the turn's, or added to the plan in play.
    Plan(Plan),
    /// The turn ends with its step; the agent lands as `then` says.
    End { then: Landing },
}

/// How an answering turn works towards its answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Course {
    /// Model calls and tools, until an answer without calls.
    Loop(Loop),
    /// A plan worked through: each of its steps, and then its final answer, a loop of its own
    /// (`inner`), so that each may call the model as often as a turn (issue 412).
    Plan { plan: Plan, at: PlanProgress, inner: Loop },
    /// A person's call of one of the agent's operations (issue 645): one tool step holding the
    /// call, run as a model's calls are, and then the turn's end - its model is never asked.
    Call { step: CallStep },
}

/// What happened in a course as it went on (issue 688), in order, for its turn to place and tell:
/// the course does nothing to its turn itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CourseEvent {
    /// The step at `step_index` of its plan of `total_steps` is finished.
    StepFinished { step_index: usize, total_steps: usize, description: String },
    /// The step at `step_index` of its plan of `total_steps` begins, the model to be given
    /// `instruction` for it.
    StepStarted { step_index: usize, total_steps: usize, description: String, instruction: String },
    /// Every step of its plan is done: its final answer, which is no step, begins, the model to be
    /// given `instruction` for it.
    Finalizing { instruction: String },
    /// The turn ends with its step; the agent lands as `then` says.
    Ends { then: Landing },
}

impl Default for TurnKind {
    fn default() -> Self {
        TurnKind::Answer { course: Course::default(), ending: None }
    }
}

impl Default for Course {
    fn default() -> Self {
        Course::Loop(Loop::default())
    }
}

impl Course {
    /// The course of a person's call, being made.
    pub fn call() -> Self {
        Course::Call { step: CallStep::Making }
    }

    /// The loop that runs now: the plain loop, or that of the plan's step or final answer; `None`
    /// for a person's call, which runs no loop.
    pub fn running_loop(&self) -> Option<&Loop> {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => Some(inner),
            Course::Call { .. } => None,
        }
    }

    /// The loop that runs now, to change.
    pub fn running_loop_mut(&mut self) -> Option<&mut Loop> {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => Some(inner),
            Course::Call { .. } => None,
        }
    }

    /// Whether it is a person's call (`Call`): no model is asked, and the turn ends with its one
    /// tool step.
    pub fn is_call(&self) -> bool {
        matches!(self, Course::Call { .. })
    }

    /// Whether it is a person's call still being made (`CallStep::Making`): as its turn goes on,
    /// the step that makes it was cut off - by a stop, or a restart - before it brought the call's
    /// tool step. Its turn is given up as it is found so: the call is not made again.
    pub fn is_call_cut_off(&self) -> bool {
        matches!(self, Course::Call { step: CallStep::Making })
    }

    /// Whether what the turn says now is internal: a step of a plan, not its final answer - kept
    /// in the transcript, heard by no other participant, and no part of the answer.
    pub fn internal(&self) -> bool {
        matches!(self, Course::Plan { at: PlanProgress::Step(_), .. })
    }

    /// The plan in play and where it stands, if any.
    pub fn plan(&self) -> Option<(&Plan, PlanProgress)> {
        match self {
            Course::Loop(_) | Course::Call { .. } => None,
            Course::Plan { plan, at, .. } => Some((plan, *at)),
        }
    }

    /// The tool step it stands in, if it does: its loop's, or its call's.
    pub fn tool_step(&self) -> Option<&ToolStep> {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner.tool_step(),
            Course::Call { step } => step.tool_step(),
        }
    }

    /// The tool step it stands in, if it does, to change.
    pub fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner.tool_step_mut(),
            Course::Call { step } => step.tool_step_mut(),
        }
    }

    /// Stands in a tool step of `calls`, which the message `message` carries: those of the model's
    /// last answer, or a person's call being made. Without calls it stands where it stood.
    pub fn enter_tools(&mut self, message: MessageId, calls: Vec<ToolCallState>) {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner.enter_tools(message, calls),
            Course::Call { step } => step.enter_tools(message, calls),
        }
    }

    /// Takes its tool step out once every call has its result: its loop asks the model next, a
    /// call is made. `None`, and nothing changed, while a call has none yet, and in another step.
    pub fn take_tools(&mut self) -> Option<ToolStep> {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner.take_tools(),
            Course::Call { step } => step.take_tools(),
        }
    }

    /// Where its turn stands: the step of its loop, or of its call.
    pub fn standing(&self) -> ActorState {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner.standing(),
            Course::Call { step } => step.standing(),
        }
    }

    /// The model answered without calls: the plain loop's answer, or the plan's final answer,
    /// ends the turn (`CourseEvent::Ends`); a step of the plan in play is finished, and the next
    /// one begins, or the final answer (`advance`). `instruct` words the instruction for the plan
    /// where it stands then. Returns what happened, in order.
    ///
    /// # Errors
    /// `PromptError` if the instruction cannot be worded; nothing changes then.
    pub fn answered(
        &mut self,
        instruct: impl Fn(&Plan, PlanProgress) -> Result<String, PromptError>,
    ) -> Result<Vec<CourseEvent>, PromptError> {
        let Course::Plan { plan, at: PlanProgress::Step(step_index), .. } = self else {
            return Ok(vec![CourseEvent::Ends { then: Landing::Awake }]);
        };
        let step_index = *step_index;
        let description = plan.steps.get(step_index).map(|s| s.description.clone());
        let finished = CourseEvent::StepFinished {
            step_index,
            total_steps: plan.steps.len(),
            description: description.unwrap_or_default(),
        };
        let started = self.advance(step_index + 1, &instruct)?;
        Ok([finished].into_iter().chain(started).collect())
    }

    /// A tool step of `calls` was collected: what its successful calls ask of the course
    /// (`ToolCallResult::steering`) is taken, in their order - a plan adopted, or steps added to
    /// the plan in play (`adopt`) -, then the turn ends as the last call that ends it says. A
    /// person's call (`Call`) ends the turn with its step, the agent landing where it stood: no
    /// call a person may invoke steers a course (`Invokers`). `instruct` words the instruction
    /// for a plan where it stands. Returns what happened, in order.
    ///
    /// # Errors
    /// `PromptError` if an instruction cannot be worded; nothing changes then - no plan adopted,
    /// none extended.
    pub fn collected(
        &mut self,
        calls: &[ToolCallState],
        instruct: impl Fn(&Plan, PlanProgress) -> Result<String, PromptError>,
    ) -> Result<Vec<CourseEvent>, PromptError> {
        if self.is_call() {
            return Ok(vec![CourseEvent::Ends { then: Landing::Awake }]);
        }
        let mut course = self.clone();
        let mut events = Vec::new();
        let mut ends = None;
        for call in calls {
            match steering(call) {
                Some(Steering::Plan(plan)) => events.extend(course.adopt(plan.clone(), &instruct)?),
                Some(Steering::End { then }) => ends = Some(*then),
                None => {}
            }
        }
        events.extend(ends.map(|then| CourseEvent::Ends { then }));
        *self = course;
        Ok(events)
    }

    /// How many steps its plan has once its loop's tool step is collected - those of the plan in
    /// play and those the calls of the step propose, which it adopts then -, `None` where there
    /// is none in play and none proposed: what a further `create_plan` call checks the size of a
    /// plan by (issue 412).
    pub fn planned_steps(&self) -> Option<usize> {
        let in_play = self.plan().map(|(plan, _)| plan.steps.len());
        let calls = self.tool_step().map(ToolStep::calls).unwrap_or_default();
        let proposed = calls.iter().filter_map(|call| match steering(call) {
            Some(Steering::Plan(plan)) => Some(plan.steps.len()),
            _ => None,
        });
        let mut planned = in_play.into_iter().chain(proposed).peekable();
        planned.peek()?;
        Some(planned.sum())
    }

    /// Adopts `proposed`: as the plan of the plain loop, beginning with its first step, or as
    /// steps added to the plan in play, its summary the new one - worked on at once if it was
    /// finalizing, else once the step under way is finished.
    fn adopt(
        &mut self,
        proposed: Plan,
        instruct: &impl Fn(&Plan, PlanProgress) -> Result<String, PromptError>,
    ) -> Result<Option<CourseEvent>, PromptError> {
        match self {
            // No call a person may invoke steers a course (`collected`).
            Course::Call { .. } => Ok(None),
            Course::Loop(_) => {
                let (event, at) = going_on(&proposed, 0, instruct)?;
                *self = Course::Plan { plan: proposed, at, inner: Loop::default() };
                Ok(Some(event))
            }
            Course::Plan { plan, at, .. } => {
                let start = plan.steps.len();
                plan.summary = proposed.summary;
                plan.steps.extend(proposed.steps);
                match at {
                    PlanProgress::Finalizing => self.advance(start, instruct),
                    PlanProgress::Step(_) => Ok(None),
                }
            }
        }
    }

    /// Moves its plan on to step `next`, or to its final answer with no such step (an empty plan
    /// finalizes at once): each runs a loop of its own, which may call the model as often as a
    /// turn without a plan (issue 412). Without a plan nothing happens.
    ///
    /// # Errors
    /// `PromptError` if the instruction cannot be worded; nothing changes then.
    fn advance(
        &mut self,
        next: usize,
        instruct: &impl Fn(&Plan, PlanProgress) -> Result<String, PromptError>,
    ) -> Result<Option<CourseEvent>, PromptError> {
        let Course::Plan { plan, at, inner } = self else { return Ok(None) };
        let (event, progress) = going_on(plan, next, instruct)?;
        *at = progress;
        mem::take(inner);
        Ok(Some(event))
    }
}

/// Where `plan` goes on to as it moves on to step `next` - that step, or its final answer with no
/// such step -, and what happens then, its instruction worded by `instruct`.
///
/// # Errors
/// `PromptError` if the instruction cannot be worded.
fn going_on(
    plan: &Plan,
    next: usize,
    instruct: &impl Fn(&Plan, PlanProgress) -> Result<String, PromptError>,
) -> Result<(CourseEvent, PlanProgress), PromptError> {
    let Some(step) = plan.steps.get(next) else {
        let instruction = instruct(plan, PlanProgress::Finalizing)?;
        return Ok((CourseEvent::Finalizing { instruction }, PlanProgress::Finalizing));
    };
    let at = PlanProgress::Step(next);
    let event = CourseEvent::StepStarted {
        step_index: next,
        total_steps: plan.steps.len(),
        description: step.description.clone(),
        instruction: instruct(plan, at)?,
    };
    Ok((event, at))
}

/// What `call` asks of the course, if it ended asking anything: only a call that succeeded does
/// (`ToolExecutor`).
fn steering(call: &ToolCallState) -> Option<&Steering> {
    call.result()?.steering.as_ref()
}

impl TurnKind {
    /// Where a turn of this kind stands, as its agent tells it while the turn runs (`ActorState`),
    /// derived from what the turn keeps: carrying out a command, or the step of its course - also
    /// once its end is decided, which is no step of its own (issue 667). An activity carried out
    /// is no step it keeps: the agent is busy while it runs (`Doing::standing`, issue 688).
    pub fn standing(&self) -> ActorState {
        match self {
            TurnKind::Command { .. } => ActorState::CarryingOutCommand,
            TurnKind::Answer { course, .. } => course.standing(),
        }
    }
}

/// Turns standing in a tool step, and calls asking something of the course, for the tests of this
/// crate and of others.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::{Course, Loop, Steering, TurnKind};
    use crate::confidentiality::Classification;
    use crate::message::MessageId;
    use crate::plan::{Plan, PlanId, PlanStep};
    use crate::tool::testing::make_named_call;
    use crate::tool::{ToolCallResult, ToolCallState, ToolResultStatus};

    /// An answering turn whose plain loop stands in a tool step of `calls`, carried by a message
    /// of its own, nothing put aside.
    pub fn in_tools(calls: Vec<ToolCallState>) -> TurnKind {
        let mut inner = Loop::default();
        inner.enter_tools(MessageId::new(), calls);
        TurnKind::Answer { course: Course::Loop(inner), ending: None }
    }

    /// The call `name`, which succeeded asking `steering` of its course.
    pub fn asking(name: &str, steering: Option<Steering>) -> ToolCallState {
        let call = make_named_call(name);
        let result = ToolCallResult::of(
            &call,
            ToolResultStatus::Ok,
            String::new(),
            Classification::default(),
        );
        ToolCallState::answered(call, ToolCallResult { steering, ..result })
    }

    /// A successful call of `create_plan` proposing a plan of `steps`.
    pub fn proposing(steps: &[&str]) -> ToolCallState {
        let steps = steps.iter().map(|d| PlanStep { description: d.to_string() }).collect();
        let plan = Plan { id: PlanId::new(), summary: "do the thing".to_string(), steps };
        asking("create_plan", Some(Steering::Plan(plan)))
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{asking, in_tools, proposing};
    use super::*;
    use crate::message::MessageId;
    use crate::plan::PlanId;
    use crate::tool::testing::{
        make_finished_call, make_ready_call, make_running_call, make_waiting_call,
    };

    #[test]
    fn where_a_turn_stands_is_derived_from_what_it_keeps() {
        assert_eq!(TurnKind::default().standing(), ActorState::Planning);
        assert_eq!(in_tools(vec![make_ready_call("run")]).standing(), ActorState::ExecutingTools);
        assert_eq!(
            in_tools(vec![make_finished_call("ran")]).standing(),
            ActorState::ExecutingTools
        );
        assert_eq!(
            in_tools(vec![make_waiting_call("ask"), make_ready_call("run")]).standing(),
            ActorState::WaitingForUser
        );
        let calls =
            vec![make_finished_call("ran"), make_running_call("run"), make_waiting_call("ask")];
        assert_eq!(in_tools(calls).standing(), ActorState::ExecutingTools, "a call that runs");
        let ending = |ending| TurnKind::Answer { course: Course::default(), ending: Some(ending) };
        let decided = [Ending::Done { then: Landing::Asleep }, Ending::Cancelled, Ending::Retried];
        for decided in decided {
            assert_eq!(ending(decided).standing(), ActorState::Planning, "its end is no step");
        }
    }

    /// Issue 645: a person's call asks no model - before its tool step it is being made, and
    /// found so it was cut off -, and its step ends its turn, the agent landing where it stood,
    /// whatever its calls ask of the course: it never adopts a plan.
    #[test]
    fn a_persons_call_asks_no_model_and_ends_with_its_step() {
        let mut course = Course::call();
        let kind = TurnKind::Answer { course: course.clone(), ending: None };
        assert_eq!(kind.standing(), ActorState::ExecutingTools);
        assert!(course.is_call_cut_off(), "no call made");
        course.enter_tools(MessageId::new(), vec![make_finished_call("ran")]);
        assert!(!course.is_call_cut_off() && course.running_loop().is_none(), "made, no loop");
        assert!(course.take_tools().is_some());
        assert!(!course.is_call_cut_off(), "collected, it was made");
        let asked =
            [proposing(&["first"]), asking("bye", Some(Steering::End { then: Landing::Asleep }))];
        let events = course.collected(&asked, instruct).unwrap();
        assert_eq!(events, [CourseEvent::Ends { then: Landing::Awake }]);
        assert!(course.is_call() && course.plan().is_none(), "no plan adopted");
        assert_eq!(
            course
                .adopt(
                    Plan { id: PlanId::new(), summary: String::new(), steps: Vec::new() },
                    &instruct
                )
                .unwrap(),
            None
        );
        assert!(course.is_call(), "nor by adopting one");
        assert!(!Course::default().is_call_cut_off(), "the model's loop");
    }

    #[test]
    fn only_a_step_of_a_plan_is_internal() {
        let plan = Plan { id: PlanId::new(), summary: String::new(), steps: Vec::new() };
        let plan = |at| Course::Plan { plan: plan.clone(), at, inner: Loop::default() };
        assert!(plan(PlanProgress::Step(0)).internal());
        assert!(!plan(PlanProgress::Finalizing).internal(), "its final answer is the answer");
        assert!(!Course::default().internal());
    }

    /// Words an instruction by where the plan stands, as the tests read it.
    fn instruct(plan: &Plan, at: PlanProgress) -> Result<String, PromptError> {
        Ok(format!("{at:?} of {}", plan.steps.len()))
    }

    /// Words no instruction.
    fn cannot(_: &Plan, _: PlanProgress) -> Result<String, PromptError> {
        Err(PromptError::VariantNamed("none".to_string()))
    }

    /// Where the plan of `course` stands, if it has one.
    fn at(course: &Course) -> Option<PlanProgress> {
        course.plan().map(|(_, at)| at)
    }

    /// The loop of `course` that runs now; it answers by a model.
    fn running(course: &Course) -> &Loop {
        course.running_loop().expect("a loop")
    }

    #[test]
    fn a_plan_adopted_begins_with_its_first_step_and_an_answer_moves_it_to_the_next() {
        let mut course = Course::default();
        let events = course.collected(&[proposing(&["first", "second"])], instruct).unwrap();
        let started = CourseEvent::StepStarted {
            step_index: 0,
            total_steps: 2,
            description: "first".to_string(),
            instruction: "Step(0) of 2".to_string(),
        };
        assert_eq!(events, [started]);
        assert!(course.internal(), "a step of a plan is internal");

        let events = course.answered(instruct).unwrap();
        let finished = CourseEvent::StepFinished {
            step_index: 0,
            total_steps: 2,
            description: "first".to_string(),
        };
        let started = CourseEvent::StepStarted {
            step_index: 1,
            total_steps: 2,
            description: "second".to_string(),
            instruction: "Step(1) of 2".to_string(),
        };
        assert_eq!(events, [finished, started]);
        assert_eq!(at(&course), Some(PlanProgress::Step(1)));
    }

    #[test]
    fn a_plan_finalizes_once_its_steps_are_done_and_its_final_answer_ends_the_turn() {
        let ends = [CourseEvent::Ends { then: Landing::Awake }];
        assert_eq!(Course::default().answered(instruct).unwrap(), ends, "the plain loop's answer");

        let mut course = Course::default();
        course.collected(&[proposing(&["only"])], instruct).unwrap();
        let finished = CourseEvent::StepFinished {
            step_index: 0,
            total_steps: 1,
            description: "only".to_string(),
        };
        let finalizing = CourseEvent::Finalizing { instruction: "Finalizing of 1".to_string() };
        let events = course.answered(instruct).unwrap();
        assert_eq!(events, [finished, finalizing], "finalizing is no step");
        assert_eq!(at(&course), Some(PlanProgress::Finalizing));
        assert!(!course.internal(), "the final answer is not internal");
        assert_eq!(course.answered(instruct).unwrap(), ends, "the plan is over");
    }

    #[test]
    fn an_empty_plan_finalizes_at_once() {
        let mut course = Course::default();
        let events = course.collected(&[proposing(&[])], instruct).unwrap();
        assert_eq!(
            events,
            [CourseEvent::Finalizing { instruction: "Finalizing of 0".to_string() }]
        );
        assert_eq!(at(&course), Some(PlanProgress::Finalizing));
    }

    #[test]
    fn each_step_of_a_plan_and_its_final_answer_runs_a_loop_of_its_own() {
        let use_up = |course: &mut Course| {
            let inner = course.running_loop_mut().expect("a loop");
            while inner.may_call_model() {
                inner.count_model_call();
            }
            inner.try_activity("compaction");
        };
        let mut course = Course::default();
        use_up(&mut course);
        course.collected(&[proposing(&["first", "second"])], instruct).unwrap();
        assert!(running(&course).may_call_model(), "the first step calls on its own");
        use_up(&mut course);
        course.answered(instruct).unwrap();
        let second = running(&course);
        assert!(second.may_call_model(), "so does the second");
        assert!(!second.tried("compaction"), "and its activities may be tried again");
        use_up(&mut course);
        course.answered(instruct).unwrap();
        assert_eq!(at(&course), Some(PlanProgress::Finalizing));
        assert!(running(&course).may_call_model(), "and the final answer");
    }

    /// Issue 668: the course takes what the calls asked of it, never what they are named - a call
    /// named `stop` that asks nothing ends nothing; the last call that ends the turn says how,
    /// after every plan they propose.
    #[test]
    fn the_course_takes_what_the_calls_ask_of_it_not_their_names() {
        let mut course = Course::default();
        let named_so = [asking("stop", None), asking("create_plan", None)];
        assert!(course.collected(&named_so, instruct).unwrap().is_empty());
        assert!(course.plan().is_none(), "nothing asked of the course");

        let asleep = asking("bye", Some(Steering::End { then: Landing::Asleep }));
        let awake = asking("silence", Some(Steering::End { then: Landing::Awake }));
        let calls = [awake, proposing(&["first"]), asleep, proposing(&["second"])];
        let events = course.collected(&calls, instruct).unwrap();
        assert!(
            matches!(
                &events[..],
                [
                    CourseEvent::StepStarted { step_index: 0, total_steps: 1, .. },
                    CourseEvent::Ends { then: Landing::Asleep }
                ]
            ),
            "the plan adopted as proposed first, the second added, then one end: {events:?}"
        );
        assert_eq!(course.plan().map(|(plan, _)| plan.steps.len()), Some(2));
    }

    #[test]
    fn steps_proposed_again_are_added_and_worked_on_once_the_plan_was_finalizing() {
        let mut course = Course::default();
        course.collected(&[proposing(&["first"])], instruct).unwrap();
        let added = course.collected(&[proposing(&["second"])], instruct).unwrap();
        assert!(added.is_empty(), "added while a step is under way");
        assert_eq!(course.plan().map(|(plan, _)| plan.steps.len()), Some(2));
        assert_eq!(at(&course), Some(PlanProgress::Step(0)), "the step under way goes on");
        course.answered(instruct).unwrap();
        course.answered(instruct).unwrap();
        assert_eq!(at(&course), Some(PlanProgress::Finalizing));

        let events = course.collected(&[proposing(&["third"])], instruct).unwrap();
        assert_eq!(at(&course), Some(PlanProgress::Step(2)), "worked on rather than dropped");
        let started = CourseEvent::StepStarted {
            step_index: 2,
            total_steps: 3,
            description: "third".to_string(),
            instruction: "Step(2) of 3".to_string(),
        };
        assert_eq!(events, [started], "worded for the plan as it is now");
    }

    /// An empty plan proposed while the plan finalizes adds no step: the final answer begins again,
    /// with a loop of its own, the instruction to write it given again.
    #[test]
    fn an_empty_plan_proposed_while_finalizing_finalizes_again() {
        let mut course = Course::default();
        course.collected(&[proposing(&[])], instruct).unwrap();
        course.running_loop_mut().expect("a loop").count_model_call();
        let events = course.collected(&[proposing(&[])], instruct).unwrap();
        let finalizing = CourseEvent::Finalizing { instruction: "Finalizing of 0".to_string() };
        assert_eq!(events, [finalizing]);
        assert_eq!(at(&course), Some(PlanProgress::Finalizing));
        (1..MAX_MODEL_CALLS).for_each(|_| course.running_loop_mut().unwrap().count_model_call());
        assert!(running(&course).may_call_model(), "with a loop of its own");
    }

    /// Issue 688: a plan is worded before the course changes - a plan adopted, steps added to one
    /// that was finalizing, the next step begun.
    #[test]
    fn nothing_changes_where_an_instruction_cannot_be_worded() {
        let mut course = Course::default();
        assert!(course.collected(&[proposing(&["first"])], cannot).is_err());
        assert!(course.plan().is_none(), "no plan adopted");

        course.collected(&[proposing(&["first"])], instruct).unwrap();
        assert!(course.answered(cannot).is_err());
        assert_eq!(at(&course), Some(PlanProgress::Step(0)), "the step goes on");
        course.answered(instruct).unwrap();
        let calls =
            [proposing(&["second"]), asking("bye", Some(Steering::End { then: Landing::Asleep }))];
        assert!(course.collected(&calls, cannot).is_err());
        assert_eq!(course.plan().map(|(plan, _)| plan.steps.len()), Some(1), "none added");
        assert_eq!(at(&course), Some(PlanProgress::Finalizing));
    }

    #[test]
    fn the_steps_planned_count_the_plan_in_play_and_what_the_step_proposes() {
        let in_step = |course: &mut Course, calls: Vec<ToolCallState>| {
            course.enter_tools(MessageId::new(), calls);
        };
        let mut course = Course::default();
        assert_eq!(course.planned_steps(), None, "no plan");
        in_step(&mut course, vec![proposing(&[]), make_ready_call("run")]);
        assert_eq!(course.planned_steps(), Some(0), "an empty plan proposed is a plan");

        let mut course = Course::default();
        course.collected(&[proposing(&["first", "second"])], instruct).unwrap();
        in_step(&mut course, vec![proposing(&["third"]), make_ready_call("run")]);
        assert_eq!(
            course.planned_steps(),
            Some(3),
            "the plan's and what a call of the step proposes"
        );
    }
}
