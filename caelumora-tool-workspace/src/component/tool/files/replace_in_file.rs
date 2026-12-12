//! The tool `replace_in_file` of `workspace`: a text replaced in a file of the workspace - once,
//! unless every occurrence is to be replaced -, only as the agent knew the file, if it did.

use super::super::changing;
use super::super::tool;
use super::REPLACE_IN_FILE;
use super::{changing_alike, of_file, path, text, unchanged, write, writing_files};
use async_trait::async_trait;
use caelumora_agents::tool::{Invocation, Tool, ToolError, ToolOutput, ToolResult};
use caelumora_agents::turn::Turn;
use caelumora_api::operation::{self, Operation};
use caelumora_domain::approval::ToolMatcher;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::operation::ValueSchema;
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::tool::Accesses;
use caelumora_domain::tool::ToolPresentation;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::workspace::Workspace;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replace {
    path: String,
    old_text: String,
    new_text: String,
    #[serde(default)]
    replace_all: bool,
}

/// A replacement in a file: its `path`, its `old_text` and `new_text`
/// as text, whether it replaces every occurrence (`replace_all`), and
/// how many `replacements` its result counts.
pub(super) const FILE_EDIT_PRESENTATION: ToolPresentation = ToolPresentation::new("file_edit");

/// `replace_in_file`: replaces a text in a file of the workspace - once, unless every occurrence
/// is to be replaced -, only as the agent knew the file, if it did (`unchanged`).
#[derive(Debug)]
pub(super) struct ReplaceInFileTool {
    description: OperationDescription,
}

impl ReplaceInFileTool {
    /// The tool, asking for approval if `requires_approval`, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts, requires_approval: bool) -> Result<Self, PromptError> {
        let parameters = Parameters::new([
            Parameter::required("path"),
            Parameter::required("old_text"),
            Parameter::required("new_text"),
            Parameter::optional("replace_all").taking(ValueSchema::boolean()),
        ]);
        Ok(Self {
            description: tool(
                prompts,
                OperationDescription {
                    summary: Some("Replaces a passage of a file of the workspace.".to_string()),
                    parameters,
                    requires_approval,
                    presentation: FILE_EDIT_PRESENTATION,
                    ..OperationDescription::new(OperationName::of_tool_name(REPLACE_IN_FILE))
                },
                (),
            )?,
        })
    }
}

impl Operation for ReplaceInFileTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ReplaceInFileTool {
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
        let Replace { path: at, old_text, new_text, replace_all } =
            operation::arguments(self.description(), invocation.arguments)?;
        if old_text.is_empty() {
            return Err(ToolError::InvalidParameter("'old_text' must not be empty".to_string()));
        }
        let at = path(&at)?;
        let (text, now) = text(files.as_ref(), &at).await?;
        if let Some(knew) = turn.last_known::<Workspace>(workspace.id, &at.to_string()) {
            unchanged(&at, knew, now)?;
        }
        let found = text.matches(old_text.as_str()).count();
        let replaced = match (found, replace_all) {
            (0, _) => return Err(ToolError::InvalidParameter(format!("'old_text' does not occur in '{at}'"))),
            (1, _) | (_, true) => text.replace(old_text.as_str(), &new_text),
            (many, false) => return Err(ToolError::InvalidParameter(format!("'old_text' occurs {many} times in '{at}': give more of what surrounds it, or set replace_all"))),
        };
        let (_, digest) = write(files.as_ref(), &at, replaced).await?;
        let value = json!({ "path": at.to_string(), "replacements": found });
        Ok(of_file(turn, workspace, &at, Some(digest), value))
    }

    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Replace { path, old_text, new_text, replace_all } =
            operation::arguments(self.description(), arguments)?;
        let how = if replace_all { "every occurrence" } else { "once" };
        Ok(Some(format!(
            "Replace in '{path}' in the workspace, {how}:\n--- old\n{old_text}\n+++ new\n{new_text}"
        )))
    }

    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        changing_alike(&self.description, &["path"], arguments)
    }
}
