//! The built-in `/channel rename` command (issue 560).

use crate::session::command::{command_error, ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::name::Name;
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const RENAME_COMMAND_NAME: &str = "channel rename";

/// `/channel rename <name>`: renames the channel the command is issued in.
#[derive(Debug)]
pub(super) struct RenameCommand(OperationDescription);

impl RenameCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some("Renames this channel.".to_string()),
            parameters: Parameters::new([Parameter::required("name")]),
            requires_approval: true,
            heard: true,
            ..OperationDescription::new(OperationName::fixed(RENAME_COMMAND_NAME))
        })
    }
}

impl Operation for RenameCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for RenameCommand {
    /// Runs `/channel rename` with `args`, the new name of the channel the command is issued in
    /// (`ChannelController::set_name`, which asks `UpdateChannel`). Only the issuer is answered:
    /// the channel tells everyone its new name.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            name: &'a str,
        }
        let Arguments { name } = arguments(self.description(), args)?;
        let invalid = |reason: String| CommandError::InvalidArguments {
            command: RENAME_COMMAND_NAME.to_string(),
            reason,
        };
        Name::new(name).map_err(|e| invalid(e.to_string()))?;
        context
            .channel_loop()
            .controller()
            .set_name(context.security_context(), name)
            .await
            .map_err(|e| command_error(RENAME_COMMAND_NAME, &e.into()))?;
        Ok(CommandOutput::private(format!("This channel is called {name} now.")))
    }
}
