//! User commands (issue 28): a line that starts with `/`, a command of the system or of an agent,
//! such as `/help` or `/wakeup`.
//!
//! Commands are recognised by the frontends, which send them to the channel as commands instead of
//! as messages; [`parse_input`] is the rule they follow. Which command a line is, and where its
//! arguments begin, is decided by the commands it is run among (issue 560). What a command does is
//! up to the command itself (`caelumora_api::operation::Operation`, issues 583, 645), which a
//! component contributes; what it says of itself is its `OperationDescription` (`operation`).

use crate::component::{ComponentConfig, ComponentDescriptor};
use crate::operation::OperationDescription;
use crate::value::operation_name::OperationName;
use crate::value::ValueError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Unlike every other kind constant, these live in the domain, not next to their component in the
// kernel: `default_commands` - the serde default of `AppConfig::commands` - names them, and the
// domain does not know the kernel (issue 101).

/// Component kind of the built-in `/help` command.
pub const HELP_KIND: &str = "help";
/// Component kind of the built-in command group `participant` (issue 560).
pub const PARTICIPANT_GROUP_KIND: &str = "participant";
/// Component kind of the built-in command group `agent` (issue 560).
pub const AGENT_GROUP_KIND: &str = "agent";
/// Component kind of the built-in command group `channel` (issue 560).
pub const CHANNEL_GROUP_KIND: &str = "channel";

/// What `/help` is asked about by `topic`, the words of its parameter - a leading slash
/// ignored -, wherever it is answered (issue 560): `None` for every command; else the name its
/// words make, of one command - by its name or a short form (`OperationDescription::is_named`) - or
/// of a group, the commands whose names it begins (`OperationName::begins`).
///
/// # Errors
/// `ValueError` if its words make no command name: no command or group is named so.
pub fn help_topic(topic: &str) -> Result<Option<OperationName>, ValueError> {
    let words: Vec<&str> = topic.trim().trim_start_matches('/').split_whitespace().collect();
    match words.is_empty() {
        true => Ok(None),
        false => OperationName::new(words.join(" ")).map(Some),
    }
}

/// Whom `line`, the rest of the line of an agent's command, names (issue 269) - its first word, a
/// handle or a group handle - and what follows it, the command's own, from its first word on;
/// `None` where nothing follows the first word, not even whitespace - it may still be typed
/// (issue 579).
pub fn addressed(line: &str) -> (&str, Option<&str>) {
    match line.split_once(char::is_whitespace) {
        Some((whom, rest)) => (whom, Some(rest.trim_start())),
        None => (line, None),
    }
}

/// The commands the agents `agents` carry out - each agent by its handle as it is typed (`@bob`),
/// with its commands -, each once and sorted by name, with the handles of the agents that carry it
/// out: how `/help` lists them and a frontend completes them (issues 269, 579).
pub fn agents_commands(
    agents: impl IntoIterator<Item = (String, Vec<OperationDescription>)>,
) -> Vec<(OperationDescription, Vec<String>)> {
    let mut by_name: BTreeMap<OperationName, (OperationDescription, Vec<String>)> = BTreeMap::new();
    for (handle, commands) in agents {
        for command in commands {
            let (_, handles) =
                by_name.entry(command.name.clone()).or_insert_with(|| (command, Vec::new()));
            handles.push(handle.clone());
        }
    }
    by_name.into_values().collect()
}

/// How what a command answers reaches whom: its issuer alone, the whole channel, or its recorded
/// call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandVisibility {
    /// Told the user who issued the command alone, e.g. `/help`.
    Private,
    /// Told everybody in the channel, e.g. `/wakeup`, whose effect concerns all.
    Channel,
    /// Told by the call it recorded, e.g. `/workspace run` (issue 690): a command that records the
    /// call it was issued by answers by that call's result alone, where the call was made - how it
    /// failed too -, and tells its issuer nothing beside it.
    Call,
}

/// What a command answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub text: String,
    pub visibility: CommandVisibility,
}

impl CommandOutput {
    pub fn private(text: impl Into<String>) -> Self {
        Self { text: text.into(), visibility: CommandVisibility::Private }
    }

    pub fn channel(text: impl Into<String>) -> Self {
        Self { text: text.into(), visibility: CommandVisibility::Channel }
    }
}

/// A line of user input, classified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserInput {
    /// Text for the conversation.
    Message(String),
    /// A command: the line after the slash, trimmed - empty for a lone `/`. Which command it is,
    /// and where its arguments begin, is decided by the commands it is run among (issue 560).
    Command(String),
}

