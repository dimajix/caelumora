//! User commands (issue 28): components contribute the commands run on the channel
//! (`ChannelCommand`, issue 583) through `CommandProvider`, and a session's `CommandExecutor` finds
//! and runs them on behalf of a user. What a person asks of an agent is an operation of its tools,
//! which the agent makes a call of in a turn of its own once the channel admitted the request
//! (issues 269, 645).
//!
//! Commands are for people - agents act through tools. They are issued
//! through `UserActor::execute_command`, on behalf of the user the actor
//! stands for, and never enter the conversation as something said; what one
//! sends in their name - a call they made, `/workspace run` (issue 587) -
//! does, as theirs.
//!
//! A component's functions, operations that need no host, are commands of the channel too
//! (`function`, issue 645). The built-in command components live here too, one file per command,
//! each its type. What every command is made of - `Operation`, the `CommandSet`, the
//! `CommandError` - is the API's (`caelumora_api::operation`, `caelumora_api::command`, issues 516,
//! 583, 645).

pub(crate) mod agent;
pub(crate) mod channel;
mod function;
pub mod help;
pub(crate) mod participant;
pub(crate) mod workspace;

pub use agent::CANCEL_COMMAND_NAME;
pub(crate) use function::command_providers;
pub use workspace::{RUN_COMMAND_NAME, SHELL_KIND};

use crate::actor::user::UserActor;
use crate::channel::ChannelLoop;
use crate::component::ComponentRegistry;
use crate::error::{refusal, user_message};
use crate::procedure::Procedure;
use crate::session::{SessionError, SessionLoop};
use crate::view::{ChannelView, ParticipantView, SessionView, Viewer, Views};
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::command::{read_arguments, CommandError, CommandResult, CommandSet};
use caelumora_api::component::{ComponentImpl, ComponentResult};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::function::FunctionProvider;
use caelumora_api::operation::Operation;
use caelumora_api::reader::ViewError;
use caelumora_domain::actor::SpanId;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::{CommandOutput, CommandVisibility};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreError;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::{named, Name};
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext};
use serde_json::Value;
use std::fmt::Debug;
use std::sync::Arc;

/// What issuing a command answered at once (see
/// `UserActor::execute_command`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommandReply {
    /// The command's name, without the slash.
    pub command: String,
    /// What it answered: the answer of a command of the channel; for one
    /// sent to agents, which of them were not asked, if any were left out.
    pub output: Option<String>,
    /// `Channel` if the answer was also announced to the channel as a
    /// `CommandExecuted`. The issuer gets it here either way: the channel
    /// does not route an envelope back to its sender.
    pub visibility: CommandVisibility,
    /// For a command sent to agents (issue 269), the span of the requests:
    /// what each agent does of it comes later, as its call and the call's
    /// result (issue 645), in this span.
    pub span_id: Option<SpanId>,
}

/// What a command of the channel runs with: who issued it, the channel, the session's other
/// commands, and the thread it is issued in (issue 602). Deliberately no `Turn` - such a
/// command runs outside of any agent's turn, often because none is
/// running.
pub struct CommandContext<'a> {
    /// The issuing user's actor in the channel: their security context, which
    /// whatever a command does is asked in (`UserActor::security_context`),
    /// whatever it read before; and what a command sends in their name it
    /// sends through it - an actor sends only in its own name (issue 228).
    pub issuer: &'a UserActor,
    pub channel: &'a ChannelLoop,
    pub executor: &'a CommandExecutor,
    /// The thread of the channel it is issued in (issue 602): where what it sends happens.
    pub thread: ThreadId,
}

