//! The terminal's commands on the threads of the channel talked in (issue 595): `/thread list`,
//! `/thread follow` and `/thread line`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// `/thread list`: lists the threads open in the channel talked in, numbered.
#[derive(Debug)]
pub(super) struct ListCommand(OperationDescription);

impl ListCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some("Lists the threads open in this channel.".to_string()),
            ..OperationDescription::new(OperationName::fixed("thread list"))
        })
    }
}

impl Operation for ListCommand {
    fn description(&self) -> &OperationDescription {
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
pub(super) struct FollowCommand(OperationDescription);

impl FollowCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Follows a thread of this channel: by its number in /thread list, or the \
                          beginning of its id."
                    .to_string(),
            ),
            parameters: Parameters::new([Parameter::required("thread")]),
            ..OperationDescription::new(OperationName::fixed("thread follow"))
        })
    }
}

impl Operation for FollowCommand {
    fn description(&self) -> &OperationDescription {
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
pub(super) struct LineCommand(OperationDescription);

impl LineCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some("Follows the line of this channel again.".to_string()),
            ..OperationDescription::new(OperationName::fixed("thread line"))
        })
    }
}

impl Operation for LineCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for LineCommand {
    async fn execute(&self, _args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        Ok(Handled::Printed(talk.follow_line().await))
    }
}
