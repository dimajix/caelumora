//! A loop of model calls and tools (`Loop`, issue 668): the plain loop of a turn, or that of a
//! step of its plan or of its final answer - what it counted since it began, the step that comes
//! next (`LoopStep`), and how it goes on (issue 688): asking the model within its limit, trying an
//! activity once before each call, entering the tool step of the model's last answer and leaving
//! it once every call has its result.

use super::ToolStep;
use crate::actor::ActorState;
use crate::message::MessageId;
use crate::tool::ToolCallState;
use serde::{Deserialize, Serialize};
use std::mem;

/// How many times a loop may ask its model - a turn's, or that of a step of its plan (issues 411,
/// 412); then its turn is given up.
pub const MAX_MODEL_CALLS: u32 = 25;

/// A loop of model calls and tools - the plain loop, or that of a plan's step or of its final
/// answer: what it counted since it began, and the step that comes next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Loop {
    /// How often it asked its model (issues 157, 411).
    pub(crate) model_calls: u32,
    /// The activities it tried since its last model call, each by the id of the component that
    /// does it (issues 284, 464): each is tried once before a call, not again when it changed
    /// nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) activities_tried: Vec<String>,
    pub(crate) step: LoopStep,
}

/// Where a loop stands: the step that comes next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LoopStep {
    /// The model is to be asked - after any activity due, which is asked for again before every
    /// call (issue 688): a turn stored while one was carried out resumes here and carries it out
    /// again.
    #[default]
    CallModel,
    /// The calls of the model's last answer: to run, waiting for a person, or with their results.
    Tools(ToolStep),
}

impl Loop {
    /// Whether it may still ask its model: not once it made `MAX_MODEL_CALLS` (issue 157). The
    /// count is stored with its turn: a resumed turn goes on from where it was.
    pub fn may_call_model(&self) -> bool {
        self.model_calls < MAX_MODEL_CALLS
    }

    /// Counts a call of its model, made once `may_call_model` allowed it: each activity may be
    /// tried again before the next one.
    pub fn count_model_call(&mut self) {
        self.model_calls += 1;
        self.activities_tried.clear();
    }

    /// Whether it tried the activity of the component `component` since its last model call
    /// (issue 464): each is tried once before a call.
    pub fn tried(&self, component: &str) -> bool {
        self.activities_tried.iter().any(|tried| tried == component)
    }

    /// Records the activity of the component `component` as tried before its next model call
    /// (`tried`).
    pub fn try_activity(&mut self, component: &str) {
        self.activities_tried.push(component.to_string());
    }

    /// Stands in a tool step of `calls`, the calls of the model's last answer, which the message
    /// `message` carries; without calls it stands where it stood.
    pub(super) fn enter_tools(&mut self, message: MessageId, calls: Vec<ToolCallState>) {
        if !calls.is_empty() {
            self.step = LoopStep::Tools(ToolStep::new(message, calls));
        }
    }

    /// Takes its tool step out once every call has its result (`ToolStep::finished`), the loop
    /// asking the model next; `None`, and nothing changed, while a call has none yet, and in
    /// another step.
    pub(super) fn take_tools(&mut self) -> Option<ToolStep> {
        if !self.tool_step()?.finished() {
            return None;
        }
        match mem::take(&mut self.step) {
            LoopStep::Tools(step) => Some(step),
            LoopStep::CallModel => None,
        }
    }

    /// The tool step it stands in, if it does.
    pub fn tool_step(&self) -> Option<&ToolStep> {
        match &self.step {
            LoopStep::Tools(step) => Some(step),
            LoopStep::CallModel => None,
        }
    }

    /// The tool step it stands in, if it does, to move its calls on.
    pub fn tool_step_mut(&mut self) -> Option<&mut ToolStep> {
        match &mut self.step {
            LoopStep::Tools(step) => Some(step),
            LoopStep::CallModel => None,
        }
    }

    /// Where its turn stands: planning before its model is asked, else in its tool step.
    pub(super) fn standing(&self) -> ActorState {
        match &self.step {
            LoopStep::CallModel => ActorState::Planning,
            LoopStep::Tools(step) => step.standing(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::testing::{make_finished_call, make_ready_call};

    #[test]
    fn a_loop_may_call_its_model_until_its_limit_and_tries_each_activity_once_per_call() {
        let mut inner = Loop::default();
        for _ in 0..MAX_MODEL_CALLS {
            assert!(inner.may_call_model());
            inner.count_model_call();
        }
        assert!(!inner.may_call_model(), "the limit reached");

        let mut inner = Loop::default();
        assert!(!inner.tried("compaction"));
        inner.try_activity("compaction");
        assert!(inner.tried("compaction") && !inner.tried("dusting"), "only the one tried");
        inner.count_model_call();
        assert!(!inner.tried("compaction"), "tried again before the next call");
    }

    #[test]
    fn a_loop_enters_a_tool_step_and_leaves_it_once_every_call_has_its_result() {
        let mut inner = Loop::default();
        inner.enter_tools(MessageId::new(), Vec::new());
        assert!(inner.tool_step().is_none(), "no calls, no step");
        assert!(inner.take_tools().is_none(), "nothing to take");

        inner
            .enter_tools(MessageId::new(), vec![make_finished_call("ran"), make_ready_call("run")]);
        assert_eq!(inner.tool_step().map(|step| step.calls().len()), Some(2));
        assert!(inner.take_tools().is_none(), "a call has no result yet");
        assert!(inner.tool_step().is_some(), "and the step stays");

        let mut inner = Loop::default();
        inner.enter_tools(MessageId::new(), vec![make_finished_call("ran")]);
        let step = inner.take_tools().expect("every call has its result");
        assert_eq!(step.calls().len(), 1);
        assert!(inner.tool_step().is_none(), "the model is asked next");
    }

    /// The count of a loop is stored with its turn, so that the limit holds across a restart.
    #[test]
    fn a_loop_stored_and_loaded_keeps_its_count() {
        let mut inner = Loop::default();
        (1..MAX_MODEL_CALLS).for_each(|_| inner.count_model_call());
        let stored = serde_json::to_value(&inner).expect("stored");
        let mut inner: Loop = serde_json::from_value(stored).expect("loaded");
        assert!(inner.may_call_model(), "the last one it may make");
        inner.count_model_call();
        assert!(!inner.may_call_model(), "the limit holds across the restart");
    }
}