/// Classifies a line of user input.
///
/// Input starting with `/` is a command, the rest of the line after the slash. `//` escapes a
/// literal slash, so `//etc/hosts` is the message `/etc/hosts`. A slash anywhere else is plain
/// text.
pub fn parse_input(input: &str) -> UserInput {
    let Some(rest) = input.strip_prefix('/') else {
        return UserInput::Message(input.to_string());
    };
    if rest.starts_with('/') {
        return UserInput::Message(rest.to_string());
    }
    UserInput::Command(rest.trim().to_string())
}

/// The commands a deployment has unless its configuration says otherwise: `/help` and the
/// command groups `participant`, `agent` and `channel`.
pub fn default_commands() -> ComponentConfig {
    ComponentConfig {
        component_nodes: vec![
            ComponentDescriptor::new("help", HELP_KIND),
            ComponentDescriptor::new("participant", PARTICIPANT_GROUP_KIND),
            ComponentDescriptor::new("agent", AGENT_GROUP_KIND),
            ComponentDescriptor::new("channel", CHANNEL_GROUP_KIND),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(line: &str) -> UserInput {
        UserInput::Command(line.to_string())
    }

    #[test]
    fn a_leading_slash_makes_a_command_of_the_rest_of_the_line() {
        assert_eq!(parse_input("/help"), command("help"));
        assert_eq!(parse_input("/wakeup sassy"), command("wakeup sassy"));
        assert_eq!(parse_input("/channel   list  "), command("channel   list"));
        assert_eq!(parse_input("/help\twakeup"), command("help\twakeup"));
    }

    #[test]
    fn a_double_slash_escapes_a_literal_slash() {
        assert_eq!(
            parse_input("//etc/hosts is missing"),
            UserInput::Message("/etc/hosts is missing".to_string())
        );
        assert_eq!(parse_input("//"), UserInput::Message("/".to_string()));
    }

    #[test]
    fn a_slash_elsewhere_is_text() {
        assert_eq!(parse_input("see /etc/hosts"), UserInput::Message("see /etc/hosts".to_string()));
        assert_eq!(parse_input(" /help"), UserInput::Message(" /help".to_string()));
    }

    #[test]
    fn a_lone_slash_is_an_empty_command() {
        assert_eq!(parse_input("/"), command(""));
        assert_eq!(parse_input("/  "), command(""));
    }

    #[test]
    fn the_default_commands_are_the_built_in_ones() {
        let kinds: Vec<String> =
            default_commands().component_nodes.into_iter().map(|n| n.kind).collect();
        let groups = [PARTICIPANT_GROUP_KIND, AGENT_GROUP_KIND, CHANNEL_GROUP_KIND];
        assert_eq!(kinds, [&[HELP_KIND][..], &groups].concat());
    }

    fn named(name: &str) -> OperationDescription {
        OperationDescription::new(OperationName::new(name).unwrap())
    }

    /// `/help` asks about every command without words, else about the name its words make,
    /// however they are separated; words no command name is made of name nothing.
    #[test]
    fn help_is_asked_about_the_name_its_words_make() {
        let topic = |args| help_topic(args).map(|t| t.map(|name| name.to_string()));
        assert_eq!(topic("  ").ok(), Some(None));
        assert_eq!(topic(" /participant   add ").ok(), Some(Some("participant add".to_string())));
        assert!(topic("Participant").is_err());
    }

    /// Issue 579: an agent's command names its agent by its first word; the rest is its own, from
    /// its first word on - nothing yet while the first word is typed.
    #[test]
    fn an_agent_s_command_names_its_agent_by_its_first_word() {
        assert_eq!(addressed("@bob 2 steps "), ("@bob", Some("2 steps ")));
        assert_eq!(addressed("@bob "), ("@bob", Some("")));
        assert_eq!(addressed("@bo"), ("@bo", None));
    }

    /// Issue 579: the agents' commands are gathered by name, each with the handles of the agents
    /// that carry it out, sorted by name.
    #[test]
    fn the_agents_commands_are_gathered_by_name_with_their_agents() {
        let gathered = agents_commands([
            ("@bob".to_string(), vec![named("compact"), named("skill")]),
            ("@rex".to_string(), vec![named("compact")]),
        ]);
        let gathered: Vec<(String, Vec<String>)> =
            gathered.into_iter().map(|(c, handles)| (c.name.to_string(), handles)).collect();
        assert_eq!(
            gathered,
            [
                ("compact".to_string(), vec!["@bob".to_string(), "@rex".to_string()]),
                ("skill".to_string(), vec!["@bob".to_string()]),
            ]
        );
    }
}
