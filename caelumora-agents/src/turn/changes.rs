//! What a step of a turn changes of it (issue 667): a tool's call or a command reads its turn and
//! changes nothing of it itself; what it changes it brings as [`TurnChanges`], which the agent
//! takes over as the step succeeds (`TurnUnderWay::take_changes`), and drops where it fails.

use caelumora_domain::content::ContentRef;
use caelumora_domain::context::KnowledgeRef;
use caelumora_domain::message::Message;
use caelumora_domain::turn::{StagedChange, StagedChanges};

/// What a step of a turn - a tool's call, a command - changes of its turn: what it stages for
/// system services, committed with the turn (issue 518), what it gives the agent to read (issue
/// 389), what it puts aside for the turn's answer (issue 282).
#[derive(Debug, Clone, Default)]
pub struct TurnChanges {
    pub staged: StagedChanges,
    pub given: Vec<(Message, Option<KnowledgeRef>)>,
    pub put_aside: Vec<ContentRef>,
}

impl TurnChanges {
    /// Stages `change` after what was staged before.
    ///
    /// # Errors
    /// If it cannot be written as JSON.
    pub fn stage<C: StagedChange>(&mut self, change: &C) -> serde_json::Result<()> {
        self.staged.push(change)
    }

    /// Gives `message` to read, as the knowledge `knowledge` if it is knowledge - not a second
    /// time where it is given already (`Turn::given_already`).
    pub fn give(&mut self, message: Message, knowledge: Option<KnowledgeRef>) {
        self.given.push((message, knowledge));
    }

    /// Puts `attachment` aside for the turn's answer.
    pub fn put_aside(&mut self, attachment: ContentRef) {
        self.put_aside.push(attachment);
    }
}
