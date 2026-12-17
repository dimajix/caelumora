//! The `/workspace run` command (issue 587): a shell command run in the session's workspace in the
//! issuer's name, and told to the channel as a call they made - `run_command`, with its result.

use crate::command::{command_error, ChannelCommand, CommandContext};
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::operation::{arguments, Operation};
use caelumora_api::workspace::shell::{
    run, run_description, Until, MAX_OUTPUT_BYTES, RUN_COMMAND, SHELL_PRESENTATION,
};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{Invokers, OperationDescription, Parameter, Parameters};
use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::workspace::{ProcessState, ProcessStatus};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

/// The name of `/workspace run`, which the terminal gives the short form `!` (issue 587).
pub const RUN_COMMAND_NAME: &str = "workspace run";

/// `/workspace run <command>`: runs a shell command in the session's workspace, until it ends, and
/// tells the channel - the agents too - as a call the issuer made, with its result.
#[derive(Debug)]
pub(super) struct RunCommand(OperationDescription);

impl RunCommand {
    /// The command, as `/help` tells it: its call heard by the channel's participants with its
    /// result, the issuer's act in the channel (issues 587, 652), and shown as a shell's.
    pub(super) fn new() -> Self {
        Self(OperationDescription {
            summary: Some(
                "Runs a shell command in the session's workspace until it ends, and puts \
                          it with its output into the channel, for everyone in it."
                    .to_string(),
            ),
            parameters: Parameters::new([Parameter::required("command")]),
            presentation: SHELL_PRESENTATION,
            heard: true,
            invokers: Invokers::Person,
            ..OperationDescription::new(OperationName::fixed(RUN_COMMAND_NAME))
        })
    }
}

impl Operation for RunCommand {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait]
impl ChannelCommand for RunCommand {
    /// Runs `/workspace run` with `args`, the command: through the workspace's shell of this
    /// channel, which asks what an agent's `run_command` asks, in the issuer's name
    /// (`WorkspaceController::shell_in`) - the workspace usable here, its files theirs to change.
    /// It follows the process until it ends; dropped before, it kills the process, and nothing is
    /// told. Then it sends the call, `run_command` described as the workspace's tool describes it
    /// (`run_description`) with the end of the process's output, as the issuer's
    /// (`UserActor::send_call`), classified as the workspace, and answers the issuer alone how the
    /// process ended.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        #[derive(Deserialize)]
        struct Arguments<'a> {
            command: &'a str,
        }
        let Arguments { command } = arguments(self.description(), args)?;
        let person = context.person(RUN_COMMAND_NAME)?;
        let failed = |e: Error| command_error(RUN_COMMAND_NAME, &e);
        let session = context.session_loop(RUN_COMMAND_NAME)?;
        let controller = session.workspace().map_err(|e| failed(e.into()))?;
        let (workspace, shell) = controller
            .shell_in(context.security_context(), &session.session(), &context.channel().channel())
            .await
            .map_err(|e| failed(e.into()))?;
        let shell = shell.ok_or_else(|| CommandError::Failed {
            command: RUN_COMMAND_NAME.to_string(),
            reason: "the workspace's storage runs no commands".to_string(),
        })?;
        let started_at = Utc::now();
        let until = Until::Ended { keep: MAX_OUTPUT_BYTES };
        let state = run(&shell, command, until).await.map_err(|e| failed(e.into()))?;
        let ended = ended(&state);
        let mut call = ToolCall {
            description: Some(run_description(command)),
            ..ToolCall::new(
                Some(Uuid::new_v4().to_string()),
                RUN_COMMAND,
                json!({ "command": command }),
            )
        };
        self.description().stamp(&mut call);
        let content = json!(state).to_string();
        let result = ToolCallResult {
            started_at: Some(started_at),
            finished_at: Some(Utc::now()),
            ..ToolCallResult::of(&call, ToolResultStatus::Ok, content, workspace.classification)
        };
        person.send_call(context.thread, call, result).await.map_err(failed)?;
        Ok(CommandOutput::private(ended))
    }
}

