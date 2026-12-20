//! The built-in `/channel leave` command (issue 562).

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

const LEAVE_COMMAND_NAME: &str = "channel leave";

/// `/channel leave [agent]`: takes the issuer, or an agent of theirs, out of this channel.
#[derive(Debug)]
pub(super) struct LeaveCommand(OperationDescription);

impl LeaveCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Leaves this channel, or takes the agent named out of it where it is yours to \
                          take out; whoever leaves stays in the session."
                    .to_string(),
            ),
            parameters: Parameters::new([
                Parameter::optional("agent").of_kind(ParameterKind::Agent)
            ]),
            requires_approval: true,
            ..OperationDescription::new(OperationName::fixed(LEAVE_COMMAND_NAME))
        })
    }
}

impl Operation for LeaveCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for LeaveCommand {
    /// Runs `/channel leave` with `args`: the issuer leaves the channel the command was issued in,
    /// or with a name takes the agent of theirs it names out of it - among the agents taking part
    /// they may take out (`ParticipantView::may_leave`), found by name or handle (`named_one`) -,
    /// by their own act (`LetGo::leaving` with the channel, which asks `LeaveChannel`). Neither
    /// leaves the session. The command runs in the issuer's call, so its answer still reaches them
    /// once they left; only they are answered: the channel tells everyone that someone left.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            #[serde(borrow)]
            agent: Option<&'a str>,
        }
        let Arguments { agent } = arguments(self.description(), args)?;
        let name = context.channel_loop().name();
        let (leaving, done) = if let Some(wanted) = agent {
            let mut participants = taking_part(LEAVE_COMMAND_NAME, context).await?;
            participants.retain(|p| p.id().as_agent_id().is_some() && p.may_leave());
            let (agent, participant) = named_one(
                LEAVE_COMMAND_NAME,
                wanted,
                named_participants(participants),
                |(name, _)| name,
                "of yours in this channel",
            )?;
            (participant.id(), format!("{agent} left {name}."))
        } else {
            (context.issuer(), format!("You left {name}."))
        };
        let context_of_issuer = context.security_context();
        let from = Some(context.channel_loop().id());
        context
            .carry_out(|session| LetGo::leaving(context_of_issuer, session, leaving, from))
            .await
            .map_err(|e| command_error(LEAVE_COMMAND_NAME, &e))?;
        Ok(CommandOutput::private(done))
    }
}
