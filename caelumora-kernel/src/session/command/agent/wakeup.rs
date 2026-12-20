//! The built-in `/agent wakeup` command (issues 28, 560), `/wakeup` for short.

use crate::session::command::{command_error, named_one, names, ChannelCommand, CommandContext};
use async_trait::async_trait;
use caelumora_api::command::CommandResult;
use caelumora_api::operation::{arguments, Operation};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{
    Invokers, OperationDescription, Parameter, ParameterKind, Parameters,
};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::Value;

const WAKEUP_COMMAND_NAME: &str = "agent wakeup";

/// `/agent wakeup [agent]`: wakes the sleeping agents of the channel - of the thread it is issued
/// in, where that is not the line (issue 595) -, or one of them. `/wakeup` for short.
#[derive(Debug)]
pub(super) struct WakeupCommand(OperationDescription);

impl WakeupCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("wakeup")],
            summary: Some("Wakes the sleeping agents of this channel - of this thread, issued in one - or the one named.".to_string()),
            parameters: Parameters::new([
                Parameter::optional("agent").of_kind(ParameterKind::Agent)
            ]),
            invokers: Invokers::Person,
            ..OperationDescription::new(OperationName::fixed(WAKEUP_COMMAND_NAME))
        })
    }
}

impl Operation for WakeupCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for WakeupCommand {
    /// Runs `/agent wakeup` with `args`. Everybody in the channel is told, since it changes who
    /// answers.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            #[serde(borrow)]
            agent: Option<&'a str>,
        }
        let Arguments { agent } = arguments(self.description(), args)?;
        let Some(wanted) = agent else {
            // Issued in a thread, it wakes that thread; in the line, the whole channel (issue 595).
            let line = ThreadId::line(context.channel_loop().id());
            let thread = Some(context.thread()).filter(|thread| *thread != line);
            let mut woken = context
                .channel_loop()
                .wakeup(context.security_context(), thread)
                .await
                .map_err(|e| command_error(WAKEUP_COMMAND_NAME, &e))?;
            woken.sort();
            let text = if woken.is_empty() {
                "No agent was asleep.".to_string()
            } else {
                format!("Woke {}.", names(&woken))
            };
            return Ok(CommandOutput::channel(text));
        };

        // Anyone taking part, as `/participant nudge` takes them; only an agent sleeps.
        let participant = named_one(
            WAKEUP_COMMAND_NAME,
            wanted,
            context.channel_loop().participants(),
            |m| &m.name,
            "in this channel",
        )?;
        let was_asleep = context
            .channel_loop()
            .wakeup_actor(context.security_context(), participant.id)
            .await
            .map_err(|e| command_error(WAKEUP_COMMAND_NAME, &e))?;
        let text = if was_asleep {
            format!("Woke {}.", participant.name)
        } else {
            format!("{} was not asleep.", participant.name)
        };
        Ok(CommandOutput::channel(text))
    }
}
