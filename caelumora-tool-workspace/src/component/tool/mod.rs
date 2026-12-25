//! The facet `ToolProvider` of `workspace` (issues 251, 290, 584): the tools on the session's
//! workspace, each a type of its own.
//!
//! - The shell (`shell`): `run_command` starts a command in the workspace's
//!   directory and follows it for a while; one still running then is handed
//!   back with its id. `command_output` follows it further, `kill_command`
//!   ends it.
//! - The files (`files`): `list_files`, `read_file`, `grep_files` and
//!   `publish_file` read; `write_file`, `replace_in_file`, `move_file` and
//!   `delete_file` change. What was read, and what was written, is given with the result as
//!   knowledge by its path (`ToolOutput::knowledge`, issue 538), which the executor records.
//!
//! The component holds each tool with how it uses the workspace (`Use`), by which a turn is offered
//! the tools that may be called on the workspace its channel may use (issue 290): none where there
//! is none, none that change where its access list grants reading alone, no shell where its storage
//! gives none. The workspace is reached on every call all the same - to read through the reader of
//! it the situation hands out, to change through the writer the turn does (issues 344, 516), each
//! use by a function of its own here (`reading`, `changing`, `shell`) -, before anything is sent,
//! in its context (issue 296): as a participant of the channel, where the channel uses it, its
//! access list lets the agent read it - change it, for the shell and the tools that write (issue
//! 23) - and it and the channel flow both ways. A result is classified as the workspace
//! (`of_workspace`). Which calls need approval is configured as for `mcp_server`
//! (`requires_approval`, an `ApprovalMode`): all, none, or all but those that only read;
//! `command_output`, `kill_command` and `publish_file` never ask.

mod files;
mod shell;

pub(super) use files::{known, text, READ_FILE};

use super::{WorkspaceComponent, WorkspaceParams, WORKSPACE_KIND};
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::situation::Situation;
use caelumora_agent_internal::tool::{
    workspace_reader, workspace_writer, Tool, ToolError, ToolOutput, ToolProvider, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::described;
use caelumora_api::workspace::files::{WorkspaceFiles, WorkspaceFilesReader};
use caelumora_api::workspace::shell::Shell;
use caelumora_domain::operation::{Invokers, OperationDescription};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::workspace::Workspace;
use serde::Serialize;
use std::sync::Arc;
use tracing::error;

/// Its tools - those of the shell, then those on the files -, each with how it uses the
/// workspace, configured by `params`, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of their texts cannot be had.
pub(super) fn tools(
    params: &Arc<WorkspaceParams>,
    prompts: &PromptTexts,
) -> Result<Vec<UsingTool>, PromptError> {
    let mut tools = shell::tools(params, prompts)?;
    tools.extend(files::tools(params, prompts)?);
    Ok(tools)
}

/// `tool`, a tool of this component, described for a model by its texts (issue 57), rendered with
/// `values`, as the model is offered it (`described`) - the model's alone (`Invokers::Model`, issue
/// 645): a person reaches the workspace in their own name, by `/workspace run` and the REST
/// server's files, never by having an agent carry out its tool with its owner's rights.
///
/// # Errors
/// `PromptError` if one of its texts cannot be had.
fn tool(
    prompts: &PromptTexts,
    tool: OperationDescription,
    values: impl Serialize,
) -> Result<OperationDescription, PromptError> {
    let tool = OperationDescription { invokers: Invokers::Model, ..tool };
    described(prompts, NAMESPACE, WORKSPACE_KIND, tool, values)
}

/// What a result says of how to go on, the text `key` of the results
/// (`results.<key>`) rendered with `values`; `None`, logged, if it cannot be
/// had - the result is given without it, as what happened is given without
/// what to do next where a message is missing (issue 57).
fn next(prompts: &PromptTexts, key: &str, values: impl Serialize) -> Option<String> {
    prompts
        .render(&format!("{NAMESPACE}.results.{key}"), values)
        .inspect_err(|e| {
            error!("A result of the workspace's tools is given without saying how to go on: {e}")
        })
        .ok()
}

/// A tool of the component, held with how it uses the workspace, by which it is offered (issue
/// 290).
#[derive(Debug)]
pub(super) struct UsingTool {
    pub(super) using: Use,
    pub(super) tool: Arc<dyn Tool>,
}

/// How a call of one of its tools uses the workspace, by which it is offered (issue 290): reading
/// its files, changing them, or running a command, which may change anything its place reaches
/// (issue 23). As a call runs, its tool reaches the workspace as its use asks - `reading`,
/// `changing` or `shell` -, which the kernel checks whatever was offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Use {
    Read,
    Change,
    Shell,
}

