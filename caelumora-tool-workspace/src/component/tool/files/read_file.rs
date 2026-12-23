//! The tool `read_file` of `workspace`: a file of the workspace as text, a page at a time of at
//! most what a result holds, given with its digest as what the agent knows of it.

use super::super::reading;
use super::super::tool;
use super::READ_FILE;
use super::{of_file, path, reading_files, text};
use crate::component::WorkspaceParams;
use async_trait::async_trait;
use caelumora_agent_internal::tool::page_parameters;
use caelumora_agent_internal::tool::{
    page_of, Invocation, TextPosition, Tool, ToolOutput, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::{self, Operation};
use caelumora_domain::operation::{
    Accesses, CallPresentation, OperationDescription, Parameter, Parameters,
};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    path: String,
    #[serde(default)]
    start_line: Option<usize>,
    #[serde(default)]
    start_offset: Option<usize>,
    #[serde(default)]
    line_count: Option<usize>,
}

/// A file read (issue 251): its `path`, and the `content` of its result
/// as text, with the lines it covers - `start_line`, `start_offset`,
/// `end_line`, `total_lines` - and where to read on (`next`).
pub(super) const FILE_READ_PRESENTATION: CallPresentation = CallPresentation::new("file_read");

/// `read_file`: a file of the workspace as text, a page at a time of at most what a result holds.
#[derive(Debug)]
pub(super) struct ReadFileTool {
    description: OperationDescription,
    params: Arc<WorkspaceParams>,
    /// What its results say of where to read on.
    prompts: PromptTexts,
}

impl ReadFileTool {
    /// The tool, giving a file a page at a time as `params` bound it and words it, asking for
    /// approval if `requires_approval`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(
        prompts: &PromptTexts,
        params: &Arc<WorkspaceParams>,
        requires_approval: bool,
    ) -> Result<Self, PromptError> {
        let parameters =
            Parameters::new([Parameter::required("path")].into_iter().chain(page_parameters()));
        let description = tool(
            prompts,
            OperationDescription {
                summary: Some("Reads a file of the workspace.".to_string()),
                parameters,
                requires_approval,
                presentation: FILE_READ_PRESENTATION,
                ..OperationDescription::new(OperationName::of_tool_name(READ_FILE))
            },
            (),
        )?;
        Ok(Self { description, params: Arc::clone(params), prompts: prompts.clone() })
    }
}

impl Operation for ReadFileTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ReadFileTool {
    /// What a call reads: the file it names (issue 667).
    fn accesses(&self, arguments: &Value) -> Accesses {
        reading_files(arguments, "path", false)
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, files) = reading(turn).await?;
        let Read { path: at, start_line, start_offset, line_count } =
            operation::arguments(self.description(), invocation.arguments)?;
        let at = path(&at)?;
        let (text, digest) = text(files.as_ref(), &at).await?;
        let mut result = page_of(
            &text,
            &format!("'{at}'"),
            TextPosition::asked(start_line, start_offset),
            line_count,
            self.params.max_output_bytes,
        )?
        .value(&self.prompts);
        result["path"] = json!(at.to_string());
        Ok(of_file(turn, workspace, &at, Some(digest), result))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        Ok(Some(format!(
            "Read '{}' in the workspace",
            operation::arguments::<Read>(self.description(), arguments)?.path
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::super::READ_FILE;
    use crate::component::testing::component;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_internal::testing::{tool_named, workspace_turn};
    use caelumora_agent_internal::tool::Invocation;
    use caelumora_kernel::workspace::testing::session_with_workspace;
    use serde_json::json;
    use std::fs;

    #[tokio::test]
    async fn a_line_longer_than_a_result_is_given_in_parts_of_it_under_its_own_number() {
        let world = session_with_workspace().await;
        let mut agent_channel = AgentChannel::default();
        let turn = workspace_turn(&world, &mut agent_channel);
        let tool = component(json!({ "max_output_bytes": 10 }));
        fs::write(world.dir().join("long.txt"), "first\n123456789012345\n").unwrap();

        let args = json!({ "path": "long.txt", "start_line": 2 });
        let cut = tool_named(&tool, READ_FILE)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap()
            .value;
        assert_eq!(cut["content"], "1234567890");
        assert_eq!((cut["start_line"].as_u64(), cut["end_line"].as_u64()), (Some(2), Some(2)));
        let next = cut["next"].as_str().unwrap();
        assert!(next.contains("start_line 2") && next.contains("start_offset 10"), "{cut}");
        let args = json!({ "path": "long.txt", "start_line": 2, "start_offset": 10 });
        let rest = tool_named(&tool, READ_FILE)
            .execute(&Invocation::by_model(&args), &turn.view())
            .await
            .unwrap()
            .value;
        assert_eq!(rest["content"], "12345\n");
        assert_eq!(rest["start_offset"], 10);
        assert!(rest.get("next").is_none(), "{rest}");
    }
}
