//! The terminal's commands on the questions put to the user (issues 570, 571): `/question answer`
//! and `decline`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// What both commands read of their arguments: the questions named by the beginning of their id,
/// if any are.
#[derive(Deserialize)]
struct Named<'a> {
    #[serde(borrow)]
    id: Option<&'a str>,
}

/// `/question answer [id]` (`/answer`): asks questions put to the user, those named or those put
/// aside.
#[derive(Debug)]
pub(super) struct AnswerCommand(OperationDescription);

impl AnswerCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("answer")],
            summary: Some(
                "Asks the questions put to you whose id begins so, or those put aside, one by one."
                    .to_string(),
            ),
            parameters: Parameters::new([Parameter::optional("id")]),
            ..OperationDescription::new(OperationName::fixed("question answer"))
        })
    }
}

impl Operation for AnswerCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for AnswerCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        let Named { id } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.begin_answering(id)))
    }
}

/// `/question decline [id]` (`/decline`): declines questions put to the user.
#[derive(Debug)]
pub(super) struct DeclineCommand(OperationDescription);

impl DeclineCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("decline")],
            summary: Some(
                "Declines the questions asked of you, or those put to you whose id begins so."
                    .to_string(),
            ),
            parameters: Parameters::new([Parameter::optional("id")]),
            ..OperationDescription::new(OperationName::fixed("question decline"))
        })
    }
}

impl Operation for DeclineCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for DeclineCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        let Named { id } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.decline_questions(id).await))
    }
}
