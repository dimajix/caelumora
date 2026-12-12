//! The tool `delete_file` of `workspace`: a file, or an empty directory, of the workspace
//! deleted.

use super::super::tool;
use super::super::{changing, of_workspace};
use super::DELETE_FILE;
use super::{changing_alike, path, writing_files};
use async_trait::async_trait;
use caelumora_agents::tool::{Invocation, Tool, ToolError, ToolOutput, ToolResult};
use caelumora_agents::turn::Turn;
use caelumora_api::operation::{self, Operation};
use caelumora_api::workspace::StorageError;
use caelumora_domain::approval::ToolMatcher;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::tool::Accesses;
use caelumora_domain::tool::ToolPresentation;
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    path: String,
}

/// `delete_file`: deletes a file, or an empty directory, of the workspace.
#[derive(Debug)]
pub(super) struct DeleteFileTool {
    description: OperationDescription,
}

impl DeleteFileTool {
    /// The tool, asking for approval if `requires_approval`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts, requires_approval: bool) -> Result<Self, PromptError> {
        let parameters = Parameters::new([Parameter::required("path")]);
        Ok(Self {
            description: tool(
                prompts,
                OperationDescription {
                    summary: Some("Deletes a file of the workspace.".to_string()),
                    parameters,
                    requires_approval,
                    presentation: ToolPresentation::DEFAULT,
                    ..OperationDescription::new(OperationName::of_tool_name(DELETE_FILE))
                },
                (),
            )?,
        })
    }
}

impl Operation for DeleteFileTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for DeleteFileTool {
    /// What a call writes: what it names (issue 667).
    fn accesses(&self, arguments: &Value) -> Accesses {
        writing_files(arguments, &["path"])
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, files) = changing(turn).await?;
        let at =
            path(&operation::arguments::<Delete>(self.description(), invocation.arguments)?.path)?;
        files.delete(&at).await.map_err(|e| match e {
            StorageError::InvalidPath(_) if at.is_root() => {
                ToolError::InvalidParameter("the workspace itself cannot be deleted".to_string())
            }
            e => ToolError::from(e),
        })?;
        let value = json!({ "path": at.to_string(), "deleted": true });
        Ok(of_workspace(value.into(), workspace))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        Ok(Some(format!(
            "Delete '{}' from the workspace",
            operation::arguments::<Delete>(self.description(), arguments)?.path
        )))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        changing_alike(&self.description, &["path"], arguments)
    }
}
