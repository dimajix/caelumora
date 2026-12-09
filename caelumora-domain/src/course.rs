//! What kind of turn an agent's turn is and how it goes (`TurnKind`): a command, or an answer
//! with its course (`Course`, issue 668) - the plain loop of model calls and tools, or a plan
//! worked through step by step, each holding its own part of the turn's stored state - and how it
//! ends once that is decided (`Ending`).
//!
//! A loop stands at the step that comes next (`LoopStep`): the model is to be asked, an activity
//! due is to be carried out first (issue 284), or the calls of the model's last answer are to run,
//! wait for a person, or are to be collected (`ToolStep`). What a successful call asks of the
//! course is its `Steering`. What the course does as a step ends - a plan adopted, the next step of
//! a plan, the turn's end asked for - is the agent's (`caelumora_agents::turn`); what is kept of it
//! is here, so that a turn resumes where it stood after a restart (issue 85).

use crate::actor::ActorState;
use crate::context::KnowledgeRef;
use crate::message::{Message, MessageId};
use crate::plan::{Plan, PlanProgress};
use crate::tool::{ToolCallState, ToolCallStatus};
use crate::transcript::TranscriptEntry;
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
}

/// A loop of model calls and tools - the plain loop, or that of a plan's step or of its final
/// answer: what it counted since it began, and the step that comes next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Loop {
    /// How often it asked its model (issues 157, 411).
    pub model_calls: u32,
    /// The activities it tried since its last model call, each by the id of the component that
    /// does it (issues 284, 464): each is tried once before a call, not again when it changed
    /// nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub activities_tried: Vec<String>,
    pub step: LoopStep,
}

/// Where a loop stands: the step that comes next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoopStep {
    /// The model is to be asked - after any activity due.
    #[default]
    CallModel,
    /// An activity due is to be carried out before the model is asked (issue 284).
    Activity,
    /// The calls of the model's last answer: to run, waiting for a person, or with their results.
    Tools(ToolStep),
}

/// A tool step (issue 83): the calls of the model's last answer, with their approvals and
/// results, and what came to the turn while they had no results yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStep {
    /// The message of the turn that carries the calls (issue 557): what a call that opens a thread
    /// hangs it at.
    pub message: MessageId,
    pub calls: Vec<ToolCallState>,
    /// What came to the turn while its calls had no results, in order: written after the step's
    /// tool message, since nothing may stand between calls and their results (issue 389).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after_step: Vec<AfterStep>,
}

/// What came to a turn while the calls of its step ran, put aside to be written after the step's
/// tool message (`ToolStep::after_step`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AfterStep {
    /// A message it was given to read, with the knowledge it is, if it is
    /// knowledge (`AgentChannelState::given`, issue 389).
    Given { message: Message, knowledge: Option<KnowledgeRef> },
    /// A brief it was given (`AgentChannelState::given_brief`, issue 619) - none is known to come
    /// during a step, which the delegation's order of briefs rules out.
    Brief { message: Message },
    /// Who joined or left, as the transcript notes it (`AgentChannelState::note_announced`, issues
    /// 408, 482), or a change of a message of the whole channel
    /// (`AgentChannelState::record_change`, issue 602).
    Noted { entry: TranscriptEntry },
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

impl Loop {
    /// Takes its tool step out, the loop asking the model next; `None`, and nothing changed, in
    /// another step.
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

impl Course {
    /// The loop that runs now: the plain loop, or that of the plan's step or final answer.
    pub fn active(&self) -> &Loop {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner,
        }
    }

    /// The loop that runs now, to change.
    pub fn active_mut(&mut self) -> &mut Loop {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner,
        }
    }

    /// Whether what the turn says now is internal: a step of a plan, not its final answer - kept
    /// in the transcript, heard by no other participant, and no part of the answer.
    pub fn internal(&self) -> bool {
        matches!(self, Course::Plan { at: PlanProgress::Step(_), .. })
    }

    /// The plan in play and where it stands, if any.
    pub fn plan(&self) -> Option<(&Plan, PlanProgress)> {
        match self {
            Course::Loop(_) => None,
            Course::Plan { plan, at, .. } => Some((plan, *at)),
        }
    }

    /// The tool step its loop stands in, if it does.
    pub fn tool_step(&self) -> Option<&ToolStep> {
        match &self.active().step {
            LoopStep::Tools(step) => Some(step),
            LoopStep::CallModel | LoopStep::Activity => None,
        }
    }

    /// The tool step its loop stands in, if it does, to change.
    pub fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        match &mut self.active_mut().step {
            LoopStep::Tools(step) => Some(step),
            LoopStep::CallModel | LoopStep::Activity => None,
        }
    }
}

