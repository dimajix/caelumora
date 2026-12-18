//! What commands are made of, whoever runs them (issues 28, 269, 583): each an operation as a
//! person invokes it (`crate::operation::Operation`); the set they are found in (`CommandSet`);
//! the arguments a line gives one (`read_arguments`, issues 574, 645) and how one fails
//! (`CommandError`). Each kind of command adds how it is carried out and where it comes from: a
//! session's the kernel's `ChannelCommand`, which components contribute (`CommandProvider`), the
//! terminal's its `TerminalCommand`. What a person invokes of an agent is an operation of its
//! tools, made a call (issue 645).

use crate::component::{ComponentError, ComponentResult};
use crate::operation::{ArgumentsError, Operation};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::security::Refused;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;
use std::fmt::Debug;
use std::sync::Arc;

/// Why a command did not run. The messages are meant for the user who
/// issued it (see `crate::error::user_message_with`).
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("No command given. Type /help for the list of commands, or start with // to send a message that begins with a slash.")]
    Empty,
    /// Also the answer for a command the user may not see, so that hidden
    /// commands cannot be found by trying names.
    #[error("Unknown command /{0}. Type /help for the list of commands.")]
    Unknown(String),
    #[error("You are not permitted to run /{command}.")]
    Forbidden {
        command: String,
        #[source]
        refused: Refused,
    },
    #[error("/{command}: {reason}")]
    InvalidArguments { command: String, reason: String },
    /// What the command acts on was refused, as whoever refused it words it - not by which rule:
    /// the refusal of a command that holds no `Refused`, a plugin's (issue 596), as a tool answers
    /// it (`ToolError::PermissionDenied`).
    #[error("/{command} refused: {reason}")]
    PermissionDenied { command: String, reason: String },
    #[error("/{command} failed: {reason}")]
    Failed { command: String, reason: String },
}

pub type CommandResult<T> = Result<T, CommandError>;

impl CommandError {
    /// How a call of the command ended where it failed so, and why, in the words its invoker is
    /// told (issue 690): one nobody may invoke as an unknown tool, named; a refusal as forbidden,
    /// by what was refused or as its refuser words it; arguments as invalid; anything else as
    /// failed - the one status and reason a person's call is answered with
    /// (`CallRecord::ended`) and a model told it by (`ToolError`).
    pub fn ended(&self) -> (ToolResultStatus, String) {
        match self {
            CommandError::Unknown(name) => (ToolResultStatus::UnknownTool, name.clone()),
            CommandError::Forbidden { refused, .. } => {
                (ToolResultStatus::Forbidden, refused.to_string())
            }
            CommandError::PermissionDenied { reason, .. } => {
                (ToolResultStatus::Forbidden, reason.clone())
            }
            CommandError::InvalidArguments { reason, .. } => {
                (ToolResultStatus::InvalidArguments, reason.clone())
            }
            CommandError::Failed { reason, .. } => (ToolResultStatus::Failed, reason.clone()),
            CommandError::Empty => (ToolResultStatus::Failed, self.to_string()),
        }
    }
}

/// The arguments the rest of a line, `line`, gives `command` (issues 574, 583, 645): the object
/// its parameters read of it (`Parameters::read_line`). Whoever runs a command - the
/// `CommandExecutor`, the terminal, an agent making a person's call - reads them once the command
/// may be run, so that no command splits its line or refuses it itself; what the arguments name is
/// the command's to find.
///
/// # Errors
/// `CommandError::InvalidArguments` if the line gives arguments to a command that takes none,
/// leaves out one it requires, or gives a value its parameter does not take.
pub fn read_arguments(command: &OperationDescription, line: &str) -> CommandResult<Value> {
    command.parameters.read_line(line).map_err(|e| CommandError::InvalidArguments {
        command: command.name.to_string(),
        reason: e.to_string(),
    })
}

/// A call of a command whose arguments are not what it reads (`crate::operation::arguments`),
/// told as the command's: never where they were read by its parameters, as a command's are.
impl From<ArgumentsError> for CommandError {
    fn from(error: ArgumentsError) -> Self {
        CommandError::InvalidArguments {
            command: error.operation.to_string(),
            reason: error.reason,
        }
    }
}

/// The commands of whoever runs them - a session's, from the global ones and the session's own;
/// the terminal's, of no component -, each found by the line it begins (issue 560), no two that a
/// line could not tell apart. Generic over the kind of command, since what a command is given to
/// run with is its kind's; finding one and refusing two that collide are the same for every kind.
/// Where the commands come from is up to whoever runs them: the kernel's components contribute a
/// session's (`CommandProvider`), the terminal has its own. Who may invoke, see and run one is
/// asked by whoever finds and runs it: for the channel's, the session's operations as their issuer
/// reaches them and the `CommandExecutor` (`SessionOperations`, issues 516, 645).
#[derive(Debug)]
pub struct CommandSet<C: ?Sized> {
    commands: Vec<Arc<C>>,
}

