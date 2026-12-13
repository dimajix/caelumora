//! What a tool gives back (`ToolOutput`, issue 133): its value, how sensitive it is, and what goes
//! with it to its model and to its turn.

use super::{ToolError, ToolResult};
use crate::turn::{Turn, TurnChanges};
use caelumora_domain::agent::BranchReplacement;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::ContentRef;
use caelumora_domain::context::KnowledgeRef;
use caelumora_domain::course::Steering;
use caelumora_domain::message::Message;
use caelumora_domain::tool::ToolContent;
use caelumora_domain::turn::StagedChange;
use serde_json::Value;

/// What a tool gives back (issue 133): its value and, if the tool classifies it - by its input, by
/// what it read, by the source it drew on - how sensitive it is. `None` leaves it to the tool's
/// configuration or the channel (`ToolExecutor`). And what its model is given with the result as
/// it is given an attachment: the attachments of its channel the tool shows it again (issue 282,
/// `ToolCallResult::shown`), and the files the tool gives it (issue 512), which the executor keeps
/// as the result's (`ToolCallResult::files`). And what the tool read for it (issue 538), which the
/// executor records with the turn and keeps on the result (`ToolCallResult::knowledge`) where the
/// model is given it.
///
/// And what the call changes of its turn (issue 667), which the executor takes over only where the
/// model is given the result - a call that fails, is broken off or whose result is withheld leaves
/// nothing: what it stages for a system service, committed with the turn (issue 518), what it
/// gives the agent to read, after the step (issue 389), the attachments it puts aside for the
/// turn's answer (issue 282), and how it replaces the start of the turn's branch (issue 645). And
/// what it asks of the turn's course (issue 668), which goes with the result where the model is
/// given it (`ToolCallResult::steering`).
#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub value: Value,
    pub classification: Option<Classification>,
    pub shown: Vec<ContentRef>,
    pub files: Vec<ToolContent>,
    pub knowledge: Vec<KnowledgeRef>,
    pub changes: TurnChanges,
    pub steering: Option<Steering>,
}

impl ToolOutput {
    /// `value`, classified `classification` by the tool.
    pub fn classified(value: Value, classification: Classification) -> Self {
        Self { classification: Some(classification), ..value.into() }
    }

    /// `value`, which tells only what the model asked for - derived from the arguments, or of what
    /// the turn was given -, classified as the turn's label (issue 168).
    pub fn of_turn(value: Value, turn: &Turn<'_>) -> Self {
        Self::classified(value, turn.situation().label())
    }

    /// `value`, made of what `knowledge` records the tool read, kept with it, and classified as
    /// the turn's label would be having seen it (`Situation::label_having_seen`, issue 667).
    pub fn of_knowledge(value: Value, knowledge: Vec<KnowledgeRef>, turn: &Turn<'_>) -> Self {
        let seen: Vec<Classification> =
            knowledge.iter().filter_map(|k| k.classification.clone()).collect();
        let label = turn.situation().label_having_seen(&seen);
        Self { knowledge, ..Self::classified(value, label) }
    }

    /// The output with `change` staged for its system service after what it staged before.
    ///
    /// # Errors
    /// `ExecutionFailed` if the change cannot be written to be kept with the turn.
    pub fn stage<C: StagedChange>(mut self, change: &C) -> ToolResult<Self> {
        self.changes
            .stage(change)
            .map_err(|e| ToolError::ExecutionFailed(format!("the change cannot be kept: {e}")))?;
        Ok(self)
    }

    /// The output with `message` given the agent to read, as the knowledge `knowledge` if it is
    /// knowledge - not a second time where it is given already (`Turn::given_already`).
    pub fn give(mut self, message: Message, knowledge: Option<KnowledgeRef>) -> Self {
        self.changes.give(message, knowledge);
        self
    }

    /// The output with `attachment` put aside for the turn's answer.
    pub fn put_aside(mut self, attachment: ContentRef) -> Self {
        self.changes.put_aside(attachment);
        self
    }

    /// The output asking `steering` of the turn's course: a plan adopted, the turn's end.
    pub fn steer(mut self, steering: Steering) -> Self {
        self.steering = Some(steering);
        self
    }

    /// The output replacing the start of the turn's branch as `replacement` says (issue 645): what
    /// compacting the agent's context brings, written before the rest of what it changes.
    pub fn replace(mut self, replacement: BranchReplacement) -> Self {
        self.changes.replace(replacement);
        self
    }
}

/// A value the tool does not classify.
impl From<Value> for ToolOutput {
    fn from(value: Value) -> Self {
        Self {
            value,
            classification: None,
            shown: Vec::new(),
            files: Vec::new(),
            knowledge: Vec::new(),
            changes: TurnChanges::default(),
            steering: None,
        }
    }
}
