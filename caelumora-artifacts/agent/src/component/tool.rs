//! The tool of `artifacts`, `publish_artifact`: it publishes a file of the session's workspace as
//! a version of an artifact.
//!
//! The version is a fixed copy, kept beyond the workspace, downloaded at the message that
//! published it. Beside it, `publish_file` of `workspace` offers a file as a link to it as it is
//! now.
//!
//! The workspace is reached as `workspace` reaches it to read, through the reader of it the
//! situation hands out (`WorkspaceReader`, issues 344, 516); the file read is handed to the
//! `ArtifactPublisher` the platform binds to the turn's work. Its tool is offered where a file can
//! be published: where the turn may use a workspace in its channel, and a storage of content is
//! configured; a call is checked again all the same, and fails and says so. The result is
//! classified as the artifact, which is classified as the workspace.

use super::{ArtifactsComponent, ARTIFACTS_KIND};
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::situation::Situation;
use caelumora_agent_internal::tool::{
    workspace_reader, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::error::ContentError;
use caelumora_api::operation::{self, described, Operation};
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_artifacts_domain::extension::{ArtifactError, ArtifactPublisher};
use caelumora_domain::operation::{CallPresentation, OperationDescription, Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::scope::Scope;
use caelumora_domain::store::StoreError;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::operation_name::OperationName;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

/// A file published as a version of an artifact (issue 271): its
/// `name`, `version`, `size`, `description` and the `artifact` it is
/// downloaded from.
pub const ARTIFACT_PUBLISH_PRESENTATION: CallPresentation =
    CallPresentation::new("artifact_publish");

/// The one tool of the component.
pub const PUBLISH_ARTIFACT: &str = "publish_artifact";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    path: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

/// The tool `publish_artifact`.
#[derive(Debug)]
pub(super) struct PublishArtifactTool {
    description: OperationDescription,
}

impl PublishArtifactTool {
    /// The tool, asked for as `requires_approval` says, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts, requires_approval: bool) -> Result<Self, PromptError> {
        let tool = OperationDescription {
            summary: Some(
                "Publishes a file of the workspace as a version of an artifact.".to_string(),
            ),
            parameters: Parameters::new([
                Parameter::required("path"),
                Parameter::optional("name"),
                Parameter::optional("description"),
            ]),
            requires_approval,
            presentation: ARTIFACT_PUBLISH_PRESENTATION,
            ..OperationDescription::new(OperationName::of_tool_name(PUBLISH_ARTIFACT))
        };
        Ok(Self { description: described(prompts, NAMESPACE, ARTIFACTS_KIND, tool, ())? })
    }
}

/// What publishing failed of, as the model is told it: what it can correct (a name, a file, a
/// label) is a parameter; the storage failing is not. A file that changed while it was kept is the
/// storage's `Changed`, told with what the model can do about it.
fn tool_error(error: ArtifactError) -> ToolError {
    match error {
        ArtifactError::Invalid(_) | ArtifactError::ClassifiedOtherwise(_) => {
            ToolError::InvalidParameter(error.to_string())
        }
        ArtifactError::Content(ContentError::Changed) => ToolError::InvalidParameter(
            "the file changed while it was published; publish it again once it is written"
                .to_string(),
        ),
        ArtifactError::Content(e) => e.into(),
        ArtifactError::StorageGone(e) => e.into(),
        ArtifactError::Store(StoreError::NameTaken { .. }) => ToolError::InvalidParameter(
            "an artifact of that name in this project is someone else's: publish under another \
             name"
                .to_string(),
        ),
        ArtifactError::Store(StoreError::PermissionDenied(_)) => {
            ToolError::PermissionDenied("publishing an artifact here".to_string())
        }
        error => ToolError::ExecutionFailed(error.to_string()),
    }
}

#[async_trait]
impl ToolProvider for ArtifactsComponent {
    fn description(&self) -> String {
        self.description.clone()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::clone(&self.publish)]
    }

    /// Its tool where a file can be published: where the work may use a
    /// workspace in its channel, and a storage of content is configured
    /// (issues 290, 282).
    async fn offered(&self, situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
        // A work that reaches no workspace is told so first; one that does is given no publisher
        // only where no storage of content is configured.
        workspace_reader(situation).await.map_err(|e| e.to_string())?;
        if !situation.has_writer::<dyn ArtifactPublisher>().await {
            return Err("no storage of content is configured".to_string());
        }
        Ok(self.tools())
    }
}

impl Operation for PublishArtifactTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for PublishArtifactTool {
    /// What the call does, as an approver reads it and its channel shows it: which file is
    /// published as what.
    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Publish { path, name, .. } = operation::arguments(self.description(), arguments)?;
        Ok(Some(match name {
            Some(name) => format!("Publish '{path}' in the workspace as the artifact '{name}'"),
            None => format!("Publish '{path}' in the workspace as an artifact"),
        }))
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Publish { path, name, description } =
            operation::arguments(self.description(), invocation.arguments)?;
        let at = WorkspacePath::parse(&path)?;
        let name = match name.as_deref().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => at.file_name().unwrap_or_default().to_string(),
        };
        let description = description.as_deref().map(str::trim).filter(|d| !d.is_empty());
        let channel = (turn.situation().session_id(), turn.situation().channel_id());
        // Into the project its session's results go to (issue 467), as the session is now.
        let session = turn.situation().session().await?.ok_or_else(|| {
            ToolError::ExecutionFailed("the turn is in no session to publish in".to_string())
        })?;
        let name = ScopedName::new(name, Scope::ProjectScope { project_id: session.project() })
            .map_err(|e| tool_error(ArtifactError::from(e)))?;
        let (workspace, files) = workspace_reader(&turn.situation()).await?.files().await?;
        let content = files.read(&at).await?;
        let publisher = turn
            .writer::<dyn ArtifactPublisher>()
            .await
            .ok_or_else(|| tool_error(ArtifactError::NotConfigured))?;
        let (artifact, number) = publisher
            .publish(channel, content, &workspace.classification, &name, description)
            .await
            .map_err(tool_error)?;
        let version = artifact.version(number).ok_or_else(|| {
            ToolError::ExecutionFailed(format!("version {number} of the artifact is missing"))
        })?;
        let mut result = json!({
            "artifact": artifact.id,
            "version": number,
            "name": artifact.name.name.to_string(),
            "size": version.size,
            "digest": version.digest,
            "path": at.to_string(),
        });
        // The version's, as it was published (issue 23).
        if let Some(description) = &version.description {
            result["description"] = json!(description.to_string());
        }
        Ok(ToolOutput::classified(result, artifact.classification.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What publishing failed of, as the tool tells its model: what a storage of content reported
    /// as everywhere else, a file that changed with what the model can do about it.
    #[test]
    fn an_artifacts_errors_are_told_the_model_as_a_storages_are() {
        assert!(matches!(
            tool_error(ArtifactError::Content(ContentError::TooLarge { limit: 1 })),
            ToolError::InvalidParameter(_)
        ));
        assert!(matches!(
            tool_error(ArtifactError::Content(ContentError::Unavailable("broken".to_string()))),
            ToolError::ExecutionFailed(_)
        ));
        let changed = tool_error(ArtifactError::Content(ContentError::Changed));
        assert!(
            matches!(&changed, ToolError::InvalidParameter(m) if m.contains("publish it again")),
            "{changed}"
        );
    }
}