impl<C: ?Sized + Operation> CommandSet<C> {
    /// The commands of `origins`, each the commands of one origin with the words that name it -
    /// `component 'help'`, `the terminal` -, should one of them not be a command name or another
    /// collide with it.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if a name or alias of them is no command name - one taken
    /// unchecked (`OperationName::fixed`) -, if two names of one of them begin one another, or if
    /// two of them collide (`OperationDescription::collides_with`): that is a mistake in the
    /// configuration, and resolving it by order or by the longer name would silently hide one.
    pub fn new(origins: Vec<(String, Vec<Arc<C>>)>) -> ComponentResult<Self> {
        let mut found: Vec<(Arc<C>, String)> = Vec::new();
        for (origin, commands) in origins {
            for command in commands {
                let described = command.description();
                if let Some(name) =
                    described.names().find(|name| OperationName::new(name.as_str()).is_err())
                {
                    return Err(ComponentError::InvalidConfig(format!(
                        "{origin} provides a command named '{name}', which is no command name"
                    )));
                }
                let names: Vec<&OperationName> = described.names().collect();
                if let Some((_, name)) = names.iter().enumerate().find(|(i, name)| {
                    names[i + 1..].iter().any(|other| name.begins(other) || other.begins(name))
                }) {
                    return Err(ComponentError::InvalidConfig(format!(
                        "command /{} of {origin} has names a line cannot tell apart: '{name}' and \
                         another of its names begin one another",
                        described.name
                    )));
                }
                if let Some((existing, other)) =
                    found.iter().find(|(c, _)| c.description().collides_with(described))
                {
                    return Err(ComponentError::InvalidConfig(format!(
                        "command /{} of {origin} and command /{} of {other} cannot be told apart: \
                         a name of one begins a name of the other",
                        described.name,
                        existing.description().name
                    )));
                }
                found.push((command, origin.clone()));
            }
        }
        Ok(Self { commands: found.into_iter().map(|(command, _)| command).collect() })
    }

    /// A set without commands.
    pub fn empty() -> Self {
        Self { commands: Vec::new() }
    }