/// The workspace a tool that only reads its files reads in `turn`, and its files: through the
/// workspace's reader, what reading it asks (`Use::Read`).
///
/// # Errors
/// What reaching it failed with.
async fn reading(turn: &Turn<'_>) -> ToolResult<(Workspace, Arc<dyn WorkspaceFilesReader>)> {
    Ok(workspace_reader(&turn.situation()).await?.files().await?)
}

/// The workspace a tool that changes its files changes in `turn`, and its files: through the
/// workspace's writer, what changing it asks (`Use::Change`).
///
/// # Errors
/// What reaching it failed with.
async fn changing(turn: &Turn<'_>) -> ToolResult<(Workspace, Arc<dyn WorkspaceFiles>)> {
    Ok(workspace_writer(turn).await?.files().await?)
}

/// The workspace a shell tool runs commands in for `turn`, and its shell as the turn's channel
/// sees it: through the workspace's writer, since a command may change anything its place reaches
/// (`Use::Shell`).
///
/// # Errors
/// What reaching it failed with; `ExecutionFailed` where its storage gives no shell.
async fn shell(turn: &Turn<'_>) -> ToolResult<(Workspace, Arc<dyn Shell>)> {
    let (workspace, shell) = workspace_writer(turn).await?.shell().await?;
    let shell = shell.ok_or_else(|| {
        ToolError::ExecutionFailed("the workspace's storage gives it no shell".to_string())
    })?;
    Ok((workspace, shell))
}

/// `output`, which a tool gave of `workspace`, classified as the workspace.
fn of_workspace(output: ToolOutput, workspace: Workspace) -> ToolOutput {
    ToolOutput { classification: Some(workspace.classification), ..output }
}

#[async_trait]
impl ToolProvider for WorkspaceComponent {
    fn description(&self) -> String {
        self.description.clone()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.iter().map(|using| Arc::clone(&using.tool)).collect()
    }

