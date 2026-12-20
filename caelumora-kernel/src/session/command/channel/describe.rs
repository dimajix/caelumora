//! The built-in `/channel describe` command (issue 560).

use crate::session::command::{ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const DESCRIBE_COMMAND_NAME: &str = "channel describe";

/// `/channel describe [channel]`: what a channel is and is for.
#[derive(Debug)]
pub(super) struct DescribeCommand(OperationDescription);

impl DescribeCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some("Describes this channel, or the one of this session named.".to_string()),
            parameters: Parameters::new([
                Parameter::optional("channel").of_kind(ParameterKind::Channel)
            ]),
            ..OperationDescription::new(OperationName::fixed(DESCRIBE_COMMAND_NAME))
        })
    }
}

impl Operation for DescribeCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for DescribeCommand {
    /// Runs `/channel describe` with `args`: the channel the command was issued in, or the one of
    /// the session `args` names (`CommandContext::channel_view_or_named`) - with its summary,
    /// briefing, classification and language, its own or else its session's - of a channel read in
    /// part neither summary nor briefing, which it does not show (issue 655). Only the
    /// issuer is answered.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            #[serde(borrow)]
            channel: Option<&'a str>,
        }
        let Arguments { channel: wanted } = arguments(self.description(), args)?;
        let channel = context.channel_view_or_named(DESCRIBE_COMMAND_NAME, wanted).await?;
        let whole = channel.whole();
        let said = |text: Option<&str>| match text {
            Some(text) => text.to_string(),
            None if whole => "nothing said".to_string(),
            None => "not shown, the channel read in part".to_string(),
        };
        let language = match (channel.language(), channel.effective_language()) {
            (Some(own), _) => own.as_str().to_string(),
            (None, Some(session)) => format!("{}, the session's", session.as_str()),
            (None, None) => "none in particular".to_string(),
        };
        Ok(CommandOutput::private(format!(
            "Channel {}\n\nSummary: {}\nBriefing: {}\nClassification: {}\nLanguage: {}",
            channel.name(),
            said(channel.summary().map(|s| s.as_str())),
            said(channel.briefing().map(|b| b.as_str())),
            channel.classification(),
            language
        )))
    }
}
