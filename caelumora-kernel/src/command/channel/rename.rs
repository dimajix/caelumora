//! The built-in `/channel rename` command (issue 560).

use crate::command::{command_error, ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::{arguments, Command, CommandError, CommandResult};
use caelumora_domain::command::{CommandDescription, CommandOutput};
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::value::command_name::CommandName;
use caelumora_domain::value::name::Name;
use serde::Deserialize;
use serde_json::Value;

const RENAME_COMMAND_NAME: &str = "channel rename";

/// `/channel rename <new name>`: renames the channel the command is issued in.
#[derive(Debug)]
pub(super) struct RenameCommand(CommandDescription);

impl RenameCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: CommandName::fixed(RENAME_COMMAND_NAME),
            aliases: Vec::new(),
            description: "Renames this channel.".to_string(),
            parameters: Parameters::new([Parameter::required("new name")]),
            owners_only: false,
        })
    }
}

impl Command for RenameCommand {
    fn description(&self) -> &CommandDescription {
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
            #[serde(rename = "new name")]
            new_name: &'a str,
        }
        let Arguments { new_name: name } = arguments(self.description(), args)?;
        let invalid = |reason: String| CommandError::InvalidArguments {
            command: RENAME_COMMAND_NAME.to_string(),
            reason,
        };
        Name::new(name).map_err(|e| invalid(e.to_string()))?;
        context
            .channel
            .controller()
            .set_name(&context.issuer.security_context(), name)
            .await
            .map_err(|e| command_error(RENAME_COMMAND_NAME, &e.into()))?;
        Ok(CommandOutput::private(format!("This channel is called {name} now.")))
    }
}
