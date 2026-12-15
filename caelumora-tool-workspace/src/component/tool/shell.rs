//! The shell tools of `workspace`, each a type of its own (issue 584): processes in the workspace,
//! through the `Shell` the workspace's writer hands out (`WorkspaceWriter::shell`, reached by
//! `shell`), which sees the processes started in that channel alone.
//!
//! A call dropped while it waits for its process - the turn cancelled or stopped (issue 161) -
//! kills the process (`kill_on_drop`): the one thing a tool does after its future is gone. One
//! handed back as running is the model's to end, or a user's (issue 294): `kill_command` ends it
//! through the same shell of the channel (`WorkspaceController::shell_in`) as the REST server does
//! for them.

use super::{next, of_workspace, shell, tool, Use, UsingTool};
use crate::component::WorkspaceParams;
use async_trait::async_trait;
use caelumora_agents::tool::{Invocation, Tool, ToolError, ToolOutput, ToolResult};
use caelumora_agents::turn::Turn;
use caelumora_api::operation::{self, Operation};
use caelumora_api::workspace::shell::{
    kill_on_drop, run_description, RUN_COMMAND, SHELL_PRESENTATION,
};
use caelumora_domain::approval::ToolMatcher;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters, ValueSchema};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::workspace::Workspace;
use caelumora_domain::workspace::{ProcessState, ProcessStatus};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub(super) const COMMAND_OUTPUT: &str = "command_output";
pub(super) const KILL_COMMAND: &str = "kill_command";

/// The longest a call may follow a process - Open Terminal's own bound.
const MAX_WAIT_SECS: u64 = 300;

fn wait(params: &WorkspaceParams, asked: Option<f64>) -> Duration {
    let most = params.max_wait_secs.min(MAX_WAIT_SECS) as f64;
    Duration::from_secs_f64(asked.unwrap_or(most).clamp(0.0, most))
}

/// `state` as the model is given it, by `params` and the texts `prompts`: the output cut from the
/// front to what a result may hold, and for a process still running how to go on with it (`next`):
/// a JSON object whose keys stand sorted, as `serde_json` keeps them, and which is read back as the
/// `ProcessState` it holds (`process_state`).
fn result(params: &WorkspaceParams, prompts: &PromptTexts, state: ProcessState) -> Value {
    let running = state.status == ProcessStatus::Running;
    let mut result = json!(state.keeping_last(params.max_output_bytes));
    if running {
        if let Some(next) = next(
            prompts,
            "still_running",
            context! { command_output => COMMAND_OUTPUT, kill_command => KILL_COMMAND },
        ) {
            result["next"] = json!(next);
        }
    }
    result
}

#[derive(Deserialize)]
struct Run {
    command: String,
    #[serde(default)]
    wait_secs: Option<f64>,
}

#[derive(Deserialize)]
struct Follow {
    id: String,
    #[serde(default)]
    offset: Option<u64>,
    #[serde(default)]
    wait_secs: Option<f64>,
}