    /// The command `line` begins with - by its name or an alias - and the rest of the line, its
    /// arguments (`OperationDescription::strip_from`); at most one, since none of the set collide.
    pub fn find<'a>(&self, line: &'a str) -> Option<(&Arc<C>, &'a str)> {
        self.commands.iter().find_map(|c| c.description().strip_from(line).map(|args| (c, args)))
    }

    /// The command named `name` - by its name, not an alias -, if the set has it: as an operation
    /// of the session is invoked by its name (`SessionOperationsWriter::invoke`, issue 645).
    pub fn named(&self, name: &OperationName) -> Option<&Arc<C>> {
        self.commands.iter().find(|c| c.description().name == *name)
    }

    /// The descriptions of the commands, sorted by name: the order components are built in follows
    /// their dependencies, not the configuration, so it is no order to show.
    pub fn descriptions(&self) -> Vec<OperationDescription> {
        let mut commands: Vec<OperationDescription> =
            self.commands.iter().map(|c| c.description().clone()).collect();
        commands.sort_by(|l, r| l.name.cmp(&r.name));
        commands
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::arguments;
    use caelumora_domain::operation::{Parameter, Parameters};
    use serde::Deserialize;
    use serde_json::json;

    /// A command of the tests, which does nothing but describe itself.
    #[derive(Debug)]
    struct Described(OperationDescription);

    impl Operation for Described {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    fn command(name: &'static str, aliases: &[&'static str]) -> OperationDescription {
        OperationDescription {
            aliases: aliases.iter().map(|alias| OperationName::fixed(alias)).collect(),
            ..OperationDescription::new(OperationName::fixed(name))
        }
    }

    /// The commands `commands` of the origin named `origin`.
    fn origin(
        origin: &str,
        commands: Vec<OperationDescription>,
    ) -> (String, Vec<Arc<dyn Operation>>) {
        let commands =
            commands.into_iter().map(|c| Arc::new(Described(c)) as Arc<dyn Operation>).collect();
        (origin.to_string(), commands)
    }

    /// A command that names no parameters takes no arguments (issue 574), one with a required
    /// parameter is not run without it (issue 583); what it is given is read by its parameters
    /// (issue 645), and what that names it finds itself.
    #[test]
    fn a_command_takes_the_arguments_its_parameters_read() {
        let list = command("participant list", &[]);
        assert_eq!(read_arguments(&list, "").unwrap(), json!({}));
        assert_eq!(read_arguments(&list, "  ").unwrap(), json!({}), "whitespace is none");
        assert!(
            matches!(
                read_arguments(&list, "everyone"),
                Err(CommandError::InvalidArguments { ref command, ref reason })
                    if command == "participant list" && reason == "it takes no arguments"
            ),
            "refused"
        );
        let add = OperationDescription {
            parameters: Parameters::new([Parameter::required("name")]),
            ..command("participant add", &[])
        };
        assert_eq!(read_arguments(&add, "Bob Smith").unwrap(), json!({ "name": "Bob Smith" }));
        assert!(
            matches!(
                read_arguments(&add, " "),
                Err(CommandError::InvalidArguments { ref reason, .. })
                    if reason == "it takes <name>"
            ),
            "required"
        );
        let wakeup = OperationDescription {
            parameters: Parameters::new([Parameter::optional("agent")]),
            ..command("agent wakeup", &[])
        };
        assert_eq!(read_arguments(&wakeup, "").unwrap(), json!({}), "not required");
        #[derive(Deserialize, Debug, PartialEq)]
        struct Wanted {
            agent: Option<String>,
        }
        let read = |line| {
            let args = read_arguments(&wakeup, line).unwrap();
            arguments::<Wanted>(&wakeup, &args).map_err(CommandError::from)
        };
        assert_eq!(read("@bob").unwrap(), Wanted { agent: Some("@bob".to_string()) });
        assert_eq!(read("").unwrap(), Wanted { agent: None }, "read as a tool reads its call's");
    }

    #[test]
    fn a_command_is_found_by_the_line_it_begins_and_by_its_name() {
        let commands = CommandSet::new(vec![
            origin("component 'participant'", vec![command("participant add", &["add"])]),
            origin("component 'help'", vec![command("help", &[])]),
        ])
        .expect("no two collide");
        let found =
            |line| commands.find(line).map(|(c, args)| (c.description().name.to_string(), args));
        let add = Some(("participant add".to_string(), "Bob Smith"));
        assert_eq!(found("participant  add Bob Smith"), add);
        assert_eq!(found("add Bob Smith"), add);
        assert_eq!(found("help"), Some(("help".to_string(), "")));
        assert_eq!(found("participant"), None);
        assert_eq!(found("adder"), None);
        let named = |name| {
            commands.named(&OperationName::fixed(name)).map(|c| c.description().name.to_string())
        };
        assert_eq!(named("participant add"), Some("participant add".to_string()), "by its name");
        assert_eq!(named("add"), None, "not by an alias");
    }

    #[test]
    fn commands_a_line_could_not_tell_apart_are_a_configuration_error() {
        for (left, right) in [
            (command("help", &[]), command("help", &[])),
            (command("channel", &[]), command("channel list", &[])),
            (command("participant add", &["add"]), command("add", &[])),
            (command("participant add", &["add"]), command("nudge", &["add more"])),
        ] {
            let (left_name, right_name) = (left.name.to_string(), right.name.to_string());
            let error =
                CommandSet::new(vec![origin("one", vec![left]), origin("two", vec![right])])
                    .expect_err("one would hide the other");
            let message = error.to_string();
            assert!(
                message.contains(&format!("/{left_name}"))
                    && message.contains(&format!("/{right_name}")),
                "{message}"
            );
            assert!(message.contains("of one") && message.contains("of two"), "{message}");
        }
        // Two commands of one origin, as the terminal's are.
        let (exit, quit_now) = (command("exit", &["quit"]), command("quit now", &[]));
        let error = CommandSet::new(vec![origin("the terminal", vec![exit, quit_now])])
            .expect_err("one would hide the other");
        assert!(error.to_string().contains("of the terminal"), "{error}");
        for alone in [
            command("participant add", &["participant"]),
            command("add more", &["add"]),
            command("add", &["add"]),
        ] {
            let error = CommandSet::new(vec![origin("one", vec![alone])])
                .expect_err("its own names cannot be told apart");
            assert!(error.to_string().contains("of one"), "{error}");
        }
    }

    #[test]
    fn a_name_taken_unchecked_is_checked_with_the_set() {
        for (name, aliases) in [("Help", &[][..]), ("channel  list", &[]), ("add", &["a b "][..])] {
            let error = CommandSet::new(vec![origin("odd", vec![command(name, aliases)])])
                .expect_err("no command name");
            assert!(error.to_string().contains("odd provides"), "{error}");
        }
    }
}
