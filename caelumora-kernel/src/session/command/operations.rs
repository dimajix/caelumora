//! The operations of a session as one issuer reaches them (`SessionOperations`, issue 645): the
//! kernel's side of `SessionOperationsReader` and `SessionOperationsWriter`, by which a person's
//! line is found and carried out through their actor, and an agent's model's calls are carried
//! out, bound to its work - the session's commands, as the issuer may invoke and see them, carried
//! out in the issuer's context, reading as the issuer reads.

use super::{ChannelCommand, CommandContext, CommandError, CommandExecutor, CommandResult};
use crate::session::actor::user::UserActor;
use crate::session::channel::ChannelLoop;
use crate::session::view::{SessionView, Viewer};
use async_trait::async_trait;
use caelumora_api::session_operations::{
    InvokedIn, SessionOperationsReader, SessionOperationsWriter,
};
use caelumora_domain::actor::ActorId;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::message::MessageId;
use caelumora_domain::operation::{Invoker, OperationDescription};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_security::{ActionType, SecurityContext};
use serde_json::Value;
use std::sync::Arc;

/// The operations of the session `channel` belongs to - its commands, `executor` - as one issuer
/// reaches them in it: in the context of `viewer`, reading as it reads, and, where a person issues
/// them, through their actor (`person`). Each is shown the issuer only if they may invoke it
/// (`Invokers`), asked first, and see it in the channel (`ShowCommand`). The channel and the
/// executor are held as they are shared, so that what holds them is bound to no borrow but a
/// person's actor.
#[derive(Clone)]
pub(crate) struct SessionOperations<'p> {
    viewer: Viewer,
    person: Option<&'p UserActor>,
    channel: Arc<ChannelLoop>,
    executor: Arc<CommandExecutor>,
}

impl SessionOperations<'static> {
    /// The session's operations as the agent's work that reads `session` reaches them in its
    /// channel (issue 645): in the work's context - the agent acting for its owner -, reading from
    /// the agent's place; `None` where the work reads from no channel or its session does not run.
    pub(crate) fn of_work(session: &SessionView) -> Option<Self> {
        let viewer = session.views().viewer();
        let session_loop = session.session_loop()?;
        let channel = session_loop.channel(viewer.place()?.channel)?;
        let executor = Arc::clone(session_loop.command_executor());
        Some(Self { viewer: viewer.clone(), person: None, channel, executor })
    }
}

impl<'p> SessionOperations<'p> {
    /// The session's operations as `person` reaches them in `channel`, its commands `executor`: in
    /// the context they act in here (`UserActor::security_context`), reading by their clearance.
    pub(crate) fn of_person(
        person: &'p UserActor,
        channel: Arc<ChannelLoop>,
        executor: Arc<CommandExecutor>,
    ) -> Self {
        let viewer = Viewer::new(person.security_context());
        Self { viewer, person: Some(person), channel, executor }
    }

