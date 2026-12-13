//! `/exit` (issue 570): the program ended.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::Operation;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;

/// `/exit` (`/quit`): ends the program. Of no group, as `/help`: ending the program acts on no
/// entity of a channel.
#[derive(Debug)]
pub(super) struct ExitCommand(OperationDescription);

impl ExitCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("quit")],
            summary: Some("Ends the program, the session shut down in order.".to_string()),
            ..OperationDescription::new(OperationName::fixed("exit"))
        })
    }
}

impl Operation for ExitCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for ExitCommand {
    async fn execute(&self, _args: &Value, _talk: &mut Talk) -> CommandResult<Handled> {
        Ok(Handled::Exit)
    }
}
