//! The built-in `/channel briefing` command (issue 560).

use crate::session::command::{command_error, ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::value::text::Briefing;
use serde::Deserialize;
use serde_json::Value;

const BRIEFING_COMMAND_NAME: &str = "channel briefing";

/// `/channel briefing [text]`: says what an agent should know before it works in the channel the
/// command is issued in.
#[derive(Debug)]
pub(super) struct BriefingCommand(OperationDescription);

impl BriefingCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Says what an agent should know before it works in this channel; without a text, removes it.".to_string(),
            ),
            parameters: Parameters::new([Parameter::optional("text")]),
            requires_approval: true,
            heard: true,
            ..OperationDescription::new(OperationName::fixed(BRIEFING_COMMAND_NAME))
        })
    }
}

impl Operation for BriefingCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for BriefingCommand {
    /// Runs `/channel briefing` with `args`: the briefing of the channel the command is issued in,
    /// its summary kept (`ChannelController::set_purpose`, which asks `UpdateChannel`); an
    /// empty `args` removes it. Its agents are told from their next turn on. Only the issuer is
    /// answered.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            #[serde(borrow)]
            text: Option<&'a str>,
        }
        let Arguments { text: briefing } = arguments(self.description(), args)?;
        if let Some(text) = briefing {
            Briefing::new(text).map_err(|e| CommandError::InvalidArguments {
                command: BRIEFING_COMMAND_NAME.to_string(),
                reason: e.to_string(),
            })?;
        }
        let channel = context.channel_loop().channel();
        let summary = channel.summary.as_ref().map(|summary| summary.as_str());
        context
            .channel_loop()
            .controller()
            .set_purpose(context.security_context(), summary, briefing)
            .await
            .map_err(|e| command_error(BRIEFING_COMMAND_NAME, &e.into()))?;
        Ok(CommandOutput::private(match briefing {
            Some(_) => "The briefing of this channel is set.",
            None => "The briefing of this channel is removed.",
        }))
    }
}