impl CommandContext<'_> {
    /// The running session the channel belongs to, for the command `command`: what a command acts
    /// on in the session, in the issuer's context (`issuer`).
    ///
    /// # Errors
    /// `CommandError::Failed` if the channel belongs to no session, which a channel a command
    /// runs in always does.
    pub(crate) fn session_loop(&self, command: &str) -> CommandResult<Arc<SessionLoop>> {
        self.channel
            .session_loop()
            .ok_or_else(|| command_error(command, &Error::msg("the channel belongs to no session")))
    }

    /// Carries out the procedure `make` builds for the session the channel belongs to (issue 593) -
    /// a command is an entry point, which makes the procedures it asks for -, failing as its
    /// building block failed (`SessionError::untyped`).
    ///
    /// # Errors
    /// If the channel belongs to no session; as the procedure.
    pub(crate) async fn carry_out<P>(
        &self,
        make: impl FnOnce(SessionId) -> P,
    ) -> Result<P::Output, Error>
    where
        P: Procedure<Error = SessionError>,
    {
        let session = self
            .channel
            .session_loop()
            .ok_or_else(|| Error::msg("the channel belongs to no session"))?;
        let procedure = make(session.id());
        session.procedures().run(procedure).await.map_err(SessionError::untyped)
    }

    /// The views of the session the channel belongs to in the issuer's name - what the issuer may
    /// read there -, for the command `command`.
    ///
    /// # Errors
    /// As `session_loop`.
    pub(crate) fn views(&self, command: &str) -> CommandResult<Views> {
        Ok(self.session_loop(command)?.views(Viewer::new(self.issuer.security_context())))
    }

    /// The session the channel belongs to as the issuer reads it, for the command `command`: its
    /// view, reached through `views`.
    ///
    /// # Errors
    /// `CommandError::Failed` if the channel belongs to no session or the session cannot be read.
    pub(crate) async fn session_view(&self, command: &str) -> CommandResult<SessionView> {
        let views = self.views(command)?;
        views
            .session(self.channel.session_id())
            .await
            .map_err(|e| command_error(command, &e.into()))
    }

    /// The channel the command `command` runs in as the issuer reads it: its view, reached through
    /// `views`.
    ///
    /// # Errors
    /// `CommandError::Failed` if the channel belongs to no session, or the session or the channel
    /// cannot be read.
    pub(crate) async fn channel_view(&self, command: &str) -> CommandResult<ChannelView> {
        let views = self.views(command)?;
        views
            .channel(self.channel.session_id(), self.channel.id())
            .await
            .map_err(|e| command_error(command, &e.into()))
    }

    /// The channel the command `command` runs in, or the one of the session `wanted` names by its
    /// whole name, as the issuer reads it: for a command whose argument names a channel, its own if
    /// none is named. A channel the issuer may not read is named as one that does not exist.
    ///
    /// # Errors
    /// `CommandError::InvalidArguments` if the session has no channel of that name the issuer may
    /// read; `CommandError::Failed` if the channel belongs to no session, or the session or the
    /// channel cannot be read.
    pub async fn channel_view_or_named(
        &self,
        command: &str,
        wanted: Option<&str>,
    ) -> CommandResult<ChannelView> {
        match wanted {
            None => self.channel_view(command).await,
            Some(wanted) => self.channel_named(command, wanted).await,
        }
    }

    /// The channel of the session `wanted` names as the issuer reads it, for the command
    /// `command`: by its whole name, which is the only one of the session
    /// (`SessionView::channel_named`), a channel they may not read named as one that does not
    /// exist.
    ///
    /// # Errors
    /// `CommandError::InvalidArguments` if the session has no channel of that name the issuer may
    /// read; `CommandError::Failed` if the session cannot be read.
    pub(crate) async fn channel_named(
        &self,
        command: &str,
        wanted: &str,
    ) -> CommandResult<ChannelView> {
        let session = self.session_view(command).await?;
        match session.channel_named(wanted).await {
            Ok(channel) => Ok(channel),
            Err(e @ ViewError::NoChannelNamed(_)) => Err(CommandError::InvalidArguments {
                command: command.to_string(),
                reason: e.to_string(),
            }),
            Err(e) => Err(command_error(command, &e.into())),
        }
    }
}

/// A user command run on the channel (issue 583) - `/help`, `/agent wakeup` -: given the channel,
/// not an agent's turn. Its components contribute it through `CommandProvider`, and a session's
/// `CommandExecutor` runs it.
#[async_trait]
pub trait ChannelCommand: Operation {
    /// Runs the command with `args`, the arguments the rest of the input line after its name gives
    /// it, read by its parameters (`read_arguments`): each by its name, one not given left out, a
    /// required one always there; what they name the command finds itself.
    ///
    /// # Errors
    /// `CommandError::InvalidArguments` for arguments it cannot use,
    /// `CommandError::Forbidden` if the action it performs is refused, and
    /// `CommandError::Failed` otherwise.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput>;
}

/// The facet of a component that contributes commands of the channel (issue 583), as a
/// `ToolProvider` contributes an agent's tools.
pub trait CommandProvider: Send + Sync + Debug {
    /// The commands it contributes.
    fn commands(&self) -> Vec<Arc<dyn ChannelCommand>>;
}

/// The commands a component made as it was built, which it contributes as they are.
impl CommandProvider for Vec<Arc<dyn ChannelCommand>> {
    fn commands(&self) -> Vec<Arc<dyn ChannelCommand>> {
        self.clone()
    }
}

