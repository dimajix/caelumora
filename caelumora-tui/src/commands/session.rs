//! The terminal's commands on the sessions of the directory (issues 570, 571): `/session list`,
//! `new`, `resume` and `delete`.

use super::TerminalCommand;
use crate::sessions::Opening;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::operation::{OperationDescription, Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// What `/session resume` and `/session delete` read of their arguments: the session named by the
/// beginning of its id.
#[derive(Deserialize)]
struct Id<'a> {
    id: &'a str,
}

/// `/session list`: lists the sessions of the directory.
#[derive(Debug)]
pub(super) struct ListCommand(OperationDescription);

impl ListCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Lists the sessions of this directory, the one spoken in last first.".to_string(),
            ),
            ..OperationDescription::new(OperationName::fixed("session list"))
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
        Ok(Handled::Printed(talk.listed().await))
    }
}

/// `/session new [template]` (`/new`): starts a session and talks in it.
#[derive(Debug)]
pub(super) struct NewCommand(OperationDescription);

impl NewCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("new")],
            summary: Some(
                "Starts a session from the template named, or the program's, and talks in it."
                    .to_string(),
            ),
            parameters: Parameters::new([
                Parameter::optional("template").of_kind(ParameterKind::Template)
            ]),
            ..OperationDescription::new(OperationName::fixed("session new"))
        })
    }
}

impl Operation for NewCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for NewCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        #[derive(Deserialize)]
        struct Arguments {
            template: Option<String>,
        }
        let Arguments { template } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.switch_session(&Opening::Start { template }).await))
    }
}

/// `/session resume <id>` (`/resume`): continues a session of the directory and talks in it.
#[derive(Debug)]
pub(super) struct ResumeCommand(OperationDescription);

impl ResumeCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("resume")],
            summary: Some(
                "Continues the session of this directory whose id begins so, and talks in it."
                    .to_string(),
            ),
            parameters: Parameters::new(
                [Parameter::required("id").of_kind(ParameterKind::Session)],
            ),
            ..OperationDescription::new(OperationName::fixed("session resume"))
        })
    }
}

impl Operation for ResumeCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for ResumeCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        let Id { id } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.switch_session(&Opening::Resume(id.to_string())).await))
    }
}

/// `/session delete <id>`: deletes a session of the directory.
#[derive(Debug)]
pub(super) struct DeleteCommand(OperationDescription);

impl DeleteCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some("Deletes the session of this directory whose id begins so, not the one talked in; it can be restored.".to_string()),
            parameters: Parameters::new([
                Parameter::required("id").of_kind(ParameterKind::Session)
            ]),
            ..OperationDescription::new(OperationName::fixed("session delete"))
        })
    }
}

impl Operation for DeleteCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for DeleteCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        let Id { id } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.delete_session(id).await))
    }
}