/// The shell tools, configured by `params`, their texts from `prompts`, each used as a shell.
///
/// # Errors
/// `PromptError` if one of their texts cannot be had.
pub(super) fn tools(
    params: &Arc<WorkspaceParams>,
    prompts: &PromptTexts,
) -> Result<Vec<UsingTool>, PromptError> {
    let most = params.max_wait_secs.min(MAX_WAIT_SECS);
    let values = context! {
        most,
        run_command => RUN_COMMAND,
        command_output => COMMAND_OUTPUT,
        kill_command => KILL_COMMAND,
    };
    let run_command = RunCommandTool {
        description: tool(
            prompts,
            OperationDescription {
                summary: Some("Runs a shell command in the session's workspace.".to_string()),
                parameters: Parameters::new([
                    Parameter::required("command").taking(ValueSchema::shell()),
                    Parameter::optional("wait_secs").taking(ValueSchema::number()),
                ]),
                requires_approval: params.requires_approval.required(false),
                presentation: SHELL_PRESENTATION,
                ..OperationDescription::new(OperationName::of_tool_name(RUN_COMMAND))
            },
            &values,
        )?,
        params: Arc::clone(params),
        prompts: prompts.clone(),
    };
    let command_output = CommandOutputTool {
        description: tool(
            prompts,
            OperationDescription {
                summary: Some(
                    "Reads the output of a command running in the workspace.".to_string(),
                ),
                parameters: Parameters::new([
                    Parameter::required("id"),
                    Parameter::optional("offset").taking(ValueSchema::number()),
                    Parameter::optional("wait_secs").taking(ValueSchema::number()),
                ]),
                requires_approval: false,
                presentation: SHELL_PRESENTATION,
                ..OperationDescription::new(OperationName::of_tool_name(COMMAND_OUTPUT))
            },
            &values,
        )?,
        params: Arc::clone(params),
        prompts: prompts.clone(),
    };
    let kill_command = KillCommandTool {
        description: tool(
            prompts,
            OperationDescription {
                summary: Some("Ends a command running in the workspace.".to_string()),
                parameters: Parameters::new([Parameter::required("id")]),
                requires_approval: false,
                presentation: SHELL_PRESENTATION,
                ..OperationDescription::new(OperationName::of_tool_name(KILL_COMMAND))
            },
            &values,
        )?,
        params: Arc::clone(params),
        prompts: prompts.clone(),
    };
    Ok(vec![
        UsingTool { using: Use::Shell, tool: Arc::new(run_command) },
        UsingTool { using: Use::Shell, tool: Arc::new(command_output) },
        UsingTool { using: Use::Shell, tool: Arc::new(kill_command) },
    ])
}

/// The calls like one of the shell tool `tool` with `params`, as its parameters tell
/// (`ToolMatcher::proposed`): for a command, those beginning with its first words, however long a
/// call waits for it.
fn followed_alike(tool: &OperationDescription, params: &Value) -> ToolMatcher {
    let mut matcher = ToolMatcher::proposed(tool, params);
    matcher.arguments.remove("wait_secs");
    matcher
}

/// The result of a shell tool configured by `params`, worded by `prompts`: how a process stands
/// (`state`), classified as `workspace`.
fn standing(
    params: &WorkspaceParams,
    prompts: &PromptTexts,
    state: ProcessState,
    workspace: Workspace,
) -> ToolOutput {
    of_workspace(result(params, prompts, state).into(), workspace)
}

/// `run_command`: starts a command in the workspace and follows it for a while; one still running
/// then is handed back with its id, and killed if the call is dropped while it waits.
#[derive(Debug)]
struct RunCommandTool {
    description: OperationDescription,
    params: Arc<WorkspaceParams>,
    prompts: PromptTexts,
}

impl Operation for RunCommandTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for RunCommandTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, shell) = shell(turn).await?;
        let Run { command, wait_secs } =
            operation::arguments(self.description(), invocation.arguments)?;
        if command.trim().is_empty() {
            return Err(ToolError::InvalidParameter("'command' must name a command".to_string()));
        }
        let id = shell.start(&command).await?;
        let guard = kill_on_drop(Arc::clone(&shell), id.clone());
        let state = shell.output(&id, 0, wait(&self.params, wait_secs)).await;
        guard.disarm();
        Ok(standing(&self.params, &self.prompts, state?, workspace))
    }

    /// What the call does, as an approver reads it and its channel shows it: the command, whole.
    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Run { command, .. } = operation::arguments(self.description(), arguments)?;
        Ok(Some(run_description(&command)))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        followed_alike(&self.description, arguments)
    }
}

/// `command_output`: follows a process handed back as running further.
#[derive(Debug)]
struct CommandOutputTool {
    description: OperationDescription,
    params: Arc<WorkspaceParams>,
    prompts: PromptTexts,
}

