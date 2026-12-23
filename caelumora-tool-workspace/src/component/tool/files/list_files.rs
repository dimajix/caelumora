//! The tool `list_files` of `workspace`: what a directory of the workspace holds, at most
//! `MAX_ENTRIES` entries.

use super::super::reading;
use super::super::tool;
use super::LIST_FILES;
use super::{of_file, path, reading_files};
use async_trait::async_trait;
use caelumora_agent_internal::tool::{Invocation, Tool, ToolOutput, ToolResult};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::{self, Operation};
use caelumora_api::workspace::files::FileEntry;
use caelumora_domain::operation::{
    Accesses, CallPresentation, OperationDescription, Parameter, Parameters,
};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::{json, Value};

/// The most entries one listing gives.
const MAX_ENTRIES: usize = 1000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct At {
    #[serde(default)]
    path: Option<String>,
}

fn entry(entry: &FileEntry) -> Value {
    json!({
        "name": entry.name,
        "is_dir": entry.is_dir,
        "size": entry.size,
        "modified": entry.modified,
    })
}

/// A directory listed (issue 265): its `path`, and the `entries` of its
/// result - each `name`, `is_dir`, `size` and `modified` - and whether
/// they are `complete`.
pub(super) const FILE_LIST_PRESENTATION: CallPresentation = CallPresentation::new("file_list");

/// `list_files`: what a directory of the workspace holds.
#[derive(Debug)]
pub(super) struct ListFilesTool {
    description: OperationDescription,
}

impl ListFilesTool {
    /// The tool, asking for approval if `requires_approval`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts, requires_approval: bool) -> Result<Self, PromptError> {
        let parameters = Parameters::new([Parameter::optional("path")]);
        Ok(Self {
            description: tool(
                prompts,
                OperationDescription {
                    summary: Some("Lists the files of a directory of the workspace.".to_string()),
                    parameters,
                    requires_approval,
                    presentation: FILE_LIST_PRESENTATION,
                    ..OperationDescription::new(OperationName::of_tool_name(LIST_FILES))
                },
                (),
            )?,
        })
    }
}

impl Operation for ListFilesTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ListFilesTool {
    /// What a call reads: the directory it names, and all under it (issue 667).
    fn accesses(&self, arguments: &Value) -> Accesses {
        reading_files(arguments, "path", true)
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (workspace, files) = reading(turn).await?;
        let at = path(
            &operation::arguments::<At>(self.description(), invocation.arguments)?
                .path
                .unwrap_or_default(),
        )?;
        let entries = files.list(&at).await?;
        let listed: Vec<Value> = entries.iter().take(MAX_ENTRIES).map(entry).collect();
        let value = json!({
            "path": at.to_string(),
            "entries": listed,
            "complete": entries.len() <= MAX_ENTRIES,
        });
        Ok(of_file(turn, workspace, &at, None, value))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        Ok(Some(format!(
            "List '{}' in the workspace",
            operation::arguments::<At>(self.description(), arguments)?.path.unwrap_or_default()
        )))
    }
}
