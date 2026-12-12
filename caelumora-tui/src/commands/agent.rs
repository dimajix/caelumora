//! The terminal's command on the agents (issue 570): `/agent retry`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::Operation;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::operation::Parameters;
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;

/// `/agent retry` (`/retry`): asks an agent for its answer again.
#[derive(Debug)]
pub(super) struct RetryCommand(CommandDescription);

impl RetryCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed("agent retry"),
            aliases: vec![OperationName::fixed("retry")],
            description: "Asks for the answer under way, the turn given up, or the last answer of an agent again.".to_string(),
            parameters: Parameters::default(),
            owners_only: false,
        })
    }
}

impl Operation for RetryCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for RetryCommand {
    async fn execute(&self, _args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        Ok(Handled::Printed(talk.retry().await))
    }
}
