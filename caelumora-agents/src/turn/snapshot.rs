//! What a step of a turn reads of it, copied as the step starts (issue 667): the turn's working
//! state and the little it needs of the agent's state beside it - no transcript -, so that the step
//! runs without the agent's state lent to it.

use crate::agent_channel::Known;
use caelumora_domain::agent::AttachmentIndex;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::tool::{ToolCallResult, ToolSet};
use caelumora_domain::turn::TurnState;

/// What a step of a turn - a model call, a tool's call, an activity, a command - reads of it, as it
/// stood when the step started (`TurnUnderWay::snapshot`): what its view answers from (`Turn`).
#[derive(Debug, Clone)]
pub(crate) struct TurnSnapshot {
    /// The agent's name, as the channel knows it.
    pub(super) agent_name: String,
    /// The thread the turn runs in.
    pub(super) thread: ThreadId,
    /// The turn's working state.
    pub(super) turn: TurnState,
    /// The tool sets the turn was offered (`AgentChannelRecord::tool_sets`).
    pub(super) tool_sets: Vec<ToolSet>,
    /// The results of the calls of the turn's earlier steps, as its transcript holds them.
    pub(super) earlier_results: Vec<ToolCallResult>,
    /// What the agent knows on the turn's branch (`AgentChannel::known`).
    pub(super) known: Known,
    /// The numbers the agent's transcript gives the attachments it holds (issue 282).
    pub(super) attachments: AttachmentIndex,
}

impl TurnSnapshot {
    /// The thread of the turn.
    pub(crate) fn thread(&self) -> ThreadId {
        self.thread
    }

    /// The turn as it is once it has seen what is classified as each of `seen` (`Work::see`): what
    /// a model call produces from what it is given along is classified so, before the turn itself
    /// sees it with the answer (issue 282).
    pub(super) fn see<'c>(&mut self, seen: impl IntoIterator<Item = &'c Classification>) {
        for classification in seen {
            self.turn.work.see(classification);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::agent_channel::AgentChannel;
    use crate::turn::{Turn, TurnUnderWay};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use std::sync::Arc;

    /// Issues 282, 667: what a model call produces from what it is given along is classified as
    /// its copy of the turn is once it has seen it; the turn itself sees nothing of it yet.
    #[test]
    fn a_copy_that_has_seen_labels_as_its_turn_will_and_the_turn_sees_nothing() {
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(AgentId::new(), &mut agent_channel);
        let internal = Classification::general(Confidentiality::Internal);
        let before = turn.situation().label();
        assert_ne!(before, internal);
        let seeing = Turn::new(Arc::new(turn.snapshot()), &*turn.runtime).seeing([&internal]);
        assert_eq!(seeing.situation().label(), internal, "the copy has seen it");
        assert_eq!(turn.situation().label(), before, "the turn has not");
    }
}
