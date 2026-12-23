//! What a turn taken over staged for system services, committed in the turn's name once its answer
//! is out (`StagedCommit`).

use caelumora_api::error::describe_chain;
use caelumora_api::runtime::WorkRuntime;
use caelumora_domain::agent::AgentId;
use caelumora_domain::message::MessageId;
use caelumora_domain::turn::StagedChanges;
use std::sync::Arc;
use tracing::warn;

/// What a turn taken over staged for system services, such as the agent's memory and its notes,
/// for the kernel to commit in the turn's name, kind by kind, anchored after the last message of
/// the agent's channel it took in.
#[derive(Debug)]
pub(crate) struct StagedCommit {
    /// The turn's work as the kernel serves it (`ActorRuntime::work`), in whose name it commits.
    work_runtime: Arc<dyn WorkRuntime>,
    agent: AgentId,
    staged: StagedChanges,
    after: MessageId,
}

impl StagedCommit {
    /// What `agent`'s turn staged (`staged`), to commit through `work_runtime` after the message
    /// `after`.
    pub fn new(
        work_runtime: Arc<dyn WorkRuntime>,
        agent: AgentId,
        staged: StagedChanges,
        after: MessageId,
    ) -> Self {
        Self { work_runtime, agent, staged, after }
    }

    /// Has the kernel commit what was staged. The turn's answer is out already, so what cannot be
    /// committed costs the turn's changes of that kind, not the turn: it is logged.
    pub async fn commit(self) {
        let Self { work_runtime, agent, staged, after } = self;
        for kind in staged.kinds() {
            let committed = work_runtime.commit_staged(&staged, kind, after).await;
            if let Err(e) = committed {
                warn!(
                    "Agent {agent}: what its turn staged as '{kind}' is lost: {}",
                    describe_chain(&e)
                );
            }
        }
    }
}
