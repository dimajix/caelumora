//! The built-in `/help` command (issues 28, 560).

use crate::command::{ChannelCommand, CommandContext};
use crate::component::ComponentRegistry;
use async_trait::async_trait;
use caelumora_api::command::{arguments, Command, CommandError, CommandProvider, CommandResult};
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::command::{self, help_topic, CommandDescription, CommandOutput, HELP_KIND};
use caelumora_domain::operation::{Parameter, ParameterKind, Parameters};
use caelumora_domain::value::command_name::CommandName;
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;

pub const HELP_COMMAND_NAME: &str = "help";

/// `/help [group or command]`: lists the commands the user may see - all, or those of a group
/// (issue 560) -, or describes one, found by its name or a short form. The answer is for the user
/// alone.
#[derive(Debug)]
pub struct HelpCommand(CommandDescription);

impl HelpCommand {
    /// The command, as `/help` tells it.
    pub fn new() -> Self {
        Self(CommandDescription {
            name: CommandName::fixed(HELP_COMMAND_NAME),
            aliases: Vec::new(),
            description: "Lists the commands you can use, those of a group, or describes one."
                .to_string(),
            parameters: Parameters::new([
                Parameter::optional("group or command").of_kind(ParameterKind::Command)
            ]),
            owners_only: false,
        })
    }
}

impl Default for HelpCommand {
    fn default() -> Self {
        Self::new()
    }
}

impl Command for HelpCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

/// What `/help` reads of its arguments (issue 645): what it is asked about, if anything - by the
/// channel's `/help`, and by the terminal's, which tells of its own commands by the same
/// parameters.
#[derive(Deserialize)]
pub struct HelpArguments<'a> {
    #[serde(rename = "group or command", borrow)]
    pub topic: Option<&'a str>,
}

/// The commands the agents of the channel carry out that the issuer may see (issue 269), by name,
/// each with the handles of the agents that do (`command::agents_commands`).
async fn agents_commands(context: &CommandContext<'_>) -> Vec<(CommandDescription, Vec<String>)> {
    let agents = context.channel.agent_commands(&context.issuer.security_context()).await;
    command::agents_commands(agents.into_iter().filter_map(|(agent, commands)| {
        agent.handle.map(|handle| (format!("@{handle}"), commands))
    }))
}

#[async_trait]
impl ChannelCommand for HelpCommand {
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let HelpArguments { topic } = arguments(self.description(), args)?;
        let wanted = topic.unwrap_or_default();
        let visible = context
            .executor
            .visible(&context.issuer.security_context(), &context.channel.security_attributes())
            .await;
        let of_agents = agents_commands(context).await;
        // Unknown and invisible alike, as for running a command.
        let unknown = || CommandError::Unknown(wanted.trim_start_matches('/').to_string());
        let topic = help_topic(wanted).map_err(|_| unknown())?;
        if let Some(name) = &topic {
            if let Some(command) = visible.iter().find(|c| c.is_named(name)) {
                return Ok(CommandOutput::private(command.help_line()));
            }
            if let Some((command, handles)) = of_agents.iter().find(|(c, _)| c.is_named(name)) {
                return Ok(CommandOutput::private(format!(
                    "{} Carried out by {}.",
                    command.agent_help_line(),
                    handles.join(", ")
                )));
            }
        }

        // All of them, or those of the group asked for: whose name begins with it.
        let in_group =
            |command: &CommandDescription| topic.as_ref().is_none_or(|g| g.begins(&command.name));
        let listed: Vec<&CommandDescription> = visible.iter().filter(|c| in_group(c)).collect();
        let of_agents: Vec<_> = of_agents.iter().filter(|(c, _)| in_group(c)).collect();
        if listed.is_empty() && of_agents.is_empty() {
            return Err(unknown());
        }
        let mut text = match &topic {
            Some(group) => format!("Commands of `/{group}`:\n\n"),
            None => String::from("Commands:\n\n"),
        };
        for command in listed {
            text.push_str(&format!("- {}\n", command.help_line()));
        }
        if !of_agents.is_empty() {
            text.push_str("\nCommands the agents here carry out - name the agent, or `@all`:\n\n");
            for (command, handles) in of_agents {
                text.push_str(&format!(
                    "- {} ({})\n",
                    command.agent_help_line(),
                    handles.join(", ")
                ));
            }
        }
        text.push_str("\nStart a message with `//` to send it with a leading slash.");
        Ok(CommandOutput::private(text))
    }
}

/// Registers the kind `help` with `registry`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new(HELP_KIND).provides::<dyn CommandProvider<dyn ChannelCommand>>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            let help: Vec<Arc<dyn ChannelCommand>> = vec![Arc::new(HelpCommand::new())];
            facets.insert::<dyn CommandProvider<dyn ChannelCommand>>(Arc::new(help));
            Ok(facets)
        },
    )
}