/// Finds and runs the commands of the channel - the session's set, run in
/// each of its channels - with the permission checks for seeing and running
/// them: `ShowCommand` and `ExecuteCommand`, with the attributes of the
/// channel they are run in (issue 304), as the `ToolExecutor` does for an
/// agent's tools. Like it, it is no component: how a command runs is the
/// command's own business, and there is nothing about running them to try
/// out. An agent's commands are admitted at the channel's door, with the
/// agent's attributes besides (issue 516).
#[derive(Debug)]
pub struct CommandExecutor {
    access_policy: Arc<dyn AccessPolicy>,
    commands: CommandSet<dyn ChannelCommand>,
}

impl CommandExecutor {
    /// The facets the commands of a session are built for (`Kernel::new_command_executor`), in the
    /// name of its owner: those of `KERNEL_FACETS` and of `LIBRARY_FACETS`.
    pub const COMPONENT_FACETS: &[TypeKey] =
        &[TypeKey::of::<dyn CommandProvider>(), TypeKey::of::<dyn FunctionProvider>()];

    /// The facets of a session's commands the kernel keeps to itself and its plugins: commands,
    /// which act in the issuer's name - none a library's (issue 516).
    pub const KERNEL_FACETS: &[TypeKey] = &[TypeKey::of::<dyn CommandProvider>()];

    /// The facets of a session's commands a library may bring as long as its kind needs no other
    /// component: functions (`command_providers`, issue 645), which reach nothing but the arguments
    /// of their calls.
    pub const LIBRARY_FACETS: &[TypeKey] = &[TypeKey::of::<dyn FunctionProvider>()];

    /// An executor for the commands `providers` contribute, each named by its component should
    /// one of them not be told apart. Building them is up to whoever owns their configuration -
    /// for a session's commands, `Kernel::new_command_executor`.
    ///
    /// # Errors
    /// As `CommandSet::new`.
    pub fn new(
        access_policy: Arc<dyn AccessPolicy>,
        providers: Vec<ComponentImpl<dyn CommandProvider>>,
    ) -> ComponentResult<Self> {
        let origins = providers
            .into_iter()
            .map(|provider| (format!("component '{}'", provider.id), provider.commands()))
            .collect();
        Ok(Self { access_policy, commands: CommandSet::new(origins)? })
    }

    /// An executor without commands.
    pub fn empty(access_policy: Arc<dyn AccessPolicy>) -> Self {
        Self { access_policy, commands: CommandSet::empty() }
    }

    /// The session's commands, whoever may see them, sorted by name: what an agent's command must
    /// be told apart from, not to be hidden by one of them (`told_apart`, issue 37).
    pub(crate) fn commands(&self) -> Vec<OperationDescription> {
        self.commands.descriptions()
    }

    /// The commands `issuer` may see in the channel with `channel`
    /// attributes (`ShowCommand`), sorted by name.
    pub(crate) async fn visible(
        &self,
        issuer: &SecurityContext,
        channel: &SecurityAttributes,
    ) -> Vec<OperationDescription> {
        let mut visible = Vec::new();
        for command in self.commands.descriptions() {
            let show = ActionType::ShowCommand { command: &command, channel };
            if self.access_policy.check(issuer, show).await {
                visible.push(command);
            }
        }
        visible
    }

