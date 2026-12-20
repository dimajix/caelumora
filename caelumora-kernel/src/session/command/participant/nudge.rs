//! The built-in `/participant nudge` command (issues 278, 560), `/nudge` for short.

use crate::session::channel::ChannelError;
use crate::session::command::{command_error, named_one, ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{
    Invokers, OperationDescription, Parameter, ParameterKind, Parameters,
};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const NUDGE_COMMAND_NAME: &str = "participant nudge";

/// `/participant nudge <participant>`: asks someone in the channel to respond to the conversation
/// as it stands, without a message. `/nudge` for short.
#[derive(Debug)]
pub(super) struct NudgeCommand(OperationDescription);

impl NudgeCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("nudge")],
            summary: Some(
                "Asks the participant named to respond to the conversation as it stands, \
                          without a message."
                    .to_string(),
            ),
            parameters: Parameters::new([
                Parameter::required("participant").of_kind(ParameterKind::Participant)
            ]),
            invokers: Invokers::Person,
            ..OperationDescription::new(OperationName::fixed(NUDGE_COMMAND_NAME))
        })
    }
}

impl Operation for NudgeCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for NudgeCommand {
    /// Runs `/participant nudge` with `args`: asks the participant named - an agent, another user -
    /// to respond as an `@`-mention would, with nothing said, in the thread it is issued in
    /// (`UserActor::request_response`, issue 602). Only the issuer is told, and the one asked: the
    /// history keeps nothing of it, and the others see the answer.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            participant: &'a str,
        }
        let Arguments { participant: wanted } = arguments(self.description(), args)?;
        let person = context.person(NUDGE_COMMAND_NAME)?;
        let invalid = |reason: &str| CommandError::InvalidArguments {
            command: NUDGE_COMMAND_NAME.to_string(),
            reason: reason.to_string(),
        };
        // Of those who take part in the thread it is issued in (issue 602), where it asks.
        let there: Vec<_> = context
            .channel_loop()
            .participants()
            .into_iter()
            .filter(|m| context.channel_loop().runs_in(m.id, context.thread()))
            .collect();
        let participant =
            named_one(NUDGE_COMMAND_NAME, wanted, there, |m| &m.name, "in this thread")?;
        match person.request_response(participant.id, Some(context.thread())).await {
            Ok(_) => Ok(CommandOutput::private(format!("Asked {} to respond.", participant.name))),
            Err(e) => match e.downcast_ref::<ChannelError>() {
                Some(ChannelError::NudgesItself { .. }) => {
                    Err(invalid("you cannot nudge yourself"))
                }
                _ => Err(command_error(NUDGE_COMMAND_NAME, &e)),
            },
        }
    }
}
