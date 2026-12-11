//! What kind of turn an agent's turn is and how it goes (`TurnKind`): a command, or an answer
//! with its course (`Course`, issue 668) - the plain loop of model calls and tools, or a plan
//! worked through step by step, each holding its own part of the turn's stored state - and how it
//! ends once that is decided (`Ending`).
//!
//! A loop stands at the step that comes next and goes on by transitions of its own (`Loop`, issue
//! 688), the calls of its tool step by theirs (`ToolStep`, issue 687). What a successful call asks
//! of the course is its `Steering`. What the course does as a step ends - a plan adopted, the next
//! step of a plan, the turn's end asked for - is the agent's (`caelumora_agents::turn`); what is
//! kept of it is here, so that a turn resumes where it stood after a restart (issue 85).

mod tool_step;
mod turn_loop;

pub use tool_step::{AfterStep, ToolStep, TurnEnd, Unrun, UnrunResults};
pub use turn_loop::{Loop, LoopStep, MAX_MODEL_CALLS};

use crate::actor::ActorState;
use crate::plan::{Plan, PlanProgress};
use crate::turn::CommandRequest;
use serde::{Deserialize, Serialize};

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
    /// The loop that runs now: the plain loop, or that of the plan's step or final answer.
    pub fn running_loop(&self) -> &Loop {
        match self {
            Course::Loop(inner) | Course::Plan { inner, .. } => inner,
        }
    }

    /// The loop that runs now, to change.
    pub fn running_loop_mut(&mut self) -> &mut Loop {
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
        self.running_loop().tool_step()
    }

    /// The tool step its loop stands in, if it does, to change.
    pub fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        self.running_loop_mut().tool_step_mut()
    }
}

impl TurnKind {
    /// Where a turn of this kind stands, as its agent tells it while the turn runs (`ActorState`),
    /// derived from what the turn keeps: carrying out a command, or the step of its course - also
    /// once its end is decided, which is no step of its own (issue 667). An activity carried out
    /// is no step it keeps: the agent is busy while it runs (`Doing::standing`, issue 688).
    pub fn standing(&self) -> ActorState {
        match self {
            TurnKind::Command { .. } => ActorState::CarryingOutCommand,
            TurnKind::Answer { course, .. } => match &course.running_loop().step {
                LoopStep::CallModel => ActorState::Planning,
                LoopStep::Tools(step) if step.waits() => ActorState::WaitingForUser,
                LoopStep::Tools(_) => ActorState::ExecutingTools,
            },
        }
    }
}

/// Turns standing in a tool step, for the tests of this crate and of others.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::{Course, Loop, TurnKind};
    use crate::message::MessageId;
    use crate::tool::ToolCallState;

    /// An answering turn whose plain loop stands in a tool step of `calls`, carried by a message
    /// of its own, nothing put aside.
    pub fn in_tools(calls: Vec<ToolCallState>) -> TurnKind {
        let mut inner = Loop::default();
        inner.enter_tools(MessageId::new(), calls);
        TurnKind::Answer { course: Course::Loop(inner), ending: None }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::in_tools;
    use super::*;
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

    #[test]
    fn only_a_step_of_a_plan_is_internal() {
        let plan = Plan { id: PlanId::new(), summary: String::new(), steps: Vec::new() };
        let plan = |at| Course::Plan { plan: plan.clone(), at, inner: Loop::default() };
        assert!(plan(PlanProgress::Step(0)).internal());
        assert!(!plan(PlanProgress::Finalizing).internal(), "its final answer is the answer");
        assert!(!Course::default().internal());
    }
}
