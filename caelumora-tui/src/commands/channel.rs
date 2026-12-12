//! The terminal's command on the channels of the session (issue 570): `/channel switch`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::operation::{OperationDescription, Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// `/channel switch [channel]` (`/switch`): talks in another channel the user takes part in;
/// without one, tells where the user could.
#[derive(Debug)]
pub(super) struct SwitchCommand(OperationDescription);

impl SwitchCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("switch")],
            summary: Some("Talks in another channel of the session you take part in.".to_string()),
            parameters: Parameters::new([
                Parameter::optional("channel").of_kind(ParameterKind::JoinedChannel)
            ]),
            ..OperationDescription::new(OperationName::fixed("channel switch"))
        })
    }
}

impl Operation for SwitchCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl TerminalCommand for SwitchCommand {
    async fn execute(&self, args: &Value, talk: &mut Talk) -> CommandResult<Handled> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            #[serde(borrow)]
            channel: Option<&'a str>,
        }
        let Arguments { channel } = arguments(self.description(), args)?;
        Ok(Handled::Printed(talk.switch_channel(channel).await))
    }
}
