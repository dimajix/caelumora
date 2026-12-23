//! The tool `move_file` of `workspace`: a file or directory of the workspace moved or renamed
//! (issue 267), never over something; where it lies now is known as the agent knew it.

use super::super::tool;
use super::super::{changing, of_workspace};
use super::MOVE_FILE;
use super::{changing_alike, knowing, known, path, writing_files};
use async_trait::async_trait;
use caelumora_agent_internal::tool::{Invocation, Tool, ToolError, ToolOutput, ToolResult};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::{self, Operation};
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_api::workspace::StorageError;
use caelumora_domain::approval::ToolMatcher;
use caelumora_domain::operation::{
    Accesses, CallPresentation, OperationDescription, Parameter, Parameters,
};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::workspace::Workspace;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Move {
    from: String,
    to: String,
}

/// Whether moving `from` to `to` renames it: both lie in one directory.
fn renames(from: &WorkspacePath, to: &WorkspacePath) -> bool {
    from.parent() == to.parent()
}

/// A file or directory moved or renamed (issue 267): its `from` and
/// `to`, and whether its result says it was `renamed` - moved within
/// its directory.
pub(super) const FILE_MOVE_PRESENTATION: CallPresentation = CallPresentation::new("file_move");

/// `move_file`: moves or renames a file or directory of the workspace, never over something;
/// where it lies now is known as the agent knew it where it was, if it did.
#[derive(Debug)]
pub(super) struct MoveFileTool {
    description: OperationDescription,
}

impl MoveFileTool {
    /// The tool, asking for approval if `requires_approval`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts, requires_approval: bool) -> Result<Self, PromptError> {
        let parameters = Parameters::new([Parameter::required("from"), Parameter::required("to")]);
        Ok(Self {
            description: tool(
                prompts,
                OperationDescription {
                    summary: Some("Moves or renames a file of the workspace.".to_string()),
                    parameters,
                    requires_approval,
                    presentation: FILE_MOVE_PRESENTATION,
                    ..OperationDescription::new(OperationName::of_tool_name(MOVE_FILE))
                },
                (),
            )?,
        })
    }
}

impl Operation for MoveFileTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for MoveFileTool {
    /// What a call writes: where it moves from, and where to (issue 667).
    fn accesses(&self, arguments: &Value) -> Accesses {
        writing_files(arguments, &["from", "to"])
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, files) = changing(turn).await?;
        let Move { from, to } = operation::arguments(self.description(), invocation.arguments)?;
        let (from, to) = (path(&from)?, path(&to)?);
        files.move_entry(&from, &to).await.map_err(|e| match e {
            StorageError::InvalidPath(_) if from.is_root() || to.is_root() => {
                ToolError::InvalidParameter(
                    "the workspace itself cannot be moved, nor moved over".to_string(),
                )
            }
            e => ToolError::from(e),
        })?;
        let moved = json!({
            "from": from.to_string(),
            "to": to.to_string(),
            "renamed": renames(&from, &to)
        });
        // Where it lies now, as the agent knew it where it was, if it did.
        let knew = turn.last_known::<Workspace>(workspace.id, &from.to_string()).map(|digest| {
            known(&turn.situation(), (workspace.id, &workspace.classification), &to, Some(digest))
        });
        Ok(of_workspace(knowing(moved, knew), workspace))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Move { from, to } = operation::arguments(self.description(), arguments)?;
        let how = if renames(&path(&from)?, &path(&to)?) { "Rename" } else { "Move" };
        Ok(Some(format!("{how} '{from}' to '{to}' in the workspace")))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        changing_alike(&self.description, &["from", "to"], arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::knowledge;
    use super::super::MOVE_FILE;
    use super::*;
    use crate::component::testing::component;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing::{tool_named, workspace_turn};
    use caelumora_kernel::workspace::testing::session_with_workspace;
    use serde_json::json;
    use std::fs;

    #[tokio::test]
    async fn a_file_or_directory_is_renamed_or_moved_but_never_over_something() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let tool = component(json!({}));
        fs::create_dir_all(world.dir().join("docs")).unwrap();
        fs::write(world.dir().join("docs/plan.md"), "plan").unwrap();
        fs::write(world.dir().join("docs/notes.md"), "notes").unwrap();

        let renamed = tool_named(&tool, MOVE_FILE)
            .execute(
                &Invocation::by_model(&json!({ "from": "docs/plan.md", "to": "docs/plan-v2.md" })),
                &turn.view(),
            )
            .await
            .unwrap();
        assert_eq!(
            renamed.value,
            json!({ "from": "docs/plan.md", "to": "docs/plan-v2.md", "renamed": true })
        );
        assert_eq!(renamed.classification.as_ref(), Some(&world.workspace.classification));
        let moved = tool_named(&tool, MOVE_FILE)
            .execute(
                &Invocation::by_model(
                    &json!({ "from": "docs/plan-v2.md", "to": "archive/2026/plan.md" }),
                ),
                &turn.view(),
            )
            .await
            .unwrap()
            .value;
        assert_eq!(moved["renamed"], false);
        assert_eq!(
            fs::read_to_string(world.dir().join("archive/2026/plan.md")).unwrap(),
            "plan",
            "its directories made"
        );

        let over = tool_named(&tool, MOVE_FILE)
            .execute(
                &Invocation::by_model(
                    &json!({ "from": "docs/notes.md", "to": "archive/2026/plan.md" }),
                ),
                &turn.view(),
            )
            .await;
        assert!(
            matches!(over, Err(ToolError::InvalidParameter(_))),
            "nothing is moved over: {over:?}"
        );
        assert_eq!(fs::read_to_string(world.dir().join("archive/2026/plan.md")).unwrap(), "plan");
        let missing = tool_named(&tool, MOVE_FILE)
            .execute(
                &Invocation::by_model(&json!({ "from": "docs/gone.md", "to": "docs/here.md" })),
                &turn.view(),
            )
            .await;
        assert!(matches!(missing, Err(ToolError::InvalidParameter(_))), "{missing:?}");
        let top = tool_named(&tool, MOVE_FILE)
            .execute(&Invocation::by_model(&json!({ "from": "", "to": "elsewhere" })), &turn.view())
            .await;
        assert!(
            matches!(
                &top,
                Err(ToolError::InvalidParameter(why)) if why.contains("workspace itself")
            ),
            "{top:?}"
        );

        tool_named(&tool, MOVE_FILE)
            .execute(
                &Invocation::by_model(&json!({ "from": "docs", "to": "old/docs" })),
                &turn.view(),
            )
            .await
            .expect("a directory with what it holds");
        assert_eq!(fs::read_to_string(world.dir().join("old/docs/notes.md")).unwrap(), "notes");
        drop(turn);
        assert!(knowledge(&agent_channel).is_empty(), "a move reads nothing");
    }
}
