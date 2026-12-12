//! The command of `compaction` (issue 269): `/compact @agent`, which compacts the agent's context
//! when its owners ask, and tells the channel what it did.

use super::{nothing_to_compact, CompactionComponent};
use async_trait::async_trait;
use caelumora_agents::command::{AgentCommand, AgentCommandOutput};
use caelumora_agents::turn::Turn;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::agent::Branch;
use caelumora_domain::command::{CommandDescription, CommandOutput};
use caelumora_domain::operation::Parameters;
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;
use std::sync::Arc;

/// The name of its command, `/compact`.
const COMPACT_COMMAND_NAME: &str = "compact";

/// `/compact @agent`: compacts the agent's context now, as its component would once it is too
/// full.
#[derive(Debug)]
pub(super) struct CompactCommand {
    description: CommandDescription,
    /// What compacts the context.
    compaction: Arc<CompactionComponent>,
}

impl CompactCommand {
    /// The command, compacting with `compaction`.
    pub(super) fn new(compaction: Arc<CompactionComponent>) -> Self {
        let description = CommandDescription {
            name: OperationName::fixed(COMPACT_COMMAND_NAME),
            aliases: Vec::new(),
            description: "Compacts the agent's context: the older part of its conversation is replaced by a shorter one, the newest is kept. What it saw before stays recorded.".to_string(),
            parameters: Parameters::default(),
            // Like approving its calls (issue 269): its owners'.
            owners_only: true,
        };
        Self { description, compaction }
    }
}

impl Operation for CompactCommand {
    fn description(&self) -> &CommandDescription {
        &self.description
    }
}

#[async_trait]
impl AgentCommand for CompactCommand {
    async fn execute(
        &self,
        _args: &Value,
        turn: &Turn<'_>,
        branch: &Branch<'_>,
    ) -> CommandResult<AgentCommandOutput> {
        let name = COMPACT_COMMAND_NAME;
        let (told, replacement) = self
            .compaction
            .compact(turn, branch)
            .await
            .map_err(|e| CommandError::Failed { command: name.to_string(), reason: e.to_string() })?
            .ok_or_else(|| CommandError::InvalidArguments {
                command: name.to_string(),
                reason: nothing_to_compact(turn.agent_name()),
            })?;
        // Written by the agent as a whole once it took it over, as what an activity replaces is.
        Ok(AgentCommandOutput::from(CommandOutput::channel(told)).replace(replacement))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::{component, nothing, Before};
    use crate::testing::{heard, two_calls, Scripted, SUMMARY};
    use crate::CompactionError;
    use caelumora_agents::testing::workspace_turn;
    use caelumora_domain::agent::AgentChannelState;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::command::CommandVisibility;
    use caelumora_kernel::workspace::testing::session_with_workspace;

    /// What `/compact` answers, after `before`, with `strategy`, how often the strategy was asked,
    /// and the texts of the agent's transcript then.
    async fn compact(
        strategy: Scripted,
        before: Before,
    ) -> (CommandResult<CommandOutput>, usize, Vec<String>) {
        let world = session_with_workspace().await;
        let line = ThreadId::line(world.session.channels()[0].id());
        let mut state = AgentChannelState::default();
        state.perceive(line, vec![heard("u1")]);
        let strategy = Arc::new(strategy);
        let command = CompactCommand::new(Arc::new(component(&strategy)));
        let mut turn = workspace_turn(&world, &mut state);
        before(&mut turn, world.agent);
        let result = turn.carry_out(&command, "").await;
        drop(turn);
        let texts = state.transcript.messages(line).into_iter().filter_map(|m| m.content).collect();
        (result, strategy.times_asked(), texts)
    }

    /// Issue 667: `/compact` replaces the start of the agent's context as the activity does, and
    /// tells the channel what it did.
    #[tokio::test]
    async fn compact_replaces_the_context_and_tells_the_channel_what_it_did() {
        let (answer, _, texts) = compact(Scripted::default(), two_calls).await;
        let answer = answer.expect("compacted");
        assert_eq!(
            answer.text,
            "Jonathan compacted its context: 3 messages replaced, 2 kept as they were."
        );
        assert_eq!(answer.visibility, CommandVisibility::Channel, "everyone should know");
        assert_eq!(texts.first().map(String::as_str), Some(SUMMARY), "replaced: {texts:?}");
    }

    #[tokio::test]
    async fn compact_refuses_what_it_cannot_shorten() {
        let (refused, asked, _) = compact(Scripted::default(), nothing).await;
        assert!(
            matches!(
                refused,
                Err(CommandError::InvalidArguments { ref reason, .. })
                    if reason.contains("nothing to compact")
            ),
            "{refused:?}"
        );
        assert_eq!(asked, 0, "its strategy was not asked");
    }

    #[tokio::test]
    async fn compact_fails_with_the_reason_its_strategy_failed() {
        let failing = Scripted::failing(|| CompactionError::ModelUnreachable);
        let (failed, _, _) = compact(failing, two_calls).await;
        assert!(
            matches!(
                failed,
                Err(CommandError::Failed { ref reason, .. })
                    if reason == "its model could not be asked"
            ),
            "{failed:?}"
        );
    }
}
