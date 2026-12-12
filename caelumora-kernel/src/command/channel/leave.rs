//! The built-in `/channel leave` command (issue 562).

use crate::command::{
    command_error, named_one, named_participants, taking_part, ChannelCommand, CommandContext,
};
use crate::procedure::participant::LetGo;
use async_trait::async_trait;
use caelumora_api::actor::Actor;
use caelumora_api::command::{arguments, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::command::{CommandDescription, CommandOutput};
use caelumora_domain::operation::{Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const LEAVE_COMMAND_NAME: &str = "channel leave";

/// `/channel leave [agent]`: takes the issuer, or an agent of theirs, out of this channel.
#[derive(Debug)]
pub(super) struct LeaveCommand(CommandDescription);

impl LeaveCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed(LEAVE_COMMAND_NAME),
            aliases: Vec::new(),
            description:
                "Leaves this channel, or takes the agent of yours named out of it; you stay \
                          in the session."
                    .to_string(),
            parameters: Parameters::new([
                Parameter::optional("agent").of_kind(ParameterKind::Agent)
            ]),
            owners_only: false,
        })
    }
}

impl Operation for LeaveCommand {
    fn description(&self) -> &CommandDescription {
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
        let name = context.channel.name();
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
            (context.issuer.id(), format!("You left {name}."))
        };
        let (issuer, from) = (context.issuer.security_context(), Some(context.channel.id()));
        context
            .carry_out(|session| LetGo::leaving(&issuer, session, leaving, from))
            .await
            .map_err(|e| command_error(LEAVE_COMMAND_NAME, &e))?;
        Ok(CommandOutput::private(done))
    }
}
