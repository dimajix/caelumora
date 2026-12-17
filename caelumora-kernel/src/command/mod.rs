//! User commands (issue 28): components contribute the commands run on the channel
//! (`ChannelCommand`, issue 583) through `CommandProvider`, a session's `CommandExecutor` holds and
//! runs them, and the operations of the session as their issuer reaches them find them
//! (`SessionOperations`, issue 645). What a person asks of an agent is an operation of its tools,
//! which the agent makes a call of in a turn of its own once the channel admitted the request
//! (issues 269, 645).
//!
//! A person types commands, a model calls tools - the session's operations too, where its
//! personality names them (`session_operations`, issue 645). Both go through the one interface of
//! the session's operations (`SessionOperationsReader`, `SessionOperationsWriter`): a person's
//! line issued through `UserActor::execute_command` on behalf of the user the actor stands for,
//! which never enters the conversation as something said - what a command records in their name,
//! a call they made, `/workspace run` (issue 587), does, as theirs -; an agent's call through its
//! work, bound to it as the workspace is.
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
mod operations;
pub(crate) mod participant;
pub(crate) mod workspace;

pub use agent::CANCEL_COMMAND_NAME;
pub(crate) use function::command_providers;
pub(crate) use operations::SessionOperations;
pub use workspace::{RUN_COMMAND_NAME, SHELL_KIND};

use crate::actor::user::UserActor;
use crate::channel::ChannelLoop;
use crate::component::ComponentRegistry;
use crate::error::{refusal, user_message};
use crate::procedure::Procedure;
use crate::session::{SessionError, SessionLoop};
use crate::view::{ChannelView, ParticipantView, SessionView, Views};
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult, CommandSet};
use caelumora_api::component::{ComponentImpl, ComponentResult};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::function::FunctionProvider;
use caelumora_api::operation::Operation;
use caelumora_api::reader::ViewError;
use caelumora_domain::actor::{ActorId, SpanId};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::{CommandOutput, CommandVisibility};
use caelumora_domain::message::MessageId;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreError;
use caelumora_domain::tool::{ToolCall, ToolCallResult};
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

/// What a command of the channel runs with: the operations of the session as its issuer reaches
/// them - who issued it, the participant acting, with the context its acts are asked in and how
/// what it reads is read, the channel and the session's other commands (`SessionOperations`, issue
/// 645) -, the thread it is issued in (issue 602), and the id of the message that carries its call
/// (issue 690). It holds no `Turn` - such a command runs outside of any agent's turn, often because
/// none is running -, and is told of a model's call, where a model made it, only the message that
/// carries it (`InvokedIn`).
pub struct CommandContext<'p> {
    operations: SessionOperations<'p>,
    /// The thread of the channel it is issued in (issue 602): where what it sends happens.
    pub thread: ThreadId,
    /// The id of the message that carries its call (issue 690): a model's call's, its turn's
    /// message (`InvokedIn`); for a person's, the id their call is recorded under, made as it is
    /// issued, so that what the command does can hang at it before it is recorded - a message
    /// only once one is recorded (`record_call`).
    calling_message: MessageId,
}

impl<'p> CommandContext<'p> {
    /// The participant who issued it.
    pub fn issuer(&self) -> ActorId {
        self.operations.issuer()
    }

    /// The context whatever the command does is asked in: the issuer's.
    pub fn security_context(&self) -> &SecurityContext {
        self.operations.security_context()
    }

    /// The channel it is issued in.
    pub fn channel(&self) -> &ChannelLoop {
        self.operations.channel()
    }

