//! The tool `write_file` of `workspace`: a file of the workspace written whole - only as the
//! agent knew it, if it did -, what it wrote given as what the agent knows of the file now.

use super::super::changing;
use super::super::tool;
use super::WRITE_FILE;
use super::{changing_alike, digest, of_file, path, unchanged, write, writing_files};
use async_trait::async_trait;
use caelumora_agent_internal::tool::{Invocation, Tool, ToolOutput, ToolResult};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::{self, Operation};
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
struct Write {
    path: String,
    content: String,
}

/// A file written: its `path` and its `content` as text, and how many
/// `bytes` its result says were written.
pub(super) const FILE_WRITE_PRESENTATION: CallPresentation = CallPresentation::new("file_write");

/// `write_file`: writes a file of the workspace whole - only as the agent knew it, if it did
/// (`unchanged`) -, giving what it wrote as what the agent knows of the file now.
#[derive(Debug)]
pub(super) struct WriteFileTool {
    description: OperationDescription,
}

impl WriteFileTool {
    /// The tool, asking for approval if `requires_approval`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts, requires_approval: bool) -> Result<Self, PromptError> {
        let parameters =
            Parameters::new([Parameter::required("path"), Parameter::required("content")]);
        Ok(Self {
            description: tool(
                prompts,
                OperationDescription {
                    summary: Some("Writes a file of the workspace.".to_string()),
                    parameters,
                    requires_approval,
                    presentation: FILE_WRITE_PRESENTATION,
                    ..OperationDescription::new(OperationName::of_tool_name(WRITE_FILE))
                },
                (),
            )?,
        })
    }
}

impl Operation for WriteFileTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for WriteFileTool {
    /// What a call writes: the file it names (issue 667).
    fn accesses(&self, arguments: &Value) -> Accesses {
        writing_files(arguments, &["path"])
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, files) = changing(turn).await?;
        let Write { path: at, content } =
            operation::arguments(self.description(), invocation.arguments)?;
        let at = path(&at)?;
        if let Some(knew) = turn.last_known::<Workspace>(workspace.id, &at.to_string()) {
            match files.stat(&at).await {
                // A file that is gone takes what is written: nothing is lost.
                Err(StorageError::NotFound(_)) => {}
                Err(e) => return Err(e.into()),
                Ok(_) => unchanged(&at, knew, digest(files.as_ref(), &at).await?.1)?,
            }
        }
        let (written, digest) = write(files.as_ref(), &at, content).await?;
        let value = json!({ "path": at.to_string(), "bytes": written });
        Ok(of_file(turn, workspace, &at, Some(digest), value))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Write { path, content } = operation::arguments(self.description(), arguments)?;
        Ok(Some(format!("Write '{path}' in the workspace ({} bytes):\n{content}", content.len())))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        changing_alike(&self.description, &["path"], arguments)
    }
}

#[cfg(test)]
mod tests {
    use super::super::WRITE_FILE;
    use crate::component::testing::component;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing::{tool_named, workspace_turn};
    use caelumora_agent_internal::tool::{Invocation, ToolError};
    use caelumora_kernel::workspace::testing::{session_with_workspace, MAX_FILE_BYTES};
    use serde_json::json;

    #[tokio::test]
    async fn a_write_beyond_what_the_workspace_takes_is_refused() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let tool = component(json!({}));
        let too_large = "x".repeat(MAX_FILE_BYTES as usize + 1);
        let refused = tool_named(&tool, WRITE_FILE)
            .execute(
                &Invocation::by_model(&json!({ "path": "big.txt", "content": too_large })),
                &turn.view(),
            )
            .await;
        assert!(
            matches!(
                &refused,
                Err(ToolError::InvalidParameter(why)) if why.contains("larger than")
            ),
            "{refused:?}"
        );
        assert!(!world.dir().join("big.txt").exists());
    }
}
