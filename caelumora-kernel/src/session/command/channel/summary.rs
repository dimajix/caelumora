//! The built-in `/channel summary` command (issue 560).

use crate::session::command::{command_error, ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::value::text::Summary;
use serde::Deserialize;
use serde_json::Value;

const SUMMARY_COMMAND_NAME: &str = "channel summary";

/// `/channel summary [text]`: says in a line what the channel the command is issued in is for.
#[derive(Debug)]
pub(super) struct SummaryCommand(OperationDescription);

impl SummaryCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Says in a line what this channel is for; without a text, removes it.".to_string(),
            ),
            parameters: Parameters::new([Parameter::optional("text")]),
            requires_approval: true,
            heard: true,
            ..OperationDescription::new(OperationName::fixed(SUMMARY_COMMAND_NAME))
        })
    }
}

impl Operation for SummaryCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for SummaryCommand {
    /// Runs `/channel summary` with `args`: the summary of the channel the command is issued in,
    /// its briefing kept (`ChannelController::set_purpose`, which asks `UpdateChannel`); an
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
        let Arguments { text: summary } = arguments(self.description(), args)?;
        if let Some(text) = summary {
            Summary::new(text).map_err(|e| CommandError::InvalidArguments {
                command: SUMMARY_COMMAND_NAME.to_string(),
                reason: e.to_string(),
            })?;
        }
        let channel = context.channel_loop().channel();
        let briefing = channel.briefing.as_ref().map(|briefing| briefing.as_str());
        context
            .channel_loop()
            .controller()
            .set_purpose(context.security_context(), summary, briefing)
            .await
            .map_err(|e| command_error(SUMMARY_COMMAND_NAME, &e.into()))?;
        Ok(CommandOutput::private(match summary {
            Some(_) => "The summary of this channel is set.",
            None => "The summary of this channel is removed.",
        }))
    }
}
