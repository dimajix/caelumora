//! The built-in `/participant add` command (issues 555, 560), `/add` for short.

use crate::session::command::{command_error, names, ChannelCommand, CommandContext};
use crate::session::procedure::participant::TakeIn;
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::HistoryAccess;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::name::{Name, NameMatch};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const ADD_COMMAND_NAME: &str = "participant add";

/// `/participant add <name>`: brings the user or the agent named into the channel, and into its
/// session first if not in it yet (`TakeIn::added`), sharing the whole history.
/// `/add` for short.
#[derive(Debug)]
pub(super) struct AddCommand(OperationDescription);

impl AddCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("add")],
            summary: Some("Brings the user or agent named into this channel, and into the session if not in it yet; they see the whole history.".to_string()),
            parameters: Parameters::new([Parameter::required("name")]),
            requires_approval: true,
            heard: true,
            ..OperationDescription::new(OperationName::fixed(ADD_COMMAND_NAME))
        })
    }
}

impl Operation for AddCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for AddCommand {
    /// Runs `/participant add` with `args`. The name is found from the channel
    /// (`SessionView::candidates` by the whole name): of several of one name the nearest; several
    /// equally near are refused with their names. Only the issuer is answered: the channel tells
    /// everyone that someone joined.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            name: &'a str,
        }
        let Arguments { name: wanted } = arguments(self.description(), args)?;
        let invalid = |reason: String| CommandError::InvalidArguments {
            command: ADD_COMMAND_NAME.to_string(),
            reason,
        };
        let nobody = || invalid(format!("nobody '{wanted}' to add"));
        let name = Name::new(wanted).map_err(|_| nobody())?;
        let failed = |e: Error| command_error(ADD_COMMAND_NAME, &e);
        let channel_id = context.channel_loop().id();
        let found = context
            .session_view(ADD_COMMAND_NAME)
            .await?
            .candidates(&NameMatch::Exact(name), Some(channel_id))
            .await
            .map_err(|e| failed(e.into()))?;
        match found.as_slice() {
            [] => Err(nobody()),
            [one] if one.in_channel => {
                Ok(CommandOutput::private(format!("{} takes part already.", one.name)))
            }
            [one] => {
                let context_of_issuer = context.security_context();
                let into = Some((channel_id, HistoryAccess::All));
                context
                    .carry_out(|session| TakeIn::added(context_of_issuer, session, one.id, into))
                    .await
                    .map_err(failed)?;
                Ok(CommandOutput::private(format!("Added {}.", one.name)))
            }
            several => {
                let several: Vec<String> = several
                    .iter()
                    .map(|candidate| match candidate.id {
                        ActorId::User(_) => format!("the user {}", candidate.name),
                        _ => format!("the agent {}", candidate.name),
                    })
                    .collect();
                Err(invalid(format!(
                    "'{}' names {}, who are equally near; add them in the web UI",
                    wanted,
                    names(&several)
                )))
            }
        }
    }
}
