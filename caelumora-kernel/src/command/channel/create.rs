//! The built-in `/channel create` command (issue 560).

use crate::command::{command_error, ChannelCommand, CommandContext};
use crate::procedure::channel::Create;
use crate::session::ChannelSpec;
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandError, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::approval::ApprovalStrategy;
use caelumora_domain::command::{CommandDescription, CommandOutput};
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::template::InternalActorTemplate;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const CREATE_COMMAND_NAME: &str = "channel create";

/// `/channel create <name>`: makes a channel in the session, with its issuer in it and an approver.
#[derive(Debug)]
pub(super) struct CreateCommand(CommandDescription);

impl CreateCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed(CREATE_COMMAND_NAME),
            aliases: Vec::new(),
            description: "Makes a channel of the name given in this session, with you alone in it \
                          and an approver."
                .to_string(),
            parameters: Parameters::new([Parameter::required("name")]),
            owners_only: false,
        })
    }
}

impl Operation for CreateCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for CreateCommand {
    /// Runs `/channel create` with `args`, the name of the new channel: made as a channel that says
    /// nothing else (`ChannelSpec::new`) but its approver, deciding by `Any` as the web UI's dialog
    /// asks for one - without it, a call needing approval would wait for ever (issue 610) -, with
    /// the issuer alone in it (`procedure::channel::Create`, which asks `CreateChannel` and
    /// `UpdateSession`). Only the issuer is answered: the session tells everyone of the new
    /// channel.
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
        let issuer = context.issuer.security_context();
        let approver = InternalActorTemplate::Approver { strategy: ApprovalStrategy::Any };
        let spec = ChannelSpec { internal_actors: vec![approver], ..ChannelSpec::new(name) };
        context
            .carry_out(|session| Create::new(&issuer, session, spec))
            .await
            .map_err(|e| command_error(CREATE_COMMAND_NAME, &e))?;
        Ok(CommandOutput::private(format!("Created the channel {name}; you take part in it.")))
    }
}
