//! The terminal's commands on the calls waiting for approval (issues 570, 571): `/approval approve`
//! and `deny`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// `/approval approve [id]` (`/approve`) and `/approval deny [id]` (`/deny`): approve or deny a
/// call waiting for approval, the one asked or one named - one type, as they differ in nothing
/// but the answer.
#[derive(Debug)]
pub(super) struct ApprovalCommand {
    description: OperationDescription,
    /// Whether it approves the call, rather than denies it.
    approved: bool,
}

impl ApprovalCommand {
    /// `/approval approve`, as `/help` tells it.
    pub(super) fn approve() -> Self {
        Self {
            description: OperationDescription {
                aliases: vec![OperationName::fixed("approve")],
                summary: Some("Approves the call asked of you, or the one waiting for approval whose id begins so.".to_string()),
                parameters: Parameters::new([Parameter::optional("id")]),
                ..OperationDescription::new(OperationName::fixed("approval approve"))
            },
            approved: true,
        }
    }

    /// `/approval deny`, as `/help` tells it.
    pub(super) fn deny() -> Self {
        Self {
            description: OperationDescription {
                aliases: vec![OperationName::fixed("deny")],
                summary: Some("Denies the call asked of you, or the one waiting for approval whose id begins so.".to_string()),
                parameters: Parameters::new([Parameter::optional("id")]),
                ..OperationDescription::new(OperationName::fixed("approval deny"))
            },
            approved: false,
        }
    }
}

impl Operation for ApprovalCommand {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl TerminalCommand for ApprovalCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            #[serde(borrow)]
            id: Option<&'a str>,
        }
        let Arguments { id } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.answer_approval(id, self.approved).await))
    }
}
