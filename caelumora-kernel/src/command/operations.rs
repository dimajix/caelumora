//! The operations of a session as one issuer reaches them (`SessionOperations`, issue 645): the
//! session's commands, found and seen in the channel as the issuer may see them, and carried out
//! in the issuer's context, reading as the issuer reads.

use super::{ChannelCommand, CommandContext, CommandError, CommandExecutor, CommandResult};
use crate::actor::user::UserActor;
use crate::channel::ChannelLoop;
use crate::view::Viewer;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::OperationDescription;
use caelumora_security::{ActionType, SecurityContext};
use std::sync::Arc;

/// The operations of the session `channel` belongs to - its commands, `executor` - as one issuer
/// reaches them in it: in the context of `viewer`, reading as it reads, and, where a person issues
/// them, through their actor (`person`). Each is shown the issuer only if they may see it in the
/// channel (`ShowCommand`). The channel and the executor are held as they are shared, so that what
/// holds them is bound to no borrow but a person's actor.
#[derive(Clone)]
pub(crate) struct SessionOperations<'p> {
    viewer: Viewer,
    person: Option<&'p UserActor>,
    channel: Arc<ChannelLoop>,
    executor: Arc<CommandExecutor>,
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

    /// What a command of them runs with, issued in `thread`.
    pub(crate) fn in_thread(self, thread: ThreadId) -> CommandContext<'p> {
        CommandContext { operations: self, thread }
    }

    /// The participant who issues them.
    pub(crate) fn issuer(&self) -> ActorId {
        self.viewer.context().caller_id
    }

    /// The context whatever they do is asked in: the issuer's.
    pub(crate) fn security_context(&self) -> &SecurityContext {
        self.viewer.context()
    }

    /// How the issuer reads: a person by their clearance.
    pub(super) fn viewer(&self) -> &Viewer {
        &self.viewer
    }

    /// The channel they are issued in.
    pub(crate) fn channel(&self) -> &Arc<ChannelLoop> {
        &self.channel
    }

    /// The issuing person's actor, for what the command `command` sends in their name - a call
    /// they make (`/workspace run`), their nudge.
    ///
    /// # Errors
    /// `CommandError::Failed` where no person issued it.
    pub(crate) fn person(&self, command: &str) -> CommandResult<&'p UserActor> {
        self.person.ok_or_else(|| CommandError::Failed {
            command: command.to_string(),
            reason: "only a person can issue it".to_string(),
        })
    }

    /// The commands the issuer may see in the channel (`shows`), sorted by name.
    pub(crate) async fn visible(&self) -> Vec<OperationDescription> {
        let mut visible = Vec::new();
        for command in self.executor.commands().descriptions() {
            if self.shows(&command).await {
                visible.push(command);
            }
        }
        visible
    }

    /// The command `line` begins with - by its name or an alias - and the rest of the line, its
    /// arguments (`CommandSet::find`), if the issuer may see it (`shows`): one they may not see is
    /// unknown to them, and the line is answered as one no command begins.
    pub(crate) async fn find<'l>(
        &self,
        line: &'l str,
    ) -> Option<(&Arc<dyn ChannelCommand>, &'l str)> {
        let (command, args) = self.executor.commands().find(line)?;
        self.shows(command.description()).await.then_some((command, args))
    }

    /// Whether `line` is the session's as the issuer sees it (`visible`): it begins with one of the
    /// commands they may see, by its name or an alias, or its first word is the first of one's
    /// name - a group of them, as `/help agent` lists it. A line begun by a command they may not
    /// see is not, so that it is answered as one no command begins (issue 645).
    pub(crate) async fn begins(&self, line: &str) -> bool {
        let first = super::first_word(line);
        self.visible().await.iter().any(|command| {
            command.strip_from(line).is_some() || super::first_word(command.name.as_str()) == first
        })
    }

    /// Whether the issuer may see `command` in the channel (`ShowCommand`).
    async fn shows(&self, command: &OperationDescription) -> bool {
        let channel = &self.channel.security_attributes();
        let show = ActionType::ShowCommand { command, channel };
        self.executor.access_policy().check(self.security_context(), show).await
    }

    /// Runs `command`, found by `find`, in `thread` with the arguments `line` - the rest of its
    /// line - gives it (`CommandExecutor::execute`).
    ///
    /// # Errors
    /// As `CommandExecutor::execute`.
    pub(crate) async fn execute(
        &self,
        command: &dyn ChannelCommand,
        line: &str,
        thread: ThreadId,
    ) -> CommandResult<CommandOutput> {
        self.executor.execute(command, line, &self.clone().in_thread(thread)).await
    }
}
