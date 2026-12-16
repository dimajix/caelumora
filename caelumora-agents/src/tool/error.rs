//! What a tool call fails with (`ToolError`): the kinds of failure a tool reports, how what the
//! services it uses fail with is told the model as one of them, and the status and the result the
//! model is given for each (issue 57).

use super::result::{forbidden_result, result_text, unsuccessful_result};
use caelumora_api::command::CommandError;
use caelumora_api::error::AttachmentError;
use caelumora_api::error::ContentError;
use caelumora_api::error::StorageGone;
use caelumora_api::function::FunctionError;
use caelumora_api::model::ModelError;
use caelumora_api::operation::ArgumentsError;
use caelumora_api::reader::ViewError;
use caelumora_api::workspace::{StorageError, WorkspaceError};
use caelumora_domain::prompt_catalogue::{context, PromptTexts};
use caelumora_domain::tool::ToolResultStatus;

/// Why a tool call failed, as its tool or the executor reports it.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error("invalid parameter: {0}")]
    InvalidParameter(String),
    #[error("tool execution failed: {0}")]
    ExecutionFailed(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
}

/// What a tool, or what it uses, gives back or fails with.
pub type ToolResult<T> = Result<T, ToolError>;

/// What an operation of the session failed with, as the model is told it (issue 645): one it may
/// not see or invoke as an unknown tool - named as the kernel named it; the tool that called it
/// names it by its own name -, a refusal as denied, arguments as invalid, else as failed, each by
/// what the kernel said, not as a person is told it.
impl From<CommandError> for ToolError {
    fn from(error: CommandError) -> Self {
        match error {
            CommandError::Unknown(name) => ToolError::UnknownTool(name),
            CommandError::Forbidden { refused, .. } => {
                ToolError::PermissionDenied(refused.to_string())
            }
            CommandError::PermissionDenied { reason, .. } => ToolError::PermissionDenied(reason),
            CommandError::InvalidArguments { reason, .. } => ToolError::InvalidParameter(reason),
            CommandError::Failed { reason, .. } => ToolError::ExecutionFailed(reason),
            CommandError::Empty => ToolError::ExecutionFailed(error.to_string()),
        }
    }
}

/// Arguments of a call that are not what its tool reads (issue 111): the model's to correct, told
/// as serde tells what does not fit ("missing field `text`", "invalid type: …").
impl From<ArgumentsError> for ToolError {
    fn from(error: ArgumentsError) -> Self {
        ToolError::InvalidParameter(error.reason)
    }
}

/// What a function called as a tool failed with (issue 645): arguments it cannot use as the
/// model's to correct, anything else as the call's failure.
impl From<FunctionError> for ToolError {
    fn from(error: FunctionError) -> Self {
        match error {
            FunctionError::InvalidArguments(reason) => ToolError::InvalidParameter(reason),
            FunctionError::Failed(reason) => ToolError::ExecutionFailed(reason),
        }
    }
}

/// What a model is told when a tool of its agent could not follow an edge
/// of the views: what cannot be reached is the model's to correct; a
/// failure is the tool's.
impl From<ViewError> for ToolError {
    fn from(error: ViewError) -> Self {
        match error {
            ViewError::Forbidden { .. } => ToolError::PermissionDenied(error.to_string()),
            ViewError::Failed(_) => ToolError::ExecutionFailed(error.to_string()),
            ViewError::Attachment(error) => error.into(),
            _ => ToolError::InvalidParameter(error.to_string()),
        }
    }
}

/// What a model a tool asks failed with (issue 525), as the agent's model is told it: a request the
/// asked model does not take is the agent's model's to correct, anything else the asked model's
/// server's failure.
impl From<ModelError> for ToolError {
    fn from(error: ModelError) -> Self {
        match error {
            ModelError::Unfit { .. } => ToolError::InvalidParameter(error.to_string()),
            ModelError::Connection { .. }
            | ModelError::Rejected { .. }
            | ModelError::Backend { .. }
            | ModelError::InvalidResponse { .. } => ToolError::ExecutionFailed(error.to_string()),
        }
    }
}

/// What reaching an attachment failed with (issue 282), as the model is told it: a storage that
/// failed, is no longer configured, or holds other bytes than were kept is the tool's, as is what
/// a tool gave its model that may not be kept (`TooMany`, issue 512); an attachment that is not
/// there, or what does not fit, the model's to correct.
impl From<AttachmentError> for ToolError {
    fn from(error: AttachmentError) -> Self {
        match error {
            AttachmentError::Content(e) => e.into(),
            AttachmentError::StorageGone(e) => e.into(),
            AttachmentError::Altered(_) | AttachmentError::TooMany(_) => {
                ToolError::ExecutionFailed(error.to_string())
            }
            AttachmentError::NotConfigured
            | AttachmentError::ClassificationRefused
            | AttachmentError::StorageNotCleared(_)
            | AttachmentError::NotAParticipant(_)
            | AttachmentError::NotFound(_)
            | AttachmentError::Invalid(_) => ToolError::InvalidParameter(error.to_string()),
        }
    }
}

