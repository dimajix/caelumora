//! The built-in `/agent cancel` command (issue 611), `/cancel` for short.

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

/// The name of `/agent cancel`.
const CANCEL_COMMAND_NAME: &str = "agent cancel";

/// What ending the turns of `ended` in `thread` tells - in every thread of the channel if `None`,
/// as `ChannelLoop::cancel` takes it (issues 611, 627) -, sorted by name: the thread, or the
/// channel, stays quiet until someone speaks. As `/agent cancel` tells it, and a frontend that ends
/// them by a key of its own.
pub fn ended_told(mut ended: Vec<String>, thread: Option<ThreadId>) -> String {
    ended.sort();
    let place = if thread.is_some() { "thread" } else { "channel" };
    if ended.is_empty() {
        format!("No agent had a turn; this {place} is quiet until someone speaks.")
    } else {
        format!("Ended the turn of {}; this {place} is quiet until someone speaks.", names(&ended))
    }
}

/// `/agent cancel [agent]`: ends the turns of the agents of the channel - of the thread it is
/// issued in, where that is not the line -, or the turn of one of them, leaving them in the
/// channel. `/cancel` for short.
#[derive(Debug)]
pub(super) struct CancelCommand(OperationDescription);

impl CancelCommand {
    /// The command, as `/help` tells it.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            aliases: vec![OperationName::fixed("cancel")],
            summary: Some("Ends the turns of the agents of this channel - of this thread, issued in one - or the turn of the one named.".to_string()),
            parameters: Parameters::new([
                Parameter::optional("agent").of_kind(ParameterKind::Agent)
            ]),
            invokers: Invokers::Person,
            ..OperationDescription::new(OperationName::fixed(CANCEL_COMMAND_NAME))
        })
    }
}

impl Operation for CancelCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for CancelCommand {
    /// Runs `/agent cancel` with `args`: without an agent, as `ChannelLoop::cancel`, which keeps
    /// what it ended quiet until someone speaks; with one, as `ChannelLoop::cancel_actor`. Both ask
    /// for `CancelChannel`. Everybody in the channel is told, since it changes who answers.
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
            // Issued in a thread, it ends the turns of that thread; in the line, of the channel.
            let line = ThreadId::line(context.channel_loop().id());
            let thread = Some(context.thread()).filter(|thread| *thread != line);
            let ended = context
                .channel_loop()
                .cancel(context.security_context(), thread)
                .await
                .map_err(|e| command_error(CANCEL_COMMAND_NAME, &e))?;
            return Ok(CommandOutput::channel(ended_told(ended, thread)));
        };

        // Anyone taking part, as `/agent wakeup` takes them; only an agent has a turn.
        let participant = named_one(
            CANCEL_COMMAND_NAME,
            wanted,
            context.channel_loop().participants(),
            |m| &m.name,
            "in this channel",
        )?;
        let had_a_turn = context
            .channel_loop()
            .cancel_actor(context.security_context(), participant.id)
            .await
            .map_err(|e| command_error(CANCEL_COMMAND_NAME, &e))?;
        let text = if had_a_turn {
            format!("Ended the turn of {}.", participant.name)
        } else {
            format!("{} had no turn.", participant.name)
        };
        Ok(CommandOutput::channel(text))
    }
}