impl ToolStep {
    /// The step of `calls`, carried by `message`, with nothing put aside yet.
    pub fn new(message: MessageId, calls: Vec<ToolCallState>) -> Self {
        Self { message, calls, after_step: Vec::new() }
    }

    /// The calls that may run now, each with its place in the step, in the order the model made
    /// them: those still to run whose every earlier call they conflict with has ended - neither
    /// running, nor still to run, nor waiting for a person (`ToolCallState::accesses`). What the
    /// model asks for in one answer may count on the order of the calls' effects, so no call runs
    /// before an earlier one it conflicts with; a call of which nothing is known conflicts with
    /// every call (issue 667).
    pub fn runnable(&self) -> impl Iterator<Item = (usize, &ToolCallState)> {
        let calls = &self.calls;
        let free = move |(at, call): &(usize, &ToolCallState)| {
            let ready = matches!(call.status, ToolCallStatus::Ready { .. });
            let blocked = calls[..*at].iter().any(|earlier| {
                !earlier.is_finished() && earlier.accesses.conflicts(&call.accesses)
            });
            ready && !blocked
        };
        calls.iter().enumerate().filter(free)
    }

    /// The calls that run or are still to run - also behind one that waits for a person -, in the
    /// order the model made them, each with its place: what a user may interrupt alone (issue
    /// 276).
    pub fn interruptible(&self) -> impl Iterator<Item = (usize, &ToolCallState)> {
        let open = |(_, call): &(usize, &ToolCallState)| {
            matches!(call.status, ToolCallStatus::Ready { .. } | ToolCallStatus::Running { .. })
        };
        self.calls.iter().enumerate().filter(open)
    }

    /// Whether every call of it has its result.
    pub fn finished(&self) -> bool {
        self.calls.iter().all(ToolCallState::is_finished)
    }

    /// Whether it waits for a person (issue 602): no call of it runs, none may run (`runnable`),
    /// and one waits for an approval or for answers.
    pub fn waits(&self) -> bool {
        let runs =
            self.calls.iter().any(|call| matches!(call.status, ToolCallStatus::Running { .. }));
        let asks = |call: &ToolCallState| {
            matches!(
                call.status,
                ToolCallStatus::WaitingApproval { .. } | ToolCallStatus::WaitingUser { .. }
            )
        };
        !runs && self.runnable().next().is_none() && self.calls.iter().any(asks)
    }
}

impl TurnKind {
    /// Where a turn of this kind stands, as its agent tells it while the turn runs (`ActorState`),
    /// derived from what the turn keeps: carrying out a command, or the step of its course - also
    /// once its end is decided, which is no step of its own (issue 667).
    pub fn standing(&self) -> ActorState {
        match self {
            TurnKind::Command { .. } => ActorState::CarryingOutCommand,
            TurnKind::Answer { course, .. } => match &course.active().step {
                LoopStep::CallModel => ActorState::Planning,
                LoopStep::Activity => ActorState::Busy,
                LoopStep::Tools(step) if step.waits() => ActorState::WaitingForUser,
                LoopStep::Tools(_) => ActorState::ExecutingTools,
            },
        }
    }
}

