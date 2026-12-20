//! The built-in `/channel delete` command (issue 560).

use crate::session::command::{command_error, ChannelCommand, CommandContext};
use crate::session::procedure::channel::Delete;
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const DELETE_COMMAND_NAME: &str = "channel delete";

/// `/channel delete <channel>`: deletes a channel of the session.
#[derive(Debug)]
pub(super) struct DeleteCommand(OperationDescription);

impl DeleteCommand {
    /// The command, as `/help` tells it.
    pub fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Deletes the channel of this session named, also this one; it can be restored."
                    .to_string(),
            ),
            parameters: Parameters::new([
                Parameter::required("channel").of_kind(ParameterKind::Channel)
            ]),
            requires_approval: true,
            ..OperationDescription::new(OperationName::fixed(DELETE_COMMAND_NAME))
        })
    }
}

impl Operation for DeleteCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for DeleteCommand {
    /// Runs `/channel delete` with `args`: the channel of the session named
    /// (`CommandContext::channel_named`) - also the one the command is issued in - is deleted with
    /// its history (`session::procedure::channel::Delete`, which asks `DeleteChannel` and
    /// `UpdateSession`). The command runs in the issuer's call, not in the channel, so its answer
    /// reaches the issuer also when the channel it is issued in ends. Only the issuer is answered:
    /// the session tells everyone that the channel is gone.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            channel: &'a str,
        }
        let Arguments { channel: wanted } = arguments(self.description(), args)?;
        let invalid = |reason: String| CommandError::InvalidArguments {
            command: DELETE_COMMAND_NAME.to_string(),
            reason,
        };
        let channel = context.channel_named(DELETE_COMMAND_NAME, wanted).await?;
        let context_of_issuer = context.security_context();
        let id = channel.id();
        let deleted = context
            .carry_out(|session| Delete::new(context_of_issuer, session, id))
            .await
            .map_err(|e| command_error(DELETE_COMMAND_NAME, &e))?;
        if !deleted {
            // Gone since it was found.
            return Err(invalid(format!("no channel '{wanted}' in this session")));
        }
        Ok(CommandOutput::private(format!("Deleted {}; it can be restored.", channel.name())))
    }
}
