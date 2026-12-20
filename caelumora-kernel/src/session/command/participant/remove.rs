//! The built-in `/participant remove` command (issue 560).

use crate::session::command::{
    command_error, named_one, named_participants, taking_part, ChannelCommand, CommandContext,
};
use crate::session::procedure::participant::LetGo;
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const REMOVE_COMMAND_NAME: &str = "participant remove";

/// `/participant remove <participant>`: takes someone out of the channel.
#[derive(Debug)]
pub(super) struct RemoveCommand(OperationDescription);

impl RemoveCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Removes the participant named from this channel; they stay in the session."
                    .to_string(),
            ),
            parameters: Parameters::new([
                Parameter::required("participant").of_kind(ParameterKind::Participant)
            ]),
            requires_approval: true,
            heard: true,
            ..OperationDescription::new(OperationName::fixed(REMOVE_COMMAND_NAME))
        })
    }
}

impl Operation for RemoveCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for RemoveCommand {
    /// Runs `/participant remove` with `args`: removes the participant named - among those
    /// `/participant list` lists (`taking_part`) and can be named (`named_participants`), found by
    /// name or handle (`named_one`), also one that cannot run - from the channel, not from the
    /// session (`LetGo::removed` with the channel), which asks whether the issuer may change the
    /// channel, or whether they may leave it where they remove themselves (`Exit::removing`). Only
    /// the issuer is answered: the channel tells everyone that someone left.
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
        let participants = named_participants(taking_part(REMOVE_COMMAND_NAME, context).await?);
        let (name, participant) = named_one(
            REMOVE_COMMAND_NAME,
            wanted,
            participants,
            |(name, _)| name,
            "in this channel",
        )?;
        let context_of_issuer = context.security_context();
        let from = Some(context.channel_loop().id());
        context
            .carry_out(|session| LetGo::removed(context_of_issuer, session, participant.id(), from))
            .await
            .map_err(|e| command_error(REMOVE_COMMAND_NAME, &e))?;
        Ok(CommandOutput::private(format!("Removed {name}.")))
    }
}