    /// The command `line` begins with - by its name or an alias - and the rest of the line, its
    /// arguments (`CommandSet::find`), if `issuer` may see it in the channel with `channel`
    /// attributes (`ShowCommand`): one they may not see is unknown to them, and the line is
    /// answered as one no command begins.
    pub(crate) async fn find<'a>(
        &self,
        line: &'a str,
        issuer: &SecurityContext,
        channel: &SecurityAttributes,
    ) -> Option<(&dyn ChannelCommand, &'a str)> {
        let (command, args) = self.commands.find(line)?;
        let show = ActionType::ShowCommand { command: command.description(), channel };
        self.access_policy.check(issuer, show).await.then_some((command.as_ref(), args))
    }

    /// Whether `line` is the session's as `issuer` sees it in the channel with `channel`
    /// attributes (`visible`): it begins with one of the commands they may see, by its name or an
    /// alias, or its first word is the first of one's name - a group of them, as `/help agent`
    /// lists it. A line begun by a command they may not see is not, so that it is answered as one
    /// no command begins (issue 645).
    pub(crate) async fn begins(
        &self,
        line: &str,
        issuer: &SecurityContext,
        channel: &SecurityAttributes,
    ) -> bool {
        let first = first_word(line);
        self.visible(issuer, channel).await.iter().any(|command| {
            command.strip_from(line).is_some() || first_word(command.name.as_str()) == first
        })
    }

    /// Runs `command`, found by `find` for `context.issuer`, with the arguments `line`, the rest of
    /// its line, gives it: `Forbidden` if the issuer may see but not run it; `InvalidArguments` if
    /// its parameters read no arguments of `line` (`read_arguments`).
    ///
    /// # Errors
    /// As above; otherwise whatever the command reports.
    pub(crate) async fn execute(
        &self,
        command: &dyn ChannelCommand,
        line: &str,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let description = command.description();
        let issuer = context.issuer.security_context();
        let channel = context.channel.security_attributes();
        self.access_policy
            .require(
                &issuer,
                ActionType::ExecuteCommand { command: description, channel: &channel },
                |refused| CommandError::Forbidden {
                    command: description.name.to_string(),
                    refused,
                },
            )
            .await?;
        let args = read_arguments(description, line)?;
        command.execute(&args, context).await
    }
}

/// The one of `among` - participants, agents, anything with a name, which `name` gives - that the
/// argument `wanted` of the command `command` names (`named`, issues 277, 278, 560): the one way
/// the commands of the channel that take someone find them and word that they did not - those
/// who take part `in this channel`, the agents `of this session`, as `place` says. What they are
/// sought among is the command's: `/agent wakeup`, `/agent cancel` and `/participant nudge` act on
/// an actor, and seek among those running; `/participant remove` among those the issuer reads
/// taking part, `/channel leave` among the issuer's own agents of those, `/agent usage` among the
/// agents of those; `/agent delete` among the session's agents the issuer may read.
///
/// # Errors
/// `CommandError::InvalidArguments` naming the handles of `among`, if `wanted` names none, or
/// those it names, if it names several: nobody is picked.
pub(crate) fn named_one<T>(
    command: &str,
    wanted: &str,
    among: Vec<T>,
    name: impl Fn(&T) -> &Name,
    place: &str,
) -> CommandResult<T> {
    let invalid =
        |reason: String| CommandError::InvalidArguments { command: command.to_string(), reason };
    let mut handles: Vec<String> =
        among.iter().filter_map(|m| name(m).handle()).map(|handle| format!("@{handle}")).collect();
    handles.sort();
    let mut found = named(among, wanted, &name);
    match found.len() {
        1 => Ok(found.remove(0)),
        0 if handles.is_empty() => Err(invalid(format!("nobody '{wanted}' {place}"))),
        0 => {
            Err(invalid(format!("nobody '{wanted}' {place}; to choose from: {}", names(&handles))))
        }
        _ => {
            let several: Vec<String> = found.iter().map(|m| name(m).to_string()).collect();
            Err(invalid(format!("'{wanted}' names several {place}: {}", names(&several))))
        }
    }
}

/// Who takes part in the channel the command `command` runs in, as the issuer reads it
/// (`ChannelView::participants`): whom `/participant list` lists, and whom `/participant remove`,
/// `/channel leave` and `/agent usage` seek among.
///
/// # Errors
/// `CommandError::Failed` if the channel cannot be read.
pub(crate) async fn taking_part(
    command: &str,
    context: &CommandContext<'_>,
) -> CommandResult<Vec<ParticipantView>> {
    Ok(context.channel_view(command).await?.participants().await)
}

/// Of `participants`, those a command can name, each with its name (`named_one`): one that no
/// longer exists has no name to be named by.
pub(crate) fn named_participants(
    participants: Vec<ParticipantView>,
) -> Vec<(Name, ParticipantView)> {
    participants.into_iter().filter_map(|p| Some((p.name()?.clone(), p))).collect()
}

/// What `error` of an operation the command `command` ran means for its issuer: a refusal is the
/// command refused (`Forbidden`), a name another has taken an argument that does not fit
/// (`InvalidArguments`); anything else is a failure, logged, and described only as far as
/// `user_message` allows (`Failed`).
pub fn command_error(command: &str, error: &Error) -> CommandError {
    if let Some(refused) = refusal(error) {
        return CommandError::Forbidden { command: command.to_string(), refused: refused.clone() };
    }
    if let Some(taken @ StoreError::NameTaken { .. }) = error.downcast_ref() {
        return CommandError::InvalidArguments {
            command: command.to_string(),
            reason: taken.to_string(),
        };
    }
    tracing::warn!("/{} failed: {:#}", command, error);
    let reason = user_message(error).unwrap_or_else(|| "see the server log".to_string());
    CommandError::Failed { command: command.to_string(), reason }
}