/// How the process of `state` ended, in words for the issuer.
fn ended(state: &ProcessState) -> String {
    match (state.status, state.exit_code) {
        (ProcessStatus::Completed, Some(code)) => format!("The command exited with {code}."),
        (ProcessStatus::Killed, _) => "The command was killed.".to_string(),
        (ProcessStatus::Failed, _) => "The command failed.".to_string(),
        _ => "The command ended.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::SHELL_KIND;
    use crate::testing::World;
    use crate::workspace::testing::session_with_workspace;
    use crate::workspace::WorkspaceSpec;
    use caelumora_domain::actor::{ActorEvent, ActorId};
    use caelumora_domain::component::ComponentDescriptor;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::operation::Invoker;
    use caelumora_domain::scope::Scope;
    use serde_json::Value;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    #[tokio::test]
    async fn a_command_runs_in_the_workspace_and_is_told_as_the_issuer_s_call() {
        let world = session_with_workspace().await;
        let owner = world.context.initiator_id.as_user_id().unwrap();
        let channel = Arc::clone(&world.session.channels()[0]);
        let mut events = channel.observe();
        let actor = channel.user_actor(owner).unwrap();

        let reply = actor
            .execute_command(None, "workspace run echo draft > notes.md; cat notes.md")
            .await
            .expect("/workspace run runs");
        assert_eq!(reply.output.as_deref(), Some("The command exited with 0."));
        assert!(world.dir().join("notes.md").is_file(), "run in the workspace");

        let message = loop {
            let envelope = time::timeout(Duration::from_secs(5), events.recv())
                .await
                .expect("the call is sent")
                .unwrap();
            if let ActorEvent::CompleteMessageGenerated(message) = envelope.event {
                break message;
            }
        };
        assert_eq!(message.sender_id, ActorId::User(owner), "the issuer's");
        assert!(message.content.is_none(), "saying nothing in words");
        let call = &message.tool_calls[0];
        assert_eq!(
            (call.function_name.as_str(), &call.arguments, call.presentation),
            (
                RUN_COMMAND,
                &json!({ "command": "echo draft > notes.md; cat notes.md" }),
                SHELL_PRESENTATION
            )
        );
        assert_eq!(
            call.description.as_deref(),
            Some("Run in the workspace:\necho draft > notes.md; cat notes.md"),
            "described as the workspace's tool describes it"
        );
        let result = &message.tool_results[0];
        assert_eq!(result.id, call.id, "the call's result");
        let theirs = Invoker::Person(owner);
        assert_eq!((call.invoker, result.invoker), (theirs, theirs), "both marked as theirs");
        assert!(call.heard && result.heard, "heard with its result, as declared (issue 652)");
        assert!(message.is_heard(), "and so the message, though it says nothing in words");
        assert_eq!(
            result.classification, world.workspace.classification,
            "classified as the workspace"
        );
        let state: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(
            (&state["status"], &state["exit_code"], &state["output"]),
            (&json!("completed"), &json!(0), &json!("draft\n"))
        );
    }

    /// Where the channel uses no workspace, or its storage runs no commands, the command is refused
    /// and the issuer told why.
    #[tokio::test]
    async fn a_command_is_refused_without_a_workspace_or_a_shell_saying_why() {
        let with_shell = |config: &mut AppConfig| {
            config.commands.component_nodes.push(ComponentDescriptor::new("shell", SHELL_KIND));
        };
        let world = World::configured(&[], &[], |_| Ok(()), with_shell).await;
        let alice = World::as_user(world.alice);
        let session = world.shared_session(&[], &[]).await;
        let actor = session.channels()[0].user_actor(world.alice).unwrap();
        let reason = |error: anyhow::Error| match error.downcast::<CommandError>() {
            Ok(CommandError::Failed { reason, .. }) => reason,
            other => panic!("failed, saying why: {other:?}"),
        };

        let none = actor.execute_command(None, "workspace run ls").await.expect_err("no workspace");
        let none = reason(none);
        assert!(none.contains("workspace"), "{none}");
        // A workspace of the storage "main", which runs no commands.
        let docs = WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main");
        let docs = world.kernel.workspace_manager().create(&alice, docs).await.unwrap();
        session.attach_workspace(&alice, docs.id, None).await.unwrap();
        let shell = actor.execute_command(None, "workspace run ls").await.expect_err("no shell");
        assert_eq!(reason(shell), "the workspace's storage runs no commands");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    #[test]
    fn the_issuer_is_told_how_the_command_ended() {
        let completed = ProcessState {
            id: "x".to_string(),
            status: ProcessStatus::Completed,
            exit_code: Some(2),
            output: String::new(),
            next_offset: 0,
            truncated: false,
        };
        assert_eq!(ended(&completed), "The command exited with 2.");
        let killed = ProcessState { status: ProcessStatus::Killed, exit_code: None, ..completed };
        assert_eq!(ended(&killed), "The command was killed.");
    }
}