/// What a tool gave its model that could not be kept (issue 512), as the model is told it: the
/// tool's failure, never the model's to correct - a storage no longer configured without its name.
pub(super) fn not_kept(error: AttachmentError) -> ToolError {
    match error {
        AttachmentError::StorageGone(e) => e.into(),
        error => {
            ToolError::ExecutionFailed(format!("what the tool gave could not be kept: {error}"))
        }
    }
}

/// That the workspace could not be used as a call needs it, as the model is told it: the tool's
/// failure - a storage no longer configured without its name -, and what its storage reported is
/// told.
impl From<WorkspaceError> for ToolError {
    fn from(error: WorkspaceError) -> Self {
        match error {
            WorkspaceError::StorageGone(e) => e.into(),
            WorkspaceError::Storage(e) => e.into(),
            error => ToolError::ExecutionFailed(error.to_string()),
        }
    }
}

/// A storage that what is kept names, no longer configured (issue 466), as the model is told it:
/// the tool's failure, without the name, which is the configuration's - as a user is told it.
impl From<StorageGone> for ToolError {
    fn from(_: StorageGone) -> Self {
        ToolError::ExecutionFailed(
            "the storage of what was asked for is no longer configured".to_string(),
        )
    }
}

/// What a storage of content reported (issue 466), as the model is told it: content too large,
/// or other than it was said to be, is the model's to correct; a storage that failed, or a key it
/// does not know, is not.
impl From<ContentError> for ToolError {
    fn from(error: ContentError) -> Self {
        match error {
            ContentError::TooLarge { .. } | ContentError::Changed => {
                ToolError::InvalidParameter(error.to_string())
            }
            ContentError::Unavailable(_)
            | ContentError::InvalidKey(_)
            | ContentError::NotFound(_) => ToolError::ExecutionFailed(error.to_string()),
        }
    }
}

/// What a workspace's storage reports, as the model is told it: what names something that is not
/// there, or is not what the call needs, is the model's to correct; that the storage failed is not.
impl From<StorageError> for ToolError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::Unavailable(_) => ToolError::ExecutionFailed(error.to_string()),
            StorageError::InvalidPath(_)
            | StorageError::NotFound(_)
            | StorageError::Exists(_)
            | StorageError::IsADirectory(_)
            | StorageError::NotADirectory(_)
            | StorageError::NotEmpty(_)
            | StorageError::TooLarge { .. }
            | StorageError::UnknownProcess(_) => ToolError::InvalidParameter(error.to_string()),
        }
    }
}

impl ToolError {
    /// What went wrong, without the kind of failure its message names before it: the name of an
    /// unknown tool, else the error's own text - as what an agent did of its own accord is told
    /// (`ActivityFailed`).
    pub fn reason(&self) -> &str {
        match self {
            ToolError::UnknownTool(reason)
            | ToolError::InvalidParameter(reason)
            | ToolError::ExecutionFailed(reason)
            | ToolError::PermissionDenied(reason) => reason,
        }
    }