    /// What a command of them runs with, invoked where `invoked` says: in its thread, the message
    /// that carries its call and the turn that made it the model's where a model made it, else an
    /// id made for the message and no turn.
    pub(crate) fn invoked_in(self, invoked: InvokedIn) -> CommandContext<'p> {
        let calling_message = invoked.turn_call.map_or_else(MessageId::new, |call| call.message);
        let turn = invoked.turn_call.map(|call| call.turn);
        CommandContext { operations: self, thread: invoked.thread, calling_message, turn }
    }

    /// The participant who issues them.
    pub(crate) fn issuer(&self) -> ActorId {
        self.viewer.context().caller_id
    }

    /// The context whatever they do is asked in: the issuer's.
    pub(crate) fn security_context(&self) -> &SecurityContext {
        self.viewer.context()
    }

    /// How the issuer reads: a person by their clearance, an agent from its place.
    pub(super) fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    /// The channel they are issued in.
    pub(crate) fn channel_loop(&self) -> &Arc<ChannelLoop> {
        &self.channel
    }

    /// The issuing person's actor, for what the command `command` sends in their name - a call
    /// they make (`CommandContext::record_call`), their nudge.
    ///
    /// # Errors
    /// `CommandError::Failed` where no person issued it.
    pub(crate) fn person(&self, command: &str) -> CommandResult<&'p UserActor> {
        self.person.ok_or_else(|| CommandError::Failed {
            command: command.to_string(),
            reason: "only a person can issue it".to_string(),
        })
    }

    /// Who invokes them: the person a user is (`Invoker::Person`), anyone else as its model - an
    /// agent invokes them by its model's calls (`Invoker::Model`).
    pub(crate) fn invoker(&self) -> Invoker {
        let user = self.issuer().as_user_id();
        user.map_or(Invoker::Model, Invoker::Person)
    }

    /// The command named `name` - by its name, not an alias (`CommandSet::named`) -, if the issuer
    /// may invoke and see it (`shows`).
    async fn named(&self, name: &OperationName) -> Option<&Arc<dyn ChannelCommand>> {
        let command = self.executor.commands().named(name)?;
        self.shows(command.description()).await.then_some(command)
    }

    /// Whether `line` is the session's as the issuer sees it (`operations`): it begins with one of
    /// the commands they may see, by its name or an alias, or its first word is the first of one's
    /// name - a group of them, as `/help agent` lists it. A line begun by a command they may not
    /// see is not, so that it is answered as one no command begins (issue 645).
    pub(crate) async fn begins(&self, line: &str) -> bool {
        let first = super::first_word(line);
        self.operations().await.iter().any(|command| {
            command.strip_from(line).is_some() || super::first_word(command.name.as_str()) == first
        })
    }

    /// Whether the issuer may invoke `command` (`Invokers`) and see it in the channel
    /// (`ShowCommand`) - asked only of what they may invoke.
    async fn shows(&self, command: &OperationDescription) -> bool {
        let channel = &self.channel.security_attributes();
        let show = ActionType::ShowCommand { command, channel };
        command.invokers.admits(&self.invoker())
            && self.executor.access_policy().check(self.security_context(), show).await
    }
}

#[async_trait]
impl SessionOperationsReader for SessionOperations<'_> {
    async fn operations(&self) -> Vec<OperationDescription> {
        let mut shown = Vec::new();
        for command in self.executor.commands().descriptions() {
            if self.shows(&command).await {
                shown.push(command);
            }
        }
        shown
    }

    async fn begun_by<'l>(&self, line: &'l str) -> Option<(OperationDescription, &'l str)> {
        let (command, rest) = self.executor.commands().find(line)?;
        let description = command.description();
        self.shows(description).await.then(|| (description.clone(), rest))
    }
}

#[async_trait]
impl SessionOperationsWriter for SessionOperations<'_> {
    async fn invoke(
        &self,
        operation: &OperationName,
        arguments: &Value,
        invoked: InvokedIn,
    ) -> CommandResult<CommandOutput> {
        let unknown = || CommandError::Unknown(operation.to_string());
        // A model's call is made only where its agent takes part; a person's line is issued where
        // they write.
        let thread = invoked.thread;
        let by_model = self.invoker() == Invoker::Model;
        if by_model && !self.channel.runs_in(self.issuer(), thread) {
            return Err(unknown());
        }
        // A model's call is told with the message that carries it, a person's line never: neither
        // passes for the other.
        if by_model != invoked.turn_call.is_some() {
            let reason = if by_model {
                "a model's call came without the message that carries it"
            } else {
                "a person's line came as a model's call"
            };
            let reason = reason.to_string();
            return Err(CommandError::Failed { command: operation.to_string(), reason });
        }
        let command = self.named(operation).await.ok_or_else(unknown)?;
        let context = self.clone().invoked_in(invoked);
        self.executor.execute(command.as_ref(), arguments, &context).await
    }
}
