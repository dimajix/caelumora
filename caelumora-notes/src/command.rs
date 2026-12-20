//! The command `/channel notes` (issues 574, 607): what the agents noted in a channel, read as the
//! channel's, as a notice board is read - of the component `agent_notes`, which a session's
//! components name (the seed's bundle `session-basics`).

use crate::view::AgentNotesBoard;
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{
    Invokers, OperationDescription, Parameter, ParameterKind, Parameters,
};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::command::{
    command_error, ChannelCommand, CommandContext, CommandProvider,
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

const NOTES_COMMAND_NAME: &str = "channel notes";

/// The kind of the component that brings `/channel notes`.
pub const AGENT_NOTES_KIND: &str = "agent_notes";

/// `/channel notes [channel]`: what is noted in a channel.
#[derive(Debug)]
struct NotesCommand(OperationDescription);

impl NotesCommand {
    /// The command, as `/help` tells it.
    fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Shows what the agents noted in this channel, or in the one of this session \
                          named."
                    .to_string(),
            ),
            parameters: Parameters::new([
                Parameter::optional("channel").of_kind(ParameterKind::Channel)
            ]),
            invokers: Invokers::Person,
            ..OperationDescription::new(OperationName::fixed(NOTES_COMMAND_NAME))
        })
    }
}

impl Operation for NotesCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for NotesCommand {
    /// Runs `/channel notes` with `args`: of the channel the command was issued in, or of the one
    /// of the session `args` names (`CommandContext::channel_view_or_named`), the notes its agents
    /// published (`AgentNotesBoard::notes`), by their authors, each note with its number - of a
    /// channel the issuer reads in part, those released to them alone (issue 655). Only the issuer
    /// is answered.
    ///
    /// # Errors
    /// `CommandError::InvalidArguments` if the session has no channel of that name the issuer may
    /// read; `CommandError::Failed` if the session, the channel or an agent's notes cannot be read.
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
        let channel = context.channel_view_or_named(NOTES_COMMAND_NAME, wanted).await?;
        let published =
            channel.notes().await.map_err(|e| command_error(NOTES_COMMAND_NAME, &e.into()))?;
        let mut text = String::new();
        for by in published.iter().filter(|p| !p.notes.is_empty()) {
            text.push_str(&format!("\n{}:\n", by.name));
            for note in &by.notes {
                text.push_str(&format!("- #{} {}\n", note.id, note.text));
            }
        }
        if text.is_empty() {
            return Ok(CommandOutput::private(format!("Nothing is noted in {}.", channel.name())));
        }
        Ok(CommandOutput::private(format!("Noted in {}:\n{}", channel.name(), text.trim_end())))
    }
}

/// Registers the kind `agent_notes` with `registry`: a session's component that brings
/// `/channel notes`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new(AGENT_NOTES_KIND).provides::<dyn CommandProvider>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            let commands: Vec<Arc<dyn ChannelCommand>> = vec![Arc::new(NotesCommand::new())];
            facets.insert::<dyn CommandProvider>(Arc::new(commands));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `/channel notes` is a person's alone (issue 645): its counterpart for an agent's model is
    /// `read_notes`, so no model is offered it among the session's operations.
    #[test]
    fn the_channel_notes_are_a_persons_command_alone() {
        assert_eq!(NotesCommand::new().description().invokers, Invokers::Person);
    }
}