    /// The tools that may be called on the workspace the work may use in
    /// its channel (issue 290): none where there is none, none that change
    /// where its list grants reading alone, no shell where its storage gives
    /// none.
    async fn offered(&self, situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
        let workspace = workspace_reader(situation).await.map_err(|e| e.to_string())?;
        let (writable, has_shell) = (workspace.may_write().await, workspace.has_shell());
        Ok(self
            .tools
            .iter()
            .filter(|tool| match tool.using {
                Use::Read => true,
                Use::Change => writable,
                Use::Shell => writable && has_shell,
            })
            .map(|using| Arc::clone(&using.tool))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::files::{
        DELETE_FILE, GREP_FILES, LIST_FILES, MOVE_FILE, PUBLISH_FILE, READ_FILE, REPLACE_IN_FILE,
        WRITE_FILE,
    };
    use super::shell::{COMMAND_OUTPUT, KILL_COMMAND};
    use super::*;
    use crate::component::testing::component;
    use crate::plugin::WorkspaceToolPlugin;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing as agent_testing;
    use caelumora_agent_internal::testing::workspace_turn;
    use caelumora_agent_internal::testing::InternalAgents;
    use caelumora_agent_internal::tool::Invocation;
    use caelumora_api::workspace::shell::RUN_COMMAND;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::Grant;
    use caelumora_kernel::testing::World;
    use caelumora_kernel::workspace::testing::session_with_workspace;
    use caelumora_procedures::testing::world_with;
    use caelumora_security::SecurityContext;
    use caelumora_workspaces::WorkspaceSpec;
    use serde_json::{json, Value};
    use std::fs;

    /// Issue 516: a tool that only reads the files goes through the workspace's reader - finding
    /// the workspace usable in the channel, then reading it, each asking what using it there asks
    /// to read -, and is never asked whether the agent may change them.
    #[tokio::test]
    async fn a_read_of_a_file_asks_what_reading_asks_and_never_a_change() {
        let agent_side = vec![Arc::new(InternalAgents) as _, Arc::new(WorkspaceToolPlugin) as _];
        let (world, procedures) = world_with(Vec::new(), agent_side, |_| Ok(())).await;
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let alice = World::as_user(world.alice);
        let docs = world
            .kernel
            .workspace_manager()
            .create(
                &alice,
                WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "shell"),
            )
            .await
            .unwrap();
        let session = world.shared_session(&[helper], &[]).await;
        procedures
            .attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write))
            .await
            .unwrap();
        let place = world.files.path().join("shell").join(docs.id.to_string());
        fs::create_dir_all(place.join("notes")).unwrap();
        fs::write(place.join("notes/a.md"), "present").unwrap();
        let tool = component(json!({}));
        let mut agent_channel = AgentChannel::default();
        let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);

        let (read, asked) = world
            .asked(
                agent_testing::tool_named(&tool, READ_FILE)
                    .execute(&Invocation::by_model(&json!({ "path": "notes/a.md" })), &turn.view()),
            )
            .await;
        let asked = asked.lines();
        read.expect("read");
        let using = [
            "alice as helper: GetChannel(alice's) yes",
            "alice as helper: GetWorkspace(alice's) yes",
            "alice as helper: Publish yes",
            "alice as helper: Publish yes",
        ];
        let session_read = ["alice as helper: GetSession(alice's) yes"];
        let expected: Vec<String> = [&session_read[..], &using[..], &session_read[..], &using[..]]
            .concat()
            .iter()
            .map(|line| line.to_string())
            .collect();
        assert_eq!(asked, expected, "found usable, then read, as reading is asked");
        drop(turn);
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }

    /// Issue 290: offered where the channel uses the workspace - every tool,
    /// where the agent may change its files and its storage gives a shell -
    /// and not where it does not; a call is refused there all the same.
    #[tokio::test]
    async fn no_workspace_is_offered_nor_used_where_the_channel_does_not_use_it() {
        let world = session_with_workspace().await;
        let tool = component(json!({}));
        let mut agent_channel = AgentChannel::default();
        let offered = tool
            .offered(&workspace_turn(&world, &mut agent_channel).situation())
            .await
            .expect("offered where it is used");
        assert_eq!(offered.len(), tool.tools().len(), "every tool: {offered:?}");

        world.session.channels()[0]
            .controller()
            .set_uses_workspace(&SecurityContext::system(), false)
            .await
            .unwrap();
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let unavailable = tool.offered(&turn.situation()).await.map(|tools| tools.len());
        assert_eq!(
            unavailable,
            Err("there is no workspace you can use in this channel".to_string()),
            "none, saying why"
        );
        for (name, params) in [
            (RUN_COMMAND, json!({ "command": "touch here" })),
            (WRITE_FILE, json!({ "path": "here", "content": "x" })),
        ] {
            let refused = agent_testing::tool_named(&tool, name)
                .execute(&Invocation::by_model(&params), &turn.view())
                .await;
            assert!(
                matches!(
                    &refused,
                    Err(ToolError::ExecutionFailed(why)) if why.contains("no workspace")
                ),
                "{name}: {refused:?}"
            );
        }
        assert!(!world.dir().join("here").exists());
    }

    #[tokio::test]
    async fn which_calls_ask_is_configured_for_all_none_or_all_but_what_only_reads() {
        let asking = |mode: Value| -> Vec<(String, bool)> {
            component(json!({ "requires_approval": mode }))
                .tools()
                .iter()
                .map(|t| (t.description().tool_name(), t.description().requires_approval))
                .collect()
        };
        let asks = |mode: Value, name: &str| {
            asking(mode).into_iter().find(|(n, _)| n == name).map(|(_, asks)| asks).unwrap()
        };
        for name in [RUN_COMMAND, WRITE_FILE, REPLACE_IN_FILE, MOVE_FILE, DELETE_FILE, READ_FILE] {
            assert!(asks(json!(true), name), "{name}, by default too");
            assert!(!asks(json!(false), name), "{name}");
        }
        for (name, asked) in [
            (RUN_COMMAND, true),
            (WRITE_FILE, true),
            (REPLACE_IN_FILE, true),
            (MOVE_FILE, true),
            (DELETE_FILE, true),
            (LIST_FILES, false),
            (READ_FILE, false),
            (GREP_FILES, false),
            (PUBLISH_FILE, false),
        ] {
            assert_eq!(asks(json!("unless_read_only"), name), asked, "{name}");
        }
        for name in [COMMAND_OUTPUT, KILL_COMMAND] {
            assert!(!asks(json!(true), name), "{name} concerns a command approved already");
        }
        assert!(!asks(json!(true), PUBLISH_FILE), "publishing gives nothing away");
        let defaults = component(json!({}));
        assert!(
            defaults.tools().iter().map(|t| t.description()).all(|t| t.requires_approval
                || [COMMAND_OUTPUT, KILL_COMMAND, PUBLISH_FILE].contains(&t.tool_name().as_str())),
            "all that may, unless configured"
        );
    }

    /// Issue 645: every tool of the workspace is its agent's model's alone - a person reaches the
    /// workspace by `/workspace run` and the REST server's files, never through an agent's tool.
    #[test]
    fn every_tool_is_the_models_alone() {
        for tool in component(json!({})).tools() {
            let description = tool.description();
            assert_eq!(description.invokers, Invokers::Model, "{}", description.tool_name());
        }
    }
}