    /// The operations of the session as the issuer reaches them: what `/help` lists.
    pub(crate) fn operations(&self) -> &SessionOperations<'p> {
        &self.operations
    }

    /// The issuing person's actor, for what the command `command` sends in their name - a call
    /// they make (`record_call`), their nudge.
    ///
    /// # Errors
    /// `CommandError::Failed` where no person issued it.
    pub(crate) fn person(&self, command: &str) -> CommandResult<&'p UserActor> {
        self.operations.person(command)
    }

    /// Records the one call the person who issued the command `command` made, `call` with its
    /// `result`, as their message that carries it, under `calling_message` (`UserActor::send_call`,
    /// issue 587): heard or not as the command declared it in stamping the call
    /// (`OperationDescription::stamp`). A command records at most one call.
    ///
    /// # Errors
    /// `CommandError::Failed` where no person issued it, or the channel is gone.
    pub(crate) async fn record_call(
        &self,
        command: &str,
        call: ToolCall,
        result: ToolCallResult,
    ) -> CommandResult<()> {
        let person = self.person(command)?;
        let message = self.calling_message;
        person
            .send_call(message, self.thread, call, result)
            .await
            .map_err(|e| command_error(command, &e))
    }

    /// The running session the channel belongs to, for the command `command`: what a command acts
    /// on in the session, in the issuer's context (`security_context`).
    ///
    /// # Errors
    /// `CommandError::Failed` if the channel belongs to no session, which a channel a command
    /// runs in always does.
    pub(crate) fn session_loop(&self, command: &str) -> CommandResult<Arc<SessionLoop>> {
        self.channel()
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
            .channel()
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
        Ok(self.session_loop(command)?.views(self.operations.viewer().clone()))
    }

    /// The session the channel belongs to as the issuer reads it, for the command `command`: its
    /// view, reached through `views`.
    ///
    /// # Errors
    /// `CommandError::Failed` if the channel belongs to no session or the session cannot be read.
    pub(crate) async fn session_view(&self, command: &str) -> CommandResult<SessionView> {
        let views = self.views(command)?;
        views
            .session(self.channel().session_id())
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
            .channel(self.channel().session_id(), self.channel().id())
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

/// Holds and runs the commands of the channel - the session's set, run in each of its channels -,
/// asking whether the issuer may run each (`ExecuteCommand`, with the attributes of the channel it
/// is run in, issue 304), as the `ToolExecutor` does for an agent's tools; which of them an issuer
/// may invoke and see, the session's operations as the issuer reaches them decide
/// (`SessionOperations`, issue 645). Like the `ToolExecutor`, it is no component: how a command
/// runs is the command's own business, and there is nothing about running them to try out. An
/// agent's commands are admitted at the channel's door, with the agent's attributes besides (issue
/// 516).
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

    /// The session's commands, whoever may see them: what an agent's command must be told apart
    /// from, not to be hidden by one of them (`told_apart`, issue 37), and what the session's
    /// operations find an issuer's among (`SessionOperations`).
    pub(crate) fn commands(&self) -> &CommandSet<dyn ChannelCommand> {
        &self.commands
    }

    /// The policy whether an issuer may see or run a command is asked of.
    pub(crate) fn access_policy(&self) -> &dyn AccessPolicy {
        self.access_policy.as_ref()
    }

    /// Runs `command`, found for the issuer of `context` (`SessionOperations`), with `arguments`,
    /// the object its parameters name: `Forbidden` if the issuer may see but not run it
    /// (`ExecuteCommand`).
    ///
    /// # Errors
    /// As above; otherwise whatever the command reports.
    pub(crate) async fn execute(
        &self,
        command: &dyn ChannelCommand,
        arguments: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let description = command.description();
        let channel = context.channel().security_attributes();
        self.access_policy
            .require(
                context.security_context(),
                ActionType::ExecuteCommand { command: description, channel: &channel },
                |refused| CommandError::Forbidden {
                    command: description.name.to_string(),
                    refused,
                },
            )
            .await?;
        command.execute(arguments, context).await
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
    use caelumora_domain::component::ComponentFailPolicy;
    use caelumora_domain::operation::OperationDescription;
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
        let names: Vec<String> =
            executor.commands().descriptions().into_iter().map(|c| c.name.to_string()).collect();
        assert_eq!(names, vec!["help", "wakeup"], "sorted by name");
    }

    #[test]
    fn names_are_joined_as_a_sentence() {
        assert_eq!(names(&[]), "");
        assert_eq!(names(&["Sassy".to_string()]), "Sassy");
        assert_eq!(names(&["A".to_string(), "B".to_string(), "C".to_string()]), "A, B and C");
    }
}