impl Operation for CommandOutputTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for CommandOutputTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, shell) = shell(turn).await?;
        let Follow { id, offset, wait_secs } =
            operation::arguments(self.description(), invocation.arguments)?;
        let state = shell.output(&id, offset.unwrap_or(0), wait(&self.params, wait_secs)).await?;
        Ok(standing(&self.params, &self.prompts, state, workspace))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Follow { id, .. } = operation::arguments(self.description(), arguments)?;
        Ok(Some(format!("Follow process {id}")))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        followed_alike(&self.description, arguments)
    }
}

/// `kill_command`: ends a process handed back as running.
#[derive(Debug)]
struct KillCommandTool {
    description: OperationDescription,
    params: Arc<WorkspaceParams>,
    prompts: PromptTexts,
}

impl Operation for KillCommandTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for KillCommandTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, shell) = shell(turn).await?;
        let Follow { id, offset, .. } =
            operation::arguments(self.description(), invocation.arguments)?;
        let state = shell.kill(&id, offset.unwrap_or(0)).await?;
        Ok(standing(&self.params, &self.prompts, state, workspace))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Follow { id, .. } = operation::arguments(self.description(), arguments)?;
        Ok(Some(format!("Kill process {id}")))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        followed_alike(&self.description, arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::component;
    use crate::component::WorkspaceComponent;
    use caelumora_agents::agent_channel::AgentChannel;
    use caelumora_agents::testing::{tool_named, workspace_turn};
    use caelumora_agents::tool::ToolProvider;
    use caelumora_api::workspace::shell::process_state;
    use caelumora_domain::approval::ArgumentMatcher;
    use caelumora_domain::operation::CallPresentation;
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use caelumora_domain::workspace::testing::make_process_state;
    use caelumora_kernel::workspace::testing::session_with_workspace;
    use std::collections::BTreeMap;
    use tokio::time;

    fn the_component() -> WorkspaceComponent {
        component(json!({ "max_wait_secs": 10 }))
    }

    /// The result of a call presented `shell` that gave its model `value`, ended as `status`.
    fn ended(value: &Value, status: ToolResultStatus) -> ToolCallResult {
        let call = ToolCall { presentation: SHELL_PRESENTATION, ..make_tool_call(RUN_COMMAND) };
        ToolCallResult::of(&call, status, value.to_string(), Default::default())
    }

    /// The state of the process a call answered `value` of, read back as a frontend reads it.
    fn read_back(value: &Value) -> ProcessState {
        process_state(&ended(value, ToolResultStatus::Ok)).expect("a process's state")
    }

    #[tokio::test]
    async fn a_command_runs_in_the_session_s_workspace_and_its_result_is_classified_as_it() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let ran = tool_named(&the_component(), RUN_COMMAND)
            .execute(
                &Invocation::by_model(
                    &json!({ "command": "echo draft > notes.md; cat notes.md; ls" }),
                ),
                &turn.view(),
            )
            .await
            .unwrap();
        assert!(
            ran.value.to_string().starts_with(r#"{"exit_code":0,"id":"#),
            "the model is given its keys sorted: {}",
            ran.value
        );
        let state = read_back(&ran.value);
        assert_eq!(
            (state.status, state.exit_code, state.output.as_str()),
            (ProcessStatus::Completed, Some(0), "draft\nnotes.md\n")
        );
        assert_eq!(
            ran.classification.as_ref(),
            Some(&world.workspace.classification),
            "classified as the workspace"
        );
        assert!(world.dir().join("notes.md").is_file(), "written into the workspace");
    }

    /// A result is read back as a process's state only of a call presented `shell` that answered
    /// with one.
    #[test]
    fn a_result_is_a_process_s_state_only_of_a_shell_call_that_answered_one() {
        let state = make_process_state(ProcessStatus::Completed);
        let written = json!(state);
        assert_eq!(process_state(&ended(&written, ToolResultStatus::Ok)), Some(state));
        let failed = ended(&written, ToolResultStatus::Failed);
        assert_eq!(process_state(&failed), None, "a call that did not answer");
        let presented_otherwise = ToolCallResult {
            presentation: CallPresentation::DEFAULT,
            ..ended(&written, ToolResultStatus::Ok)
        };
        assert_eq!(process_state(&presented_otherwise), None, "a call presented otherwise");
        let plain = ended(&json!("done"), ToolResultStatus::Ok);
        assert_eq!(process_state(&plain), None, "an answer that is no process's state");
    }

    #[tokio::test]
    async fn a_long_process_is_handed_back_followed_and_killed() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let tool = the_component();
        let running = tool_named(&tool, RUN_COMMAND)
            .execute(
                &Invocation::by_model(
                    &json!({ "command": "echo begun; sleep 30", "wait_secs": 0.3 }),
                ),
                &turn.view(),
            )
            .await
            .unwrap();
        assert!(running.value["next"].as_str().unwrap().contains(COMMAND_OUTPUT));
        assert!(running.value.get("exit_code").is_none(), "no exit code: no key");
        let begun = read_back(&running.value);
        assert_eq!((begun.status, begun.exit_code), (ProcessStatus::Running, None));
        let followed = tool_named(&tool, COMMAND_OUTPUT)
            .execute(
                &Invocation::by_model(
                    &json!({ "id": begun.id, "offset": begun.next_offset, "wait_secs": 0.1 }),
                ),
                &turn.view(),
            )
            .await
            .unwrap();
        let followed = read_back(&followed.value);
        assert_eq!(
            (followed.status, followed.output.as_str()),
            (ProcessStatus::Running, ""),
            "nothing new"
        );
        let killed = tool_named(&tool, KILL_COMMAND)
            .execute(&Invocation::by_model(&json!({ "id": begun.id })), &turn.view())
            .await
            .unwrap();
        let killed = read_back(&killed.value);
        assert_eq!(killed.status, ProcessStatus::Killed);
        let unknown = tool_named(&tool, COMMAND_OUTPUT)
            .execute(&Invocation::by_model(&json!({ "id": "nonesuch" })), &turn.view())
            .await;
        assert!(
            matches!(unknown, Err(ToolError::InvalidParameter(_))),
            "the model's to correct: {unknown:?}"
        );
    }

    #[tokio::test]
    async fn an_interrupted_call_kills_its_process() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let tool = the_component();
        let marker = world.dir().join("still-running");
        let command = format!("sleep 1.5 && touch {}", marker.display());
        let interrupted = time::timeout(
            Duration::from_millis(300),
            tool_named(&tool, RUN_COMMAND)
                .execute(&Invocation::by_model(&json!({ "command": command })), &turn.view()),
        )
        .await;
        assert!(interrupted.is_err(), "dropped while it waited");
        time::sleep(Duration::from_millis(2500)).await;
        assert!(!marker.exists(), "the process was killed with the call");
    }

    #[test]
    fn the_approver_reads_the_command_whole_and_a_rule_covers_its_first_words() {
        let tool = the_component();
        assert_eq!(
            tool_named(&tool, RUN_COMMAND)
                .describe(&json!({ "command": "rm -rf build && make" }))
                .unwrap()
                .unwrap(),
            "Run in the workspace:\nrm -rf build && make"
        );
        assert!(tool
            .tools()
            .iter()
            .map(|t| t.description())
            .filter(
                |t| [RUN_COMMAND, COMMAND_OUTPUT, KILL_COMMAND].contains(&t.tool_name().as_str())
            )
            .all(|t| t.presentation == SHELL_PRESENTATION));

        let matcher = tool_named(&tool, RUN_COMMAND)
            .matcher(&json!({ "command": "cargo test -p x", "wait_secs": 30 }));
        let first_words =
            ArgumentMatcher::Shell { shell: vec!["cargo".to_string(), "test".to_string()] };
        assert_eq!(
            matcher.arguments,
            BTreeMap::from([("command".to_string(), first_words)]),
            "however long it waits"
        );
        let chained = tool_named(&tool, RUN_COMMAND).matcher(&json!({ "command": "ls && rm x" }));
        assert_eq!(
            chained.arguments["command"],
            ArgumentMatcher::Pattern(regex::escape("ls && rm x")),
            "a chain, alone"
        );
    }
}