/// The first word of `line`, what a command that was not found is told by.
pub(crate) fn first_word(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or_default()
}

/// `names` joined as a sentence: "A, B and C".
pub(crate) fn names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {}", init.join(", "), last),
    }
}

/// Registers the command kinds with `registry`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    agent::register(registry)?;
    channel::register(registry)?;
    help::register(registry)?;
    participant::register(registry)?;
    workspace::register(registry)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::testing::Policy;
    use caelumora_domain::component::ComponentFailPolicy;
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_security::AllowAllPolicy;

    /// A command of the tests, named as it is told, which answers nothing.
    #[derive(Debug)]
    struct Named(OperationDescription);

    impl Operation for Named {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl ChannelCommand for Named {
        async fn execute(
            &self,
            _args: &Value,
            _context: &CommandContext<'_>,
        ) -> CommandResult<CommandOutput> {
            Ok(CommandOutput::private(""))
        }
    }

    fn provider(id: &str, command: &'static str) -> ComponentImpl<dyn CommandProvider> {
        let named: Vec<Arc<dyn ChannelCommand>> =
            vec![Arc::new(Named(OperationDescription::new(OperationName::fixed(command))))];
        ComponentImpl {
            id: id.to_string(),
            fail_policy: ComponentFailPolicy::FailOpen,
            facet: Arc::new(named),
        }
    }

    #[tokio::test]
    async fn two_components_with_the_same_command_are_a_configuration_error() {
        let access_policy = Arc::new(AllowAllPolicy::new());
        let error = CommandExecutor::new(
            Arc::<AllowAllPolicy>::clone(&access_policy),
            vec![provider("help", "help"), provider("my-help", "help")],
        )
        .expect_err("the second /help would be hidden by the first");
        let message = error.to_string();
        assert!(
            message.contains("/help")
                && message.contains("'help'")
                && message.contains("'my-help'"),
            "{message}"
        );

        let executor = CommandExecutor::new(
            access_policy,
            vec![provider("wakeup", "wakeup"), provider("help", "help")],
        )
        .unwrap();
        let names: Vec<String> = executor
            .visible(&SecurityContext::default(), &SecurityAttributes::systems())
            .await
            .into_iter()
            .map(|c| c.name.to_string())
            .collect();
        assert_eq!(names, vec!["help", "wakeup"], "sorted by name");
    }

    #[tokio::test]
    async fn a_line_is_the_sessions_where_it_begins_with_a_command_or_a_group_its_issuer_sees() {
        let executor = CommandExecutor::new(
            Arc::new(AllowAllPolicy::new()),
            vec![provider("wakeup", "agent wakeup"), provider("help", "help")],
        )
        .unwrap();
        let (issuer, channel) = (SecurityContext::default(), SecurityAttributes::systems());
        let begins = |line| executor.begins(line, &issuer, &channel);
        for line in ["agent wakeup @hermes", "agent wakup @hermes", "agent", "help me"] {
            assert!(begins(line).await, "{line}");
        }
        for line in ["mark @hermes", "agents @hermes", "wakeup"] {
            assert!(!begins(line).await, "{line}");
        }
    }

    #[tokio::test]
    async fn a_line_begun_by_a_command_its_issuer_may_not_see_is_not_the_sessions() {
        let hiding = Policy(|action| {
            !matches!(
                action,
                ActionType::ShowCommand { command, .. } if command.name.as_str() == "admin secret"
            )
        });
        let executor = CommandExecutor::new(
            Arc::new(hiding),
            vec![provider("secret", "admin secret"), provider("help", "help")],
        )
        .unwrap();
        let (issuer, channel) = (SecurityContext::default(), SecurityAttributes::systems());
        let begins = |line| executor.begins(line, &issuer, &channel);
        assert!(begins("help me").await);
        for line in ["admin secret @hermes", "admin anything @hermes", "xyzzy @hermes"] {
            assert!(!begins(line).await, "{line}: as a line no command begins");
        }
    }

    #[test]
    fn names_are_joined_as_a_sentence() {
        assert_eq!(names(&[]), "");
        assert_eq!(names(&["Sassy".to_string()]), "Sassy");
        assert_eq!(names(&["A".to_string(), "B".to_string(), "C".to_string()]), "A, B and C");
    }
}
