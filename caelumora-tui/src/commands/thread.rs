//! The terminal's commands on the threads of the channel talked in (issue 595): `/thread list`,
//! `/thread follow` and `/thread line`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// `/thread list`: lists the threads open in the channel talked in, numbered.
#[derive(Debug)]
pub(super) struct ListCommand(CommandDescription);

impl ListCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed("thread list"),
            aliases: Vec::new(),
            description: "Lists the threads open in this channel.".to_string(),
            parameters: Parameters::default(),
            owners_only: false,
        })
    }
}

impl Operation for ListCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for ListCommand {
    async fn execute(&self, _args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        Ok(Handled::Printed(talk.list_threads().await))
    }
}

/// `/thread follow <thread>`: follows a thread of the channel talked in - by its number in
/// `/thread list`, or the beginning of its id -: what it shows is printed, and what is typed goes
/// there.
#[derive(Debug)]
pub(super) struct FollowCommand(CommandDescription);

impl FollowCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed("thread follow"),
            aliases: Vec::new(),
            description: "Follows a thread of this channel: by its number in /thread list, or the \
                          beginning of its id."
                .to_string(),
            parameters: Parameters::new([Parameter::required("thread")]),
            owners_only: false,
        })
    }
}

impl Operation for FollowCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for FollowCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            thread: &'a str,
        }
        let Arguments { thread } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.follow_thread(thread).await))
    }
}

/// `/thread line`: follows the line of the channel talked in again.
#[derive(Debug)]
pub(super) struct LineCommand(CommandDescription);

impl LineCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed("thread line"),
            aliases: Vec::new(),
            description: "Follows the line of this channel again.".to_string(),
            parameters: Parameters::default(),
            owners_only: false,
        })
    }
}

impl Operation for LineCommand {
    fn description(&self) -> &CommandDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for LineCommand {
    async fn execute(&self, _args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        Ok(Handled::Printed(talk.follow_line().await))
    }
}
