//! The built-in `/channel create` command (issue 560).

use crate::session::command::{command_error, ChannelCommand, CommandContext};
use crate::session::procedure::channel::Create;
use crate::session::ChannelSpec;
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::approval::ApprovalStrategy;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::template::InternalActorTemplate;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const CREATE_COMMAND_NAME: &str = "channel create";

/// `/channel create <name>`: makes a channel in the session, with its issuer in it and an approver.
#[derive(Debug)]
pub(super) struct CreateCommand(OperationDescription);

impl CreateCommand {
    /// The command, as `/help` tells it.
    pub fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Makes a channel of the name given in this session, with you alone in it \
                          and an approver."
                    .to_string(),
            ),
            parameters: Parameters::new([Parameter::required("name")]),
            requires_approval: true,
            ..OperationDescription::new(OperationName::fixed(CREATE_COMMAND_NAME))
        })
    }
}

impl Operation for CreateCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for CreateCommand {
    /// Runs `/channel create` with `args`, the name of the new channel: made as a channel that says
    /// nothing else (`ChannelSpec::new`) but its approver, deciding by `Any` as the web UI's dialog
    /// asks for one - without it, a call needing approval would be denied at once (issue 610) -,
    /// with the issuer alone in it (`session::procedure::channel::Create`, which asks
    /// `CreateChannel` and `UpdateSession`). Only the issuer is answered: the session tells
    /// everyone of the new channel.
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
            command: CREATE_COMMAND_NAME.to_string(),
            reason,
        };
        Name::new(name).map_err(|e| invalid(e.to_string()))?;
        let context_of_issuer = context.security_context();
        let approver = InternalActorTemplate::Approver { strategy: ApprovalStrategy::Any };
        let spec = ChannelSpec { internal_actors: vec![approver], ..ChannelSpec::new(name) };
        context
            .carry_out(|session| Create::new(context_of_issuer, session, spec))
            .await
            .map_err(|e| command_error(CREATE_COMMAND_NAME, &e))?;
        Ok(CommandOutput::private(format!("Created the channel {name}; you take part in it.")))
    }
}
