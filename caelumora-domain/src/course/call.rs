//! Where a person's call of one of the agent's operations stands (`CallStep`, issue 645): being
//! made, its one tool step, or made - a course of its own, which no model step can be taken for.

use super::ToolStep;
use crate::actor::ActorState;
use crate::message::MessageId;
use crate::tool::ToolCallState;
use serde::{Deserialize, Serialize};
use std::mem;

/// Where a person's call stands: the step that makes it, its tool step, or made - its turn ends
/// then. Stored with the turn: a call found being made as its turn resumes was cut off - by a stop,
/// or a restart - before it was made.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallStep {
    /// The call is being made: admitted, and entered as the tool step once it is.
    Making,
    /// The call made: its tool step, to run, waiting for a person, or with its result.
    Tools(ToolStep),
    /// Its tool step collected: the turn ends.
    Made,
}

impl CallStep {
    /// Stands in a tool step of `calls`, which the message `message` carries, once the call is
    /// being made; without calls, or in another step, it stands where it stood.
    pub(super) fn enter_tools(&mut self, message: MessageId, calls: Vec<ToolCallState>) {
        if matches!(self, CallStep::Making) && !calls.is_empty() {
            *self = CallStep::Tools(ToolStep::new(message, calls));
        }
    }

    /// Takes its tool step out once every call has its result, the call made then; `None`, and
    /// nothing changed, while a call has none yet, and in another step.
    pub(super) fn take_tools(&mut self) -> Option<ToolStep> {
        if !self.tool_step()?.finished() {
            return None;
        }
        match mem::replace(self, CallStep::Made) {
            CallStep::Tools(step) => Some(step),
            CallStep::Making | CallStep::Made => None,
        }
    }

    /// The tool step it stands in, if it does.
    pub(super) fn tool_step(&self) -> Option<&ToolStep> {
        match self {
            CallStep::Tools(step) => Some(step),
            CallStep::Making | CallStep::Made => None,
        }
    }

    /// The tool step it stands in, if it does, to move its call on.
    pub(super) fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        match self {
            CallStep::Tools(step) => Some(step),
            CallStep::Making | CallStep::Made => None,
        }
    }

    /// Where its turn stands: a call asks no model - being made, or made, it executes.
    pub(super) fn standing(&self) -> ActorState {
        match self {
            CallStep::Tools(step) => step.standing(),
            CallStep::Making | CallStep::Made => ActorState::ExecutingTools,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::testing::{make_finished_call, make_ready_call, make_waiting_call};

    #[test]
    fn a_call_is_made_by_its_one_tool_step_and_is_made_once_it_is_taken_out() {
        let mut step = CallStep::Making;
        step.enter_tools(MessageId::new(), Vec::new());
        assert!(matches!(step, CallStep::Making), "no calls, no step");
        assert_eq!(step.standing(), ActorState::ExecutingTools, "being made, it asks no model");

        step.enter_tools(MessageId::new(), vec![make_ready_call("run")]);
        assert!(step.tool_step().is_some());
        assert!(step.take_tools().is_none(), "the call has no result yet");
        assert!(step.tool_step().is_some(), "and the step stays");

        let mut step = CallStep::Making;
        step.enter_tools(MessageId::new(), vec![make_waiting_call("ask")]);
        assert_eq!(step.standing(), ActorState::WaitingForUser);

        let mut step = CallStep::Making;
        step.enter_tools(MessageId::new(), vec![make_finished_call("ran")]);
        assert!(step.take_tools().is_some(), "the call has its result");
        assert!(matches!(step, CallStep::Made));
        step.enter_tools(MessageId::new(), vec![make_ready_call("again")]);
        assert!(matches!(step, CallStep::Made), "a call is made once");
        assert_eq!(step.standing(), ActorState::ExecutingTools);
    }
}
