//! The terminal's command on the channels of the session (issue 570): `/channel switch`.

use super::TerminalCommand;
use crate::talk::{Handled, Talk};
use async_trait::async_trait;
use caelumora_api::command::{arguments, CommandResult};
use caelumora_api::operation::Operation;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::operation::{Parameter, ParameterKind, Parameters};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

/// `/channel switch [channel]` (`/switch`): talks in another channel the user takes part in;
/// without one, tells where the user could.
#[derive(Debug)]
pub(super) struct SwitchCommand(CommandDescription);

impl SwitchCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(CommandDescription {
            name: OperationName::fixed("channel switch"),
            aliases: vec![OperationName::fixed("switch")],
            description: "Talks in another channel of the session you take part in.".to_string(),
            parameters: Parameters::new([
                Parameter::optional("channel").of_kind(ParameterKind::JoinedChannel)
            ]),
            owners_only: false,
        })
    }
}

impl Operation for SwitchCommand {
    fn description(&self) -> &CommandDescription {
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
