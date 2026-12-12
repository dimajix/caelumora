//! `/exit` (issue 570): the program ended.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::Operation;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::operation::Parameters;
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;

/// `/exit` (`/quit`): ends the program. Of no group, as `/help`: ending the program acts on no
/// entity of a channel.
#[derive(Debug)]
pub(super) struct ExitCommand(CommandDescription);

impl ExitCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed("exit"),
            aliases: vec![OperationName::fixed("quit")],
            description: "Ends the program, the session shut down in order.".to_string(),
            parameters: Parameters::default(),
            owners_only: false,
        })
    }
}

impl Operation for ExitCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for ExitCommand {
    async fn execute(&self, _args: &Value, _talk: &mut Talk) -> CommandResult<Handled> {
        Ok(Handled::Exit)
    }
}