    /// The status and the model-facing result, worded by `prompts`, for a
    /// call that failed with this error. `available` names the tools that do
    /// exist, offered when the model called one that does not. What went
    /// wrong is the error's own text, which is no text of the catalogue
    /// (issue 57).
    pub fn to_result(
        &self,
        prompts: &PromptTexts,
        available: &[String],
    ) -> (ToolResultStatus, String) {
        let (status, message) = match self {
            ToolError::PermissionDenied(_) => {
                return (ToolResultStatus::Forbidden, forbidden_result(prompts))
            }
            ToolError::UnknownTool(name) => (
                ToolResultStatus::UnknownTool,
                result_text(
                    prompts,
                    "unknown_tool",
                    context! { name, available => available.to_vec() },
                ),
            ),
            ToolError::InvalidParameter(reason) => (
                ToolResultStatus::InvalidArguments,
                result_text(prompts, "invalid_arguments", context! { reason }),
            ),
            ToolError::ExecutionFailed(reason) => {
                (ToolResultStatus::Failed, result_text(prompts, "failed", context! { reason }))
            }
        };
        (status, unsuccessful_result(status, message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use caelumora_domain::content::ContentId;

    /// What an operation of the session failed with is told the model as a tool's failure of the
    /// same kind (issue 645), by what the kernel said: unknown, denied, invalid or failed.
    #[test]
    fn a_session_operations_failure_is_told_as_a_tools() {
        use caelumora_api::command::CommandError;
        use caelumora_domain::security::Refused;
        let told = |error: CommandError| ToolError::from(error).to_string();
        let command = || "channel create".to_string();
        assert_eq!(
            told(CommandError::Unknown("channel create".to_string())),
            "unknown tool: channel create"
        );
        let refused = Refused { subject: "command", action: "ExecuteCommand".to_string() };
        assert!(matches!(
            ToolError::from(CommandError::Forbidden { command: command(), refused }),
            ToolError::PermissionDenied(_)
        ));
        let denied =
            CommandError::PermissionDenied { command: command(), reason: "no".to_string() };
        assert_eq!(told(denied), "permission denied: no");
        let invalid =
            CommandError::InvalidArguments { command: command(), reason: "missing".to_string() };
        assert_eq!(told(invalid), "invalid parameter: missing", "the model's to correct");
        let failed = CommandError::Failed { command: command(), reason: "taken".to_string() };
        assert_eq!(told(failed), "tool execution failed: taken");
        assert!(matches!(ToolError::from(CommandError::Empty), ToolError::ExecutionFailed(_)));
    }

    /// What a storage of content reported is told alike, whatever it keeps (issue 466): what the
    /// model can correct as a parameter, a storage that failed as the tool's failure.
    #[test]
    fn a_storages_failure_is_the_tools_and_what_does_not_fit_the_models() {
        let corrected = |error: ToolError| matches!(error, ToolError::InvalidParameter(_));
        let failed = |error: ToolError| matches!(error, ToolError::ExecutionFailed(_));
        assert!(corrected(ContentError::TooLarge { limit: 1 }.into()));
        assert!(corrected(ContentError::Changed.into()));
        assert!(failed(ContentError::Unavailable("permission denied".to_string()).into()));
        assert!(
            failed(ContentError::NotFound("attachments/a".to_string()).into()),
            "a key its owner made"
        );
        assert!(
            corrected(AttachmentError::Content(ContentError::TooLarge { limit: 1 }).into()),
            "an attachment's, as the storage's"
        );
        assert!(failed(
            AttachmentError::Content(ContentError::Unavailable("permission denied".to_string()))
                .into()
        ));
        let gone = ToolError::from(AttachmentError::StorageGone(StorageGone("old".to_string())));
        assert!(
            matches!(&gone, ToolError::ExecutionFailed(m) if !m.contains("old")),
            "a storage no longer configured, without its name: {gone}"
        );
        let gone = ToolError::from(WorkspaceError::StorageGone(StorageGone("old".to_string())));
        assert!(
            matches!(&gone, ToolError::ExecutionFailed(m) if !m.contains("old")),
            "a workspace's too: {gone}"
        );
        assert!(
            failed(AttachmentError::Altered(ContentId::new()).into()),
            "other bytes than were kept"
        );
        assert!(corrected(AttachmentError::NotFound(ContentId::new()).into()));
    }

    #[test]
    fn each_error_maps_to_its_own_status_with_a_next_step() {
        let available = vec!["calculator".to_string(), "echo".to_string()];
        let cases = [
            (
                ToolError::UnknownTool("shell".to_string()),
                ToolResultStatus::UnknownTool,
                "Available tools: calculator, echo",
            ),
            (
                ToolError::InvalidParameter("'x' is missing".to_string()),
                ToolResultStatus::InvalidArguments,
                "call the tool again",
            ),
            (
                ToolError::ExecutionFailed("disk full".to_string()),
                ToolResultStatus::Failed,
                "disk full",
            ),
            (
                ToolError::PermissionDenied("rule 7: no shell after 18:00".to_string()),
                ToolResultStatus::Forbidden,
                "not permitted",
            ),
        ];
        for (error, expected, fragment) in cases {
            let (status, result) = error.to_result(&testing::prompts(), &available);
            assert_eq!(status, expected);
            let json: serde_json::Value = serde_json::from_str(&result).unwrap();
            assert_eq!(json["status"], serde_json::to_value(expected).unwrap());
            let message = json["message"].as_str().unwrap();
            assert!(message.contains(fragment), "{:?}: {}", expected, message);
        }
    }

    #[test]
    fn a_policy_refusal_does_not_disclose_the_policy() {
        let (_, result) = ToolError::PermissionDenied("rule 7: no shell after 18:00".to_string())
            .to_result(&testing::prompts(), &[]);
        assert!(!result.contains("rule 7"), "{}", result);
        assert_eq!(result, forbidden_result(&testing::prompts()));
    }
}