/// Turns standing in a tool step, for the tests of this crate and of others.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::{Course, Loop, LoopStep, ToolStep, TurnKind};
    use crate::message::MessageId;
    use crate::tool::ToolCallState;

    /// An answering turn whose plain loop stands in a tool step of `calls`, carried by a message
    /// of its own, nothing put aside.
    pub fn in_tools(calls: Vec<ToolCallState>) -> TurnKind {
        let step = LoopStep::Tools(ToolStep::new(MessageId::new(), calls));
        TurnKind::Answer { course: Course::Loop(Loop { step, ..Loop::default() }), ending: None }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::in_tools;
    use super::*;
    use crate::plan::PlanId;
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolCallResult;

    fn waiting() -> ToolCallState {
        ToolCallState::pending(make_tool_call("ask"), false, None, None)
    }

    fn ready() -> ToolCallState {
        ToolCallState::approved(make_tool_call("run"))
    }

    fn finished() -> ToolCallState {
        let call = make_tool_call("ran");
        let result =
            ToolCallResult::of(&call, Default::default(), String::new(), Default::default());
        ToolCallState::answered(call, result)
    }

    #[test]
    fn the_calls_that_may_run_are_those_ready_before_the_first_that_waits() {
        let step_of = |calls| ToolStep::new(MessageId::new(), calls);
        let step = step_of(vec![finished(), ready(), waiting(), ready()]);
        let may_run: Vec<usize> = step.runnable().map(|(at, _)| at).collect();
        assert_eq!(may_run, [1], "none behind the call that waits");
        assert!(!step.waits(), "one may run");

        let step = step_of(vec![finished(), waiting(), ready()]);
        assert!(step.waits(), "nothing may run, and not every call has its result");
        let step = step_of(vec![finished()]);
        assert!(!step.waits() && step.finished(), "to be collected");
    }

    /// Issue 667: a call may run once every earlier call it conflicts with has ended - one that
    /// reads beside one that reads, one that writes elsewhere beside one that waits for a person.
    #[test]
    fn a_call_may_run_once_every_earlier_call_it_conflicts_with_has_ended() {
        use crate::tool::{Access, Accesses};
        let touching = |call: ToolCallState, accesses: Vec<Access>| {
            call.touching(Accesses::Declared(accesses))
        };
        let (reads, writes) = (Access::read("notes://**"), Access::write("notes://a"));
        let elsewhere = Access::write("workspace://w/a.rs");
        let step_of = |calls| ToolStep::new(MessageId::new(), calls);
        let step = step_of(vec![
            touching(ready(), vec![reads.clone()]),
            touching(ready(), vec![reads.clone()]),
            touching(ready(), vec![writes]),
        ]);
        let may_run: Vec<usize> = step.runnable().map(|(at, _)| at).collect();
        assert_eq!(may_run, [0, 1], "reads beside reads, the write after them");

        let step =
            step_of(vec![touching(waiting(), vec![reads]), touching(ready(), vec![elsewhere])]);
        let may_run: Vec<usize> = step.runnable().map(|(at, _)| at).collect();
        assert_eq!(may_run, [1], "elsewhere beside one that waits for a person");
        assert!(!step.waits(), "the turn goes on while one may run");
    }

    /// Issue 276: a user may interrupt alone every call that runs or is still to run, also behind
    /// one that waits for a person - not one that waits, nor one that ended.
    #[test]
    fn what_may_be_interrupted_alone_runs_or_is_still_to_run() {
        let running = ToolCallState {
            status: ToolCallStatus::Running { started_at: Default::default(), answers: None },
            ..ready()
        };
        let step = ToolStep::new(MessageId::new(), vec![finished(), running, waiting(), ready()]);
        let interruptible: Vec<usize> = step.interruptible().map(|(at, _)| at).collect();
        assert_eq!(interruptible, [1, 3]);
    }

    #[test]
    fn where_a_turn_stands_is_derived_from_what_it_keeps() {
        assert_eq!(TurnKind::default().standing(), ActorState::Planning);
        let activity = Loop { step: LoopStep::Activity, ..Loop::default() };
        let busy = TurnKind::Answer { course: Course::Loop(activity), ending: None };
        assert_eq!(busy.standing(), ActorState::Busy);
        assert_eq!(in_tools(vec![ready()]).standing(), ActorState::ExecutingTools);
        assert_eq!(in_tools(vec![finished()]).standing(), ActorState::ExecutingTools);
        assert_eq!(in_tools(vec![waiting(), ready()]).standing(), ActorState::WaitingForUser);
        let running = ToolCallState {
            status: ToolCallStatus::Running { started_at: Default::default(), answers: None },
            ..ready()
        };
        let calls = vec![finished(), running, waiting()];
        assert_eq!(in_tools(calls).standing(), ActorState::ExecutingTools, "a call that runs");
        let ending = |ending| TurnKind::Answer { course: Course::default(), ending: Some(ending) };
        let decided = [Ending::Done { then: Landing::Asleep }, Ending::Cancelled, Ending::Retried];
        for decided in decided {
            assert_eq!(ending(decided).standing(), ActorState::Planning, "its end is no step");
        }
    }

    #[test]
    fn only_a_step_of_a_plan_is_internal() {
        let plan = Plan { id: PlanId::new(), summary: String::new(), steps: Vec::new() };
        let plan = |at| Course::Plan { plan: plan.clone(), at, inner: Loop::default() };
        assert!(plan(PlanProgress::Step(0)).internal());
        assert!(!plan(PlanProgress::Finalizing).internal(), "its final answer is the answer");
        assert!(!Course::default().internal());
    }
}
