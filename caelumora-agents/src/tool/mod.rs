//! Tools (issues 52, 584): a tool (`Tool`), the facet that gives an agent tools (`ToolProvider`,
//! `FixedTools`, and `DiscoveredTools` for tools discovered of a remote side), the `ToolExecutor`
//! that runs an agent's tool calls with the tools of its providers and with the checks the kernel
//! keeps to itself (issues 127, 280), what tools share - a text given a page at a time (`page_of`,
//! issue 282), or kept whole beside a preview (`KeepWholeAbove`, issue 552) -, and the built-in
//! tool components, one file per component kind. A component that offers tools along with another
//! facet - a prompt part, say - stays in `components`.

pub mod ask_user;
pub mod calculator;
mod discovered;
pub mod echo;
mod kept;
mod page;
mod providers;
pub mod sleep;
pub mod turn_end;

pub use discovered::{DiscoveredTools, ToolSource, Undiscovered};
pub use kept::{cut_to_preview, KeepWholeAbove};
pub use page::{page_of, page_parameters, TextPage, TextPosition};

use crate::prompt::NAMESPACE;
use crate::situation::Situation;
use crate::turn::{Turn, TurnChanges};
use async_trait::async_trait;
use caelumora_api::component::LibraryComponents;
use caelumora_api::component::{ComponentImpl, ComponentResult};
use caelumora_api::error::AttachmentError;
use caelumora_api::error::ContentError;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::error::StorageGone;
use caelumora_api::model::ModelError;
use caelumora_api::reader::ViewError;
use caelumora_api::runtime::{ActorRuntime, CallPermit};
use caelumora_api::workspace::{
    StorageError, WorkspaceError, WorkspaceReader, WorkspaceResult, WorkspaceWriter,
};
use caelumora_domain::approval::ToolMatcher;
use caelumora_domain::confidentiality::{Classification, Compartment, Confidentiality};
use caelumora_domain::content::ContentRef;
use caelumora_domain::context::KnowledgeRef;
use caelumora_domain::course::Steering;
use caelumora_domain::message::Message;
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::question::{Answers, Questions};
use caelumora_domain::tool::{
    Accesses, ToolCall, ToolCallResult, ToolCallState, ToolContent, ToolDescription,
    ToolParameters, ToolPresentation, ToolResultStatus, ToolSet, ToolVisibility,
};
use caelumora_domain::turn::{GivenUpReason, StagedChange};
use chrono::Utc;
use providers::ToolProviders;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt::Debug;
use std::future::Future;
use std::iter;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, error, info, warn};

/// One of an agent's notes, private notes or memory entries acted on (issues 303, 607): its `id`
/// and what was done to it (`status`), its new `text` where the arguments hold one - written or
/// updated -, and for a reclassification its new `classification`. What was revoked, forgotten or
/// reclassified is named by its number alone. Shared by the notes and the memory, which keep their
/// entries alike.
pub const NOTE_PRESENTATION: ToolPresentation = ToolPresentation::new("note");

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

pub type ToolResult<T> = Result<T, ToolError>;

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
fn not_kept(error: AttachmentError) -> ToolError {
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

/// What a tool gives back (issue 133): its value and, if the tool classifies it - by its input, by
/// what it read, by the source it drew on - how sensitive it is. `None` leaves it to the tool's
/// configuration or the channel (`ToolExecutor`). And what its model is given with the result as
/// it is given an attachment: the attachments of its channel the tool shows it again (issue 282,
/// `ToolCallResult::shown`), and the files the tool gives it (issue 512), which the executor keeps
/// as the result's (`ToolCallResult::files`). And what the tool read for it (issue 538), which the
/// executor records with the turn and keeps on the result (`ToolCallResult::knowledge`) where the
/// model is given it.
///
/// And what the call changes of its turn (issue 667), which the executor takes over only where the
/// model is given the result - a call that fails, is broken off or whose result is withheld leaves
/// nothing: what it stages for a system service, committed with the turn (issue 518), what it
/// gives the agent to read, after the step (issue 389), and the attachments it puts aside for the
/// turn's answer (issue 282). And what it asks of the turn's course (issue 668), which goes with
/// the result where the model is given it (`ToolCallResult::steering`).
#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub value: Value,
    pub classification: Option<Classification>,
    pub shown: Vec<ContentRef>,
    pub files: Vec<ToolContent>,
    pub knowledge: Vec<KnowledgeRef>,
    pub changes: TurnChanges,
    pub steering: Option<Steering>,
}

impl ToolOutput {
    /// `value`, classified `classification` by the tool.
    pub fn classified(value: Value, classification: Classification) -> Self {
        Self { classification: Some(classification), ..value.into() }
    }

    /// `value`, which tells only what the model asked for - derived from the arguments, or of what
    /// the turn was given -, classified as the turn's label (issue 168).
    pub fn of_turn(value: Value, turn: &Turn<'_>) -> Self {
        Self::classified(value, turn.situation().label())
    }

    /// The output with `change` staged for its system service after what it staged before.
    ///
    /// # Errors
    /// `ExecutionFailed` if the change cannot be written to be kept with the turn.
    pub fn stage<C: StagedChange>(mut self, change: &C) -> ToolResult<Self> {
        self.changes
            .stage(change)
            .map_err(|e| ToolError::ExecutionFailed(format!("the change cannot be kept: {e}")))?;
        Ok(self)
    }

    /// The output with `message` given the agent to read, as the knowledge `knowledge` if it is
    /// knowledge - not a second time where it is given already (`Turn::given_already`).
    pub fn give(mut self, message: Message, knowledge: Option<KnowledgeRef>) -> Self {
        self.changes.give(message, knowledge);
        self
    }

    /// The output with `attachment` put aside for the turn's answer.
    pub fn put_aside(mut self, attachment: ContentRef) -> Self {
        self.changes.put_aside(attachment);
        self
    }

    /// The output asking `steering` of the turn's course: a plan adopted, the turn's end.
    pub fn steer(mut self, steering: Steering) -> Self {
        self.steering = Some(steering);
        self
    }
}

/// A value the tool does not classify.
impl From<Value> for ToolOutput {
    fn from(value: Value) -> Self {
        Self {
            value,
            classification: None,
            shown: Vec::new(),
            files: Vec::new(),
            knowledge: Vec::new(),
            changes: TurnChanges::default(),
            steering: None,
        }
    }
}

/// The arguments of a tool call read as `T`, the struct that names the
/// tool's parameters - the one way built-in tools read their parameters
/// (issue 111). Arguments that do not fit are the model's to correct:
/// `InvalidParameter` with serde's account of what is wrong ("missing field
/// `text`", "invalid type: …"). No arguments at all read as an empty object,
/// so that a tool whose parameters are all optional accepts them.
pub fn arguments<T: DeserializeOwned>(params: &Value) -> ToolResult<T> {
    let empty = Value::Object(Default::default());
    let params = if params.is_null() { &empty } else { params };
    T::deserialize(params).map_err(|e| ToolError::InvalidParameter(e.to_string()))
}

/// The parameter `id` of a tool that takes the number of an entry, e.g. a
/// note to revoke.
pub fn id_argument<T: DeserializeOwned>(params: &Value) -> ToolResult<T> {
    #[derive(Deserialize)]
    struct Id<T> {
        id: T,
    }
    let Id { id } = arguments(params)?;
    Ok(id)
}

/// The parameters `level` and `compartments` of a tool that reclassifies
/// something (issue 133), as a classification. One that cannot be - a
/// public one with compartments - is the model's to correct.
pub fn classification_argument(params: &Value) -> ToolResult<Classification> {
    #[derive(Deserialize)]
    struct Asked {
        level: Confidentiality,
        #[serde(default)]
        compartments: Vec<String>,
    }
    let Asked { level, compartments } = arguments(params)?;
    Classification::new(level, compartments.into_iter().map(Compartment::new))
        .map_err(|e| ToolError::InvalidParameter(e.to_string()))
}

/// The text `key` of `prompts` about the tools the component kind `kind`
/// offers (issue 57), among the texts of `namespace` - the agents' or a
/// plugin's -, rendered with `values`: `description` that of its tool set,
/// `<tool>` that of a tool, `<tool>.<path>` that of a parameter
/// (`ToolParameters::describe`), any other a text a tool's result gives. The
/// texts of tools are rendered once, when their component is made.
///
/// # Errors
/// `PromptError` if the catalogue has no such text, or it cannot be
/// rendered with `values`.
pub fn tool_text(
    prompts: &PromptTexts,
    namespace: &str,
    kind: &str,
    key: &str,
    values: impl Serialize,
) -> Result<String, PromptError> {
    prompts.render(&format!("{namespace}.tools.{kind}.{key}"), values)
}

/// `tool`, one of the component kind `kind`, with its description and
/// those of its parameters not described yet from the texts of `namespace`
/// in `prompts`, rendered with `values` (`tool_text`).
///
/// # Errors
/// As `tool_text`, for the first text that cannot be had.
pub fn described(
    prompts: &PromptTexts,
    namespace: &str,
    kind: &str,
    mut tool: ToolDescription,
    values: impl Serialize,
) -> Result<ToolDescription, PromptError> {
    tool.description = tool_text(prompts, namespace, kind, &tool.name, &values)?;
    tool.parameters
        .describe(&tool.name, &mut |path| tool_text(prompts, namespace, kind, path, &values))?;
    Ok(tool)
}

/// The parameters of a tool that reclassifies the entry numbered `id`:
/// `id`, which the tool's own text describes (`described`), and `level`
/// and `compartments`, described by the texts every such tool shares.
///
/// # Errors
/// As `tool_text`.
pub fn reclassify_parameters(prompts: &PromptTexts) -> Result<ToolParameters, PromptError> {
    let shared = |key| tool_text(prompts, NAMESPACE, "reclassify", key, ());
    Ok(ToolParameters::object(
        [
            ("id", ToolParameters::number()),
            ("level", ToolParameters::string().described(shared("level")?)),
            (
                "compartments",
                ToolParameters::array(
                    ToolParameters::string().described(shared("compartments.item")?),
                )
                .described(shared("compartments")?),
            ),
        ],
        ["id", "level"],
    ))
}

/// The parameter `text` of a tool that notes or remembers something,
/// trimmed; an empty one is no text.
pub fn text_argument(params: &Value) -> ToolResult<String> {
    #[derive(Deserialize)]
    struct Text {
        text: String,
    }
    let Text { text } = arguments(params)?;
    let text = text.trim();
    if text.is_empty() {
        return Err(ToolError::InvalidParameter("'text' must not be empty".to_string()));
    }
    Ok(text.to_string())
}

/// The text `key` of `prompts` for the result of a tool call (issue 57),
/// rendered with `values`.
pub(crate) fn result_text(
    prompts: &PromptTexts,
    key: &str,
    values: impl Serialize,
) -> Result<String, PromptError> {
    prompts.render(&format!("{NAMESPACE}.results.{key}"), values)
}

/// What the model is given as the result of a tool call that produced none
/// (issue 15): a small JSON object with the `status` and a `message` that
/// says what happened and what to do next, e.g.
/// `{"status":"denied","message":"The user declined ..."}`. Successful
/// results are passed on unchanged. A `message` that cannot be had is
/// logged, and the model is given the status alone: what happened, if not
/// what to do next - the call is answered all the same.
fn unsuccessful_result(status: ToolResultStatus, message: Result<String, PromptError>) -> String {
    match message {
        Ok(message) => status.as_content(Some(&message)),
        Err(e) => {
            error!("The model is told only the status '{status:?}' of a tool call: {e}");
            status.as_content(None)
        }
    }
}

/// What the model is given as the result of a call that succeeded: the
/// tool's `value` - marked as the agent's alone, by the text of `prompts`,
/// if the channel does not see it (issue 66), i.e. if the call's result is
/// its owner's (`Visibility::Owner`). The answer text is always published,
/// so a result the channel does not see is worthless redacted if the model
/// quotes it. A value that is text - a skill loaded, the text of a remote
/// tool - is given as the text it is (issue 22), not as a JSON string; any
/// other as JSON.
///
/// # Errors
/// `PromptError` if the mark is needed and cannot be had: the result is
/// not to be given without it.
pub fn successful_result(
    prompts: &PromptTexts,
    value: Value,
    visibility: ToolVisibility,
) -> Result<String, PromptError> {
    if visibility.result.is_channel() {
        return Ok(match value {
            Value::String(text) => text,
            value => value.to_string(),
        });
    }
    let owners = result_text(prompts, "owners", ())?;
    Ok(match value {
        Value::String(text) => format!("{text}\n\n[{owners}]"),
        value => serde_json::json!({ "result": value, "note": owners }).to_string(),
    })
}

/// The result for a call a user declined.
pub(crate) fn denied_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Denied, result_text(prompts, "denied", ()))
}

/// The result for a call nobody approved in time.
pub(crate) fn timed_out_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::TimedOut, result_text(prompts, "timed_out", ()))
}

/// The result for a call whose questions a person declined to answer
/// (issue 165), by saying so or by writing a message instead.
pub(crate) fn declined_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Declined, result_text(prompts, "declined", ()))
}

/// The result for a call whose questions nobody asked is left to answer
/// (issue 482): those asked left the channel, and it was not executed.
pub(crate) fn unanswered_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::NotExecuted, result_text(prompts, "unanswered", ()))
}

/// The result for a call that was approved but had not started when its agent was loaded again
/// (issue 75): the server or the session stopped before the call ran (issue 377). Never run then -
/// the model decides.
pub(crate) fn not_executed_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::NotExecuted, result_text(prompts, "not_executed", ()))
}

/// The result for a call that was running when its agent was cut off - the server stopped or
/// crashed - (issue 20), found so as its turn is resumed: it may have taken effect, and is never
/// run again - the model checks before it calls it again.
pub(crate) fn cut_off_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Interrupted, result_text(prompts, "cut_off", ()))
}

/// The result for a call that was running when its turn was cancelled or
/// given up (issue 161): it was interrupted, and what it did before stays
/// done. The executor cannot tell how far it got - the model checks before
/// it calls it again.
pub(crate) fn interrupted_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Interrupted, result_text(prompts, "interrupted", ()))
}

/// Why a running call is broken off (issues 161, 276), which decides what
/// the model is told of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Interruption {
    /// Its turn was cancelled or given up: no further call of the step runs.
    TurnEnded,
    /// Its channel stopped (issue 377): the turn is kept, to be resumed;
    /// the calls of the step still to run are not run then (issue 75).
    Stopped,
    /// A user, called so, interrupted this call alone: the turn goes on.
    ByUser(String),
}

impl Interruption {
    /// The result of a call interrupted so, `after` it ran so long, worded
    /// by `prompts`.
    fn result(&self, prompts: &PromptTexts, after: Duration) -> String {
        let seconds = format!("{:.1}", after.as_secs_f64());
        match self {
            Self::TurnEnded => interrupted_result(prompts),
            Self::Stopped => unsuccessful_result(
                ToolResultStatus::Interrupted,
                result_text(prompts, "interrupted_stopped", context! { seconds }),
            ),
            Self::ByUser(by) => unsuccessful_result(
                ToolResultStatus::Interrupted,
                result_text(prompts, "interrupted_by_user", context! { by, seconds }),
            ),
        }
    }
}

/// The result for a call that a user, `by`, interrupted before it ran
/// (issue 276): it was not run, and the turn goes on.
pub(crate) fn skipped_result(prompts: &PromptTexts, by: &str) -> String {
    unsuccessful_result(
        ToolResultStatus::NotExecuted,
        result_text(prompts, "skipped", context! { by }),
    )
}

/// The result for a call that had no result when its turn ended (issue
/// 148): it never ran, because of what the text `cause` of `prompts` says -
/// "the turn ended before it ran, because it was cancelled" (`TurnEnd`).
pub(crate) fn abandoned_result(prompts: &PromptTexts, cause: &TurnEnd) -> String {
    let message = prompts
        .render(&cause.key(), ())
        .and_then(|cause| result_text(prompts, "abandoned", context! { cause }));
    unsuccessful_result(ToolResultStatus::NotExecuted, message)
}

/// Why a turn ended with calls that never ran (issue 148), as the model is
/// told it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TurnEnd<'a> {
    /// It was taken over as it stood, cancelled or not.
    Committed { cancelled: bool },
    /// It was given up for its reason.
    GivenUp(&'a GivenUpReason),
}

impl TurnEnd<'_> {
    /// The key of the text that says why: the kernel's for a turn given up
    /// (`kernel.given_up_cause`), the agents' otherwise.
    fn key(&self) -> String {
        match self {
            TurnEnd::Committed { cancelled: true } => {
                format!("{NAMESPACE}.results.ended_because.cancelled")
            }
            TurnEnd::Committed { cancelled: false } => {
                format!("{NAMESPACE}.results.ended_because.ended")
            }
            TurnEnd::GivenUp(reason) => reason.cause_key(),
        }
    }
}

/// The result for a call whose result is classified `classification`, which
/// may not flow into the channel (issue 133). The model is told the
/// classification, so that it can tell the user why, and not to look for
/// the result elsewhere.
pub(crate) fn withheld_result(prompts: &PromptTexts, classification: &Classification) -> String {
    unsuccessful_result(
        ToolResultStatus::Withheld,
        result_text(prompts, "withheld", context! { classification => classification.to_string() }),
    )
}

/// The result for a call the policy does not permit. Deliberately without the
/// reason: telling the model why describes the policy to something that may
/// try to route around it. The reason is in the log.
pub(crate) fn forbidden_result(prompts: &PromptTexts) -> String {
    unsuccessful_result(ToolResultStatus::Forbidden, result_text(prompts, "forbidden", ()))
}

impl ToolError {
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

/// A tool an agent may call (issue 584): what its model is offered of it, and how a call of it is
/// described, asked about, matched and carried out - each of the one call, found by the tool's
/// name (`ToolProviders`), never matching it again.
#[async_trait]
pub trait Tool: Send + Sync + Debug {
    /// The tool as the model is offered it - its name, parameters, approval, visibility,
    /// presentation -, held by the tool.
    fn description(&self) -> &ToolDescription;

    /// Carries a call out with `params` - with the `answers` to the questions it asked for the
    /// call (`questions`), if it asked any -, reading its turn through `turn`: what it changes of
    /// the turn comes with its output (issue 667).
    async fn execute(
        &self,
        params: &Value,
        answers: Option<&Answers>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput>;

    /// What a call with `params` asks a person before it runs (issue 165): the answers are handed
    /// to `execute`, and reach the model only as far as the tool puts them into its result. By
    /// default nothing; an error is the call's, as with `describe`.
    fn questions(&self, _params: &Value) -> ToolResult<Option<Questions>> {
        Ok(None)
    }

    /// What other calls are like a call with `params` (issue 13): the matcher a rule derived from
    /// it is offered with. By default as the tool's parameters tell (`ToolMatcher::proposed`):
    /// every argument exactly, one written in a language by its meaning; a tool that knows more of
    /// what makes two calls alike says better.
    fn matcher(&self, params: &Value) -> ToolMatcher {
        ToolMatcher::proposed(self.description(), params)
    }

    /// What a call with `params` reads and writes (issue 667): no call of a turn's step runs
    /// before an earlier one it conflicts with has ended. By default what the tool's description
    /// declares (`ToolDescription::accesses`); a tool that knows more of the call - the file it
    /// writes - says better.
    fn accesses(&self, _params: &Value) -> Accesses {
        self.description().accesses.clone()
    }

    /// What a call with `params` does, in words for a person: put to whoever decides on it, and
    /// shown with the call (`ToolCall::description`, issue 586). By default nothing - the call is
    /// shown by its arguments -, for a tool that says nothing of a call beyond them. An error is
    /// the call's: arguments the tool cannot describe it cannot run with either.
    fn describe(&self, _params: &Value) -> ToolResult<Option<String>> {
        Ok(None)
    }
}

/// The facet of a component that gives an agent tools (issues 52, 584): the tools themselves, and
/// what concerns them as a set - what they are for, which of them a piece of work is offered, where
/// their arguments go.
#[async_trait]
pub trait ToolProvider: Send + Sync + Debug {
    /// What its tools are for, written for a model: the description of its
    /// tool set, which is named after its component (issue 194).
    fn description(&self) -> String;
    /// Every tool it has now: those it may offer, by which a call finds its tool, and whose names
    /// no other provider of the agent may have. Asked at every call, since they may change while
    /// the agent runs (issue 100).
    fn tools(&self) -> Vec<Arc<dyn Tool>>;
    /// The tools of `tools` it offers the model in `work` (issue 290), asked
    /// as a turn begins: those that may be called there. `Err` with why it
    /// offers none, in general terms - never the error, which may name hosts
    /// (issue 32). By default all of them. A call is checked anyway as it
    /// runs: what was offered may change while the turn goes on. Asked of a
    /// turn just begun, and - for what an agent would be offered (the
    /// agent's `tool_sets`) - of work that is no turn: what it decides by
    /// is the place and who acts, not the turn's state.
    async fn offered(&self, _situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
        Ok(self.tools())
    }
    /// Where the arguments of its calls go (issue 180): the classification
    /// its remote side is cleared for. By default none - they stay in the
    /// system; a provider that sends them out says where.
    fn destination(&self) -> Option<Classification> {
        None
    }
}

/// The tools a component made as it was built, offered wherever it is (issue 584): a provider that
/// decides nothing - its tool set's description, its tools, and where their arguments go, which is
/// nowhere outside unless set.
#[derive(Debug)]
pub struct FixedTools {
    /// What its tools are for (`ToolProvider::description`).
    pub description: String,
    pub tools: Vec<Arc<dyn Tool>>,
    /// Where the arguments of its tools' calls go (`ToolProvider::destination`); none unless set.
    pub destination: Option<Classification>,
}

impl FixedTools {
    /// The tools `tools`, whose set is for what `description` says.
    pub fn new(description: String, tools: Vec<Arc<dyn Tool>>) -> Self {
        Self { description, tools, destination: None }
    }
}

impl ToolProvider for FixedTools {
    fn description(&self) -> String {
        self.description.clone()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.clone()
    }

    fn destination(&self) -> Option<Classification> {
        self.destination.clone()
    }
}

/// The reader of the workspace of its session `situation` may use in its channel
/// (`Situation::reader`, issue 516): what only reads its files goes this way, a tool too, and what
/// the tools of a set on it are offered by (issue 290) - none where there is none it may use, also
/// where reading it failed.
///
/// # Errors
/// `NotUsableInChannel` where the work may use none.
pub async fn workspace_reader(
    situation: &Situation<'_>,
) -> WorkspaceResult<Arc<dyn WorkspaceReader>> {
    situation.reader::<dyn WorkspaceReader>().await.ok_or(WorkspaceError::NotUsableInChannel)
}

/// The writer of the workspace a tool of `turn` changes the files of and runs commands in
/// (`Turn::writer`, issue 516).
///
/// # Errors
/// `NotUsableInChannel` where the work may use none.
pub async fn workspace_writer(turn: &Turn<'_>) -> WorkspaceResult<Arc<dyn WorkspaceWriter>> {
    turn.writer::<dyn WorkspaceWriter>().await.ok_or(WorkspaceError::NotUsableInChannel)
}

/// Which calls of a provider's tools require human approval, as configured
/// in its `requires_approval`: `true` (all of them, the default), `false`
/// (none), or `"unless_read_only"` - all but those of the tools that only
/// read (issue 246), as the provider tells them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(try_from = "Value")]
pub enum ApprovalMode {
    #[default]
    Always,
    Never,
    UnlessReadOnly,
}

impl ApprovalMode {
    /// `Never`: the default of a component whose calls ask nobody unless configured, written as
    /// `#[serde(default = "ApprovalMode::never")]`.
    pub fn never() -> Self {
        ApprovalMode::Never
    }

    /// Whether calls of a tool require approval, which only reads if
    /// `read_only`.
    pub fn required(self, read_only: bool) -> bool {
        match self {
            ApprovalMode::Always => true,
            ApprovalMode::Never => false,
            ApprovalMode::UnlessReadOnly => !read_only,
        }
    }
}

impl TryFrom<Value> for ApprovalMode {
    type Error = &'static str;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        match value {
            Value::Bool(true) => Ok(ApprovalMode::Always),
            Value::Bool(false) => Ok(ApprovalMode::Never),
            Value::String(text) if text == "unless_read_only" => Ok(ApprovalMode::UnlessReadOnly),
            _ => Err("requires_approval must be true, false or \"unless_read_only\""),
        }
    }
}

/// What other calls are like `call`, as its `tool` says (issue 13); `None` where that is no rule a
/// person could keep (`ToolMatcher::check`, issue 400): a rule is offered only where it can be
/// added.
fn suggested(tool: &dyn Tool, call: &ToolCall) -> Option<ToolMatcher> {
    let matcher = tool.matcher(&call.arguments);
    matcher.check().is_ok().then_some(matcher)
}

/// Whether `call` names a tool `turn` was offered (issue 180): a tool of a
/// set withheld in the turn's channel, or of none, is not called by name.
fn offered(call: &ToolCall, turn: &Turn<'_>) -> bool {
    turn.situation().tools().any(|tool| tool.name == call.function_name)
}

/// Runs an agent's tool calls with the tools of its components' providers (`ToolProviders`), and
/// has the kernel decide what is the kernel's (issues 127, 133, 280, 516): only an agent calls
/// tools, and only what the kernel admits (`ActorRuntime::admit_tool_call`) - the policy
/// (`CallTool`), asked once before a call is put up for approval (`admit`, which also decides
/// whether a user is asked), and the rules of the places the agent works in (issue 13), the
/// system's, its session's and its channel's, as they stand: a rule that denies refuses a call as
/// the policy does, before anyone is asked and again when it is run (`ActorRuntime::rule_denying`),
/// and a rule that asks puts the call to a person for a decision of their own, whatever its tool
/// says. And the result the model is given is made here, the one place: what the tool gave, or what
/// went wrong and what to do next (issue 15), classified - as the tool classified it, else as the
/// tool is configured, else as the channel - and withheld if that may not flow into the channel
/// (`ActorRuntime::may_publish`), before the model sees it. A tool only ever sees permitted calls,
/// and never decides what the model is told. It is no component: how a call runs is its tool's
/// business (issue 280), and what is checked is never the choice of whoever may write a
/// personality.
#[derive(Debug)]
pub struct ToolExecutor {
    providers: ToolProviders,
    /// The agent's runtime, which decides what is the kernel's to decide of its calls (issue 516) -
    /// whether one may be called, the rules of its places, what may flow where -, through which a
    /// call's questions are put to the users of its channel, and what its tool gave its model is
    /// kept for the channel (issue 512).
    runtime: Arc<dyn ActorRuntime>,
}

impl ToolExecutor {
    /// An executor for the tools of `providers`, in the order of the configuration, for the agent
    /// of `runtime`: guarded by what `runtime` decides - the policy and the rules of the system
    /// (`AppConfig::approvals`), of the agent's session and of its channel (issues 13, 516) -,
    /// the questions of its calls put to the users of its channel through it (issues 371, 374),
    /// as what its tools give their model is kept (issue 512).
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if two providers have a tool of the
    /// same name (`ToolProviders::new`).
    pub(crate) fn new(
        providers: Vec<ComponentImpl<dyn ToolProvider>>,
        runtime: Arc<dyn ActorRuntime>,
    ) -> ComponentResult<Self> {
        Ok(Self { providers: ToolProviders::new(providers)?, runtime })
    }

    /// What `call` asks before it runs, as its `tool` says, checked and put to
    /// the users of the channel (issue 165) - the agent's owner and whoever
    /// caused the call as the context of `turn` names them (issues 255,
    /// 341). Every error is the call's: it cannot be asked.
    fn questions(
        &self,
        tool: &dyn Tool,
        call: &ToolCall,
        turn: &Turn<'_>,
    ) -> ToolResult<Option<Questions>> {
        let Some(questions) = tool.questions(&call.arguments)? else { return Ok(None) };
        questions.check().map_err(|e| ToolError::InvalidParameter(e.to_string()))?;
        let addressed = self
            .runtime
            .address_questions(turn.situation().initiator(), questions)
            .ok_or_else(|| ToolError::ExecutionFailed("the channel does not run".to_string()))?;
        addressed.map(Some).map_err(|e| ToolError::InvalidParameter(e.to_string()))
    }

    /// Runs `call` with the tool of its name as the tools are now (`ToolProviders::find`) if it may
    /// be run now, with the `answers` to the questions its tool asked, reading its turn through
    /// `turn`, and answers it either way - with what the call changes of its turn, where it is to
    /// be taken over (`admitted`), nothing otherwise (issue 667).
    /// A call of a tool that is gone since it was admitted never ran: it has no timing. Once
    /// `interrupted` ends - the turn is cancelled or stopped (issue 161), or a user interrupts
    /// this call alone (issue 276) - the call is no longer waited for:
    /// whatever the executor and its tool are doing is dropped, and the call
    /// is answered as interrupted, saying why, with when it started, so that
    /// it counts as having run. Dropping a tool does not undo what it did
    /// (issue 20).
    pub(crate) async fn execute(
        &self,
        call: &ToolCall,
        answers: Option<&Answers>,
        turn: &Turn<'_>,
        interrupted: impl Future<Output = Interruption>,
    ) -> (ToolCallResult, TurnChanges) {
        let unchanged = |result| (result, TurnChanges::default());
        if let Err(e) = self.check(call, turn).await {
            return unchanged(self.failed(call, e, turn));
        }
        let Some(tool) = self.providers.find(&call.function_name) else {
            let unknown = ToolError::UnknownTool(call.function_name.clone());
            return unchanged(self.failed(call, unknown, turn));
        };
        let started_at = Utc::now();
        // A tool that is done when it is interrupted has its result.
        let ran = tokio::select! {
            biased;
            outcome = tool.execute(&call.arguments, answers, turn) => Ok(outcome),
            interruption = interrupted => Err(interruption),
        };
        let finished_at = Utc::now();
        let outcome = match ran {
            Ok(outcome) => outcome,
            Err(interruption) => {
                let after = (finished_at - started_at).to_std().unwrap_or_default();
                info!(tool = %call.function_name, duration_ms = after.as_millis(), by_user = matches!(interruption, Interruption::ByUser(_)), "Tool interrupted");
                // A fixed text of the agents': as the turn (issue 168).
                let mut result = ToolCallResult::of(
                    call,
                    ToolResultStatus::Interrupted,
                    interruption.result(&turn.situation().texts(), after),
                    turn.situation().label(),
                );
                result.started_at = Some(started_at);
                result.finished_at = Some(finished_at);
                return unchanged(result);
            }
        };
        // Session, channel and agent are on the turn's span.
        debug!(tool = %call.function_name, duration_ms = (finished_at - started_at).num_milliseconds(), ok = outcome.is_ok(), "Tool ran");
        let (mut result, changes) = match outcome {
            Ok(output) => self.admitted(call, output, turn).await,
            Err(e) => {
                warn!("Tool call '{}' failed: {}", call.function_name, e);
                unchanged(self.failed(call, e, turn))
            }
        };
        result.started_at = Some(started_at);
        result.finished_at = Some(finished_at);
        (result, changes)
    }

    /// The result for `call`, which failed with `error`: what went wrong and
    /// what to do next, classified as the channel.
    fn failed(&self, call: &ToolCall, error: ToolError, turn: &Turn<'_>) -> ToolCallResult {
        let available: Vec<String> = turn.situation().tools().map(|t| t.name.clone()).collect();
        let (status, content) = error.to_result(&turn.situation().texts(), &available);
        ToolCallResult::of(call, status, content, turn.situation().classification())
    }

    /// The result for `call`, whose tool gave `output`: classified as the tool classified it, else
    /// as the tool is configured - as the turn began with its tools - else as the channel, and
    /// withheld - with what it showed (issue 282) - if that, or what it showed, may not flow into
    /// the channel (`ActorRuntime::may_publish`, in the agent's name: the result enters its context
    /// in the channel). The files it gave are kept as the result's (`keep`, issue 512) only where
    /// it is not withheld; what cannot be kept fails the call. What it read or wrote is kept on the
    /// result where the model is given the result (issue 538), and what it asks of the
    /// course (issue 668); what it changes of `turn` is returned beside it there, to be taken over
    /// (`TurnUnderWay::take_call`, issue 667) - none of it where it is withheld or fails.
    async fn admitted(
        &self,
        call: &ToolCall,
        output: ToolOutput,
        turn: &Turn<'_>,
    ) -> (ToolCallResult, TurnChanges) {
        let unchanged = |result| (result, TurnChanges::default());
        let channel = turn.situation().classification();
        let configured = turn
            .situation()
            .tools()
            .find(|t| t.name == call.function_name)
            .and_then(|t| t.classification.clone());
        let classification =
            output.classification.or(configured).unwrap_or_else(|| channel.clone());
        let initiator = turn.situation().initiator();
        let parts = iter::once(&classification)
            .chain(output.shown.iter().map(|shown| &shown.classification));
        if let Some(refused) =
            parts.into_iter().find(|part| !self.runtime.may_publish(initiator, part, &channel))
        {
            debug!(tool = %call.function_name, classification = %refused, "Withheld a result the channel does not admit");
            return unchanged(ToolCallResult::of(
                call,
                ToolResultStatus::Withheld,
                withheld_result(&turn.situation().texts(), refused),
                channel,
            ));
        }
        match successful_result(&turn.situation().texts(), output.value, call.visibility) {
            Ok(content) => match self.keep(output.files, &classification, turn).await {
                Ok(files) => {
                    let result = ToolCallResult {
                        files,
                        shown: output.shown,
                        knowledge: output.knowledge,
                        steering: output.steering,
                        ..ToolCallResult::of(call, ToolResultStatus::Ok, content, classification)
                    };
                    (result, output.changes)
                }
                Err(e) => {
                    warn!("What tool call '{}' gave was not kept: {}", call.function_name, e);
                    unchanged(self.failed(call, e, turn))
                }
            },
            // Not given without the mark that it is the agent's alone.
            Err(e) => {
                error!(tool = %call.function_name, "Withheld a result only its agent may see, which cannot be marked so: {e}");
                unchanged(ToolCallResult::of(
                    call,
                    ToolResultStatus::Withheld,
                    unsuccessful_result(ToolResultStatus::Withheld, Err(e)),
                    channel,
                ))
            }
        }
    }

    /// Keeps `files`, what the tool of a call in `turn` gave its model, as its result's (issue
    /// 512): in the agent's name, classified `classification` as the result
    /// (`ActorRuntime::create_content`) - images and texts alone, as their bytes say, as many as a
    /// message may carry attachments, all of them or none.
    ///
    /// # Errors
    /// `ExecutionFailed` for what could not be kept so, saying why.
    async fn keep(
        &self,
        files: Vec<ToolContent>,
        classification: &Classification,
        turn: &Turn<'_>,
    ) -> ToolResult<Vec<ContentRef>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let initiator = turn.situation().initiator();
        self.runtime
            .create_content(initiator, classification.clone(), files)
            .await
            .map_err(not_kept)
    }

    /// The state `call`, made by the model in `turn`, starts with, as it is admitted (issue 155): a
    /// call that cannot succeed is answered at once (`Finished`) rather than put to a user who
    /// could only approve it in vain - in the order `execute` would find out: first what the kernel
    /// decides of it (`ActorRuntime::admit_tool_call`, issue 516) - the policy (`CallTool`) and a
    /// rule of a place that denies it (issue 13; `execute` asks the rules again) -, then the call
    /// itself (issue 118) and the questions it asks (issue 165). Otherwise a user is asked
    /// (`WaitingApproval`) if a rule of a place asks for it - explicitly, for a decision of their
    /// own - or if its tool, as the turn began with it (issue 137), requires approval; the
    /// questions are asked once it is approved, or at once (`WaitingUser`), and a call that asks
    /// nothing is `Ready`. A call that comes so far is stamped with what its tool says it does
    /// (`ToolCall::description`, issue 586), which whoever decides on it is shown and its channel
    /// shows with it, and keeps what it reads and writes, as its tool says (`Tool::accesses`, issue
    /// 667); one answered before has neither.
    pub(crate) async fn admit(&self, call: &mut ToolCall, turn: &Turn<'_>) -> ToolCallState {
        let agent = turn.situation().agent_id();
        if !offered(call, turn) {
            info!(
                "Tool call '{}' by agent {} names a tool it was not offered",
                call.function_name, agent
            );
            let result =
                self.failed(call, ToolError::UnknownTool(call.function_name.clone()), turn);
            return ToolCallState::answered(call.clone(), result);
        }
        // The one question of the call's permission (issue 304, rule 4) is asked as it is admitted,
        // not again when it runs: the kernel's.
        let permit = self.runtime.admit_tool_call(turn.situation().initiator(), call).await;
        let forbidden = || {
            let result = ToolCallResult::of(
                call,
                ToolResultStatus::Forbidden,
                forbidden_result(&turn.situation().texts()),
                turn.situation().label(),
            );
            ToolCallState::answered(call.clone(), result)
        };
        match permit {
            CallPermit::Forbidden => {
                info!(
                    "Tool call '{}' by agent {} forbidden by the access policy",
                    call.function_name, agent
                );
                return forbidden();
            }
            CallPermit::Denied(rule_id) => {
                info!(rule = %rule_id, "Tool call '{}' by agent {} denied by a rule", call.function_name, agent);
                return forbidden();
            }
            CallPermit::Ask | CallPermit::Open => {}
        }
        // The tool as the tools are now: one offered may be gone since the turn began.
        let Some(tool) = self.providers.find(&call.function_name) else {
            info!(
                "Tool call '{}' by agent {} names a tool that is gone",
                call.function_name, agent
            );
            let result =
                self.failed(call, ToolError::UnknownTool(call.function_name.clone()), turn);
            return ToolCallState::answered(call.clone(), result);
        };
        call.description = match tool.describe(&call.arguments) {
            Ok(description) => description,
            Err(e @ ToolError::InvalidParameter(_)) => {
                info!("Tool call '{}' by agent {} cannot run: {}", call.function_name, agent, e);
                return ToolCallState::answered(call.clone(), self.failed(call, e, turn));
            }
            Err(e) => {
                warn!("Cannot describe tool call '{}': {}", call.function_name, e);
                None
            }
        };
        let questions = match self.questions(tool.as_ref(), call, turn) {
            Ok(questions) => questions,
            Err(e) => {
                info!(
                    "Tool call '{}' by agent {} cannot ask its questions: {}",
                    call.function_name, agent, e
                );
                return ToolCallState::answered(call.clone(), self.failed(call, e, turn));
            }
        };
        let explicit = permit == CallPermit::Ask;
        let asks = explicit
            || turn
                .situation()
                .tools()
                .any(|t| t.name == call.function_name && t.requires_approval);
        let admitted = match questions {
            _ if asks => {
                let suggested = suggested(tool.as_ref(), call);
                ToolCallState::pending(call.clone(), explicit, suggested, questions)
            }
            Some(questions) => ToolCallState::asking(call.clone(), questions),
            None => ToolCallState::approved(call.clone()),
        };
        admitted.touching(tool.accesses(&call.arguments))
    }

    /// The tool sets the agent is offered in `situation` (issues 180, 290): what
    /// each provider offers there, and a set whose destination the work's
    /// channel may not flow into (`ActorRuntime::may_publish`, in the name
    /// the work acts in) offered as unavailable, without its tools -
    /// its arguments would carry what the channel holds out of the system.
    pub async fn tool_sets(&self, situation: &Situation<'_>) -> Vec<ToolSet> {
        let initiator = situation.initiator();
        let channel = &situation.classification();
        let mut offered = Vec::new();
        for set in self.providers.tool_sets(situation).await {
            let withheld = match (&set.destination, &set.unavailable) {
                (Some(destination), None) => {
                    !self.runtime.may_publish(initiator, channel, destination)
                }
                _ => false,
            };
            if withheld {
                debug!(set = %set.name, %channel, "Withheld a tool set whose remote side is not cleared for the channel");
            }
            offered.push(if withheld { set.withheld() } else { set });
        }
        offered
    }

    /// Nothing if `call` may be run now: it was offered and no rule of a place denies it - one may
    /// have been set while the call waited. Whether the policy permits it was asked as it was
    /// admitted (`admit`), once (issue 304); that its caller is an agent, the runtime it acts
    /// through says, which the kernel makes for an agent alone (issue 516).
    async fn check(&self, call: &ToolCall, turn: &Turn<'_>) -> ToolResult<()> {
        if !offered(call, turn) {
            return Err(ToolError::UnknownTool(call.function_name.clone()));
        }
        // A rule that denies may have been set while the call waited.
        match self.runtime.rule_denying(call) {
            Some(rule_id) => Err(ToolError::PermissionDenied(format!("rule {rule_id}"))),
            None => Ok(()),
        }
    }
}

/// Registers the tool kinds with `registry`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    ask_user::register(registry)?;
    calculator::register(registry)?;
    echo::register(registry)?;
    sleep::register(registry)?;
    turn_end::register(registry)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::AgentsLibrary;
    use crate::testing::{self, agent_runtime};
    use crate::turn::TurnUnderWay;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::approval::{ApprovalRule, RuleDecision};
    use caelumora_domain::channel::Channel;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::config::{AppConfig, ApprovalsConfig};
    use caelumora_domain::content::testing::make_content_ref;
    use caelumora_domain::content::ContentId;
    use caelumora_domain::context::{ContextRef, FrameRef, KnowledgeSource};
    use caelumora_domain::course::Landing;
    use caelumora_domain::digest;
    use caelumora_domain::digest::Digest;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
    use caelumora_domain::tool::{Access, ToolCallStatus, ToolResultStatus};
    use caelumora_domain::turn::TurnState;
    use caelumora_domain::value::name::Name;
    use caelumora_domain::work::Work;
    use caelumora_kernel::controller::SessionController;
    use caelumora_kernel::kernel::ChannelRuntime;
    use caelumora_kernel::testing::{participant_runtime_in, TestKernel, World};
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_security::{
        AccessPolicy, ActionType, AllowAllPolicy, OwnershipPolicy, SecurityContext,
    };
    use serde_json::json;
    use std::fs;
    use std::future;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tokio::time;
    use tokio_util::bytes::Bytes;

    /// What `executor` answers `call` with in `turn`, what it changes of the turn taken over as the
    /// agent takes it over (`TurnUnderWay::take_call`).
    async fn executed(
        executor: &ToolExecutor,
        call: &ToolCall,
        answers: Option<&Answers>,
        turn: &mut TurnUnderWay<'_>,
        interrupted: impl Future<Output = Interruption>,
    ) -> ToolCallResult {
        let (result, changes) = executor.execute(call, answers, &turn.view(), interrupted).await;
        turn.take_call(&result, changes);
        result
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
    fn arguments_are_read_as_a_struct_and_what_does_not_fit_is_the_models_to_correct() {
        #[derive(Deserialize, Debug)]
        struct Note {
            text: String,
            #[serde(default)]
            channel: Option<String>,
        }
        #[derive(Deserialize, Debug)]
        struct Optional {
            #[serde(default)]
            channel: Option<String>,
        }

        let note: Note =
            arguments(&json!({ "text": "hello", "extra": 1 })).expect("unknown fields are ignored");
        assert_eq!((note.text.as_str(), note.channel), ("hello", None));
        let Optional { channel } =
            arguments(&Value::Null).expect("no arguments are an empty object");
        assert!(channel.is_none());

        let missing = arguments::<Note>(&json!({})).unwrap_err();
        assert!(
            matches!(&missing, ToolError::InvalidParameter(m) if m.contains("`text`")),
            "serde names what is missing: {missing}"
        );
        let wrong = arguments::<Note>(&json!({ "text": 5 })).unwrap_err();
        assert!(
            matches!(&wrong, ToolError::InvalidParameter(m) if m.contains("invalid type")),
            "{wrong}"
        );
        let id: u32 = id_argument(&json!({ "id": 3 })).unwrap();
        assert_eq!(id, 3);
        assert_eq!(text_argument(&json!({ "text": "  tea " })).unwrap(), "tea", "trimmed");
        assert!(
            matches!(text_argument(&json!({ "text": " " })), Err(ToolError::InvalidParameter(_))),
            "empty is no text"
        );
    }

    /// A tool that answers what `answer` makes of the turn.
    #[derive(Debug)]
    struct Answering {
        description: ToolDescription,
        answer: fn(&Turn<'_>) -> ToolOutput,
    }

    #[async_trait]
    impl Tool for Answering {
        fn description(&self) -> &ToolDescription {
            &self.description
        }
        async fn execute(
            &self,
            _params: &Value,
            _answers: Option<&Answers>,
            turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            Ok((self.answer)(turn))
        }
    }

    /// A tool that never ends.
    #[derive(Debug)]
    struct Hanging(ToolDescription);

    #[async_trait]
    impl Tool for Hanging {
        fn description(&self) -> &ToolDescription {
            &self.0
        }
        async fn execute(
            &self,
            _params: &Value,
            _answers: Option<&Answers>,
            _turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            future::pending().await
        }
    }

    /// A tool that says what a call of it does, by its arguments.
    #[derive(Debug)]
    struct Describing(ToolDescription);

    #[async_trait]
    impl Tool for Describing {
        fn description(&self) -> &ToolDescription {
            &self.0
        }
        async fn execute(
            &self,
            _params: &Value,
            _answers: Option<&Answers>,
            _turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            Ok(json!({ "done": true }).into())
        }
        fn describe(&self, params: &Value) -> ToolResult<Option<String>> {
            Ok(Some(format!("Do it with {params}")))
        }
    }

    fn hr() -> Classification {
        Classification::new(Confidentiality::Internal, [Compartment::new("hr")]).unwrap()
    }

    fn tool(
        name: &str,
        requires_approval: bool,
        classification: Option<Classification>,
    ) -> ToolDescription {
        ToolDescription {
            description: "desc".to_string(),
            requires_approval,
            classification,
            ..make_tool_description(name)
        }
    }

    /// `test_tool` does not classify its result; `hr_tool` classifies it as
    /// HR's; `configured_tool` does not classify, but is configured as HR's;
    /// `hanging_tool` never ends; `showing_tool` shows an attachment of the channel's,
    /// `showing_hr_tool` one of HR's (issue 282); `reading_tool` read the channel's history,
    /// `reading_hr_tool` read it too and classifies its result as HR's (issue 538); `changing_tool`
    /// stages, gives and puts aside (`changed`), `changing_hr_tool` too, classifying its result as
    /// HR's, and `changing_drawing_tool` too, giving its model an image (issue 667); `noting_tool`
    /// declares that its calls write notes (issue 667). Each asks for approval if
    /// `requires_approval`.
    fn mock_tools(requires_approval: bool) -> FixedTools {
        let answering = |name: &str, classification, answer| -> Arc<dyn Tool> {
            Arc::new(Answering {
                description: tool(name, requires_approval, classification),
                answer,
            })
        };
        fn shown(classification: Classification) -> ToolOutput {
            ToolOutput {
                shown: vec![ContentRef { classification, ..make_content_ref("a.png", b"a") }],
                ..json!({"shown": true}).into()
            }
        }
        FixedTools::new(
            "mock tools".to_string(),
            vec![
                answering("test_tool", None, |_| json!({"result": "ok"}).into()),
                answering("hr_tool", None, |_| ToolOutput::classified(json!({"salary": 1}), hr())),
                answering("configured_tool", Some(hr()), |_| json!({"salary": 2}).into()),
                Arc::new(Hanging(tool("hanging_tool", requires_approval, None))),
                Arc::new(Describing(tool("describing_tool", requires_approval, None))),
                answering("showing_tool", None, |_| shown(Classification::CHANNEL_DEFAULT)),
                answering("showing_hr_tool", None, |_| shown(hr())),
                answering("reading_tool", None, |turn| ToolOutput {
                    knowledge: vec![history_read(turn, None)],
                    ..json!({"read": true}).into()
                }),
                answering("reading_hr_tool", None, |turn| ToolOutput {
                    knowledge: vec![history_read(turn, Some(digest::prompt("hr")))],
                    ..ToolOutput::classified(json!({"read": true}), hr())
                }),
                answering("changing_tool", None, |_| changed(json!({"changed": true}).into())),
                answering("changing_hr_tool", None, |_| {
                    changed(ToolOutput::classified(json!({"changed": true}), hr()))
                }),
                answering("changing_drawing_tool", None, |_| {
                    let file = ToolContent { name: "a.png".to_string(), bytes: Bytes::from(PNG) };
                    changed(ToolOutput { files: vec![file], ..json!({"changed": true}).into() })
                }),
                Arc::new(Answering {
                    description: ToolDescription {
                        accesses: notes_written(),
                        ..tool("noting_tool", requires_approval, None)
                    },
                    answer: |_| json!({"noted": true}).into(),
                }),
            ],
        )
    }

    /// That the work of `turn` read its channel's history as of `digest`.
    fn history_read(turn: &Turn<'_>, digest: Option<Digest>) -> KnowledgeRef {
        KnowledgeRef {
            channel: turn.situation().channel_id(),
            session: turn.situation().session_id(),
            source: KnowledgeSource::History { digest, from: None },
            classification: None,
            private: false,
        }
    }

    #[derive(Debug)]
    struct DenyAllPolicy;

    #[async_trait]
    impl AccessPolicy for DenyAllPolicy {
        async fn check(&self, _context: &SecurityContext, _action: ActionType<'_>) -> bool {
            false
        }
    }

    fn call(name: &str) -> ToolCall {
        ToolCall { arguments: json!({}), ..make_tool_call(name) }
    }

    fn parse(result: &str) -> Value {
        serde_json::from_str(result).expect("an unsuccessful result is a JSON object")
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
            let json = parse(&result);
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

    #[test]
    fn denial_and_timeout_are_distinguishable() {
        assert_eq!(parse(&denied_result(&testing::prompts()))["status"], "denied");
        assert_eq!(parse(&timed_out_result(&testing::prompts()))["status"], "timed_out");
        assert!(denied_result(&testing::prompts()).contains("Do not repeat it"));
        assert!(timed_out_result(&testing::prompts()).contains("ask the user whether to try again"));
    }

    async fn executor(access_policy: Arc<dyn AccessPolicy>) -> ToolExecutor {
        guarded(access_policy, true, Places::default()).await
    }

    /// The rules of the places an agent works in (issue 13).
    #[derive(Default)]
    struct Places {
        system: Vec<ApprovalRule>,
        session: Vec<ApprovalRule>,
        channel: Vec<ApprovalRule>,
    }

    /// The mock tools - each requiring approval if `requires_approval` -
    /// guarded by `access_policy` and the rules of `places`; the controller of
    /// the session is returned, for its rules to be changed.
    async fn guarded_in(
        access_policy: Arc<dyn AccessPolicy>,
        requires_approval: bool,
        places: Places,
    ) -> (ToolExecutor, Arc<SessionController>) {
        guarding(access_policy, vec![("tools", Arc::new(mock_tools(requires_approval)))], places)
            .await
    }

    /// The tools of `providers`, by their component ids, guarded by
    /// `access_policy` and the rules of `places`.
    async fn guarding(
        access_policy: Arc<dyn AccessPolicy>,
        providers: Vec<(&str, Arc<dyn ToolProvider>)>,
        places: Places,
    ) -> (ToolExecutor, Arc<SessionController>) {
        let agent = ActorId::Agent(AgentId::new());
        guarding_under(
            access_policy,
            Arc::new(ConfidentialityRules::default()),
            providers,
            places,
            agent,
        )
        .await
    }

    /// As `guarding`, the flow decided by `confidentiality` (issue 304): for
    /// the actor `actor` - an agent, as tools are called -, whose runtime
    /// holds the policies, the system's rules and the session of the test
    /// (issue 371).
    async fn guarding_under(
        access_policy: Arc<dyn AccessPolicy>,
        confidentiality: Arc<dyn ConfidentialityPolicy>,
        providers: Vec<(&str, Arc<dyn ToolProvider>)>,
        places: Places,
        actor: ActorId,
    ) -> (ToolExecutor, Arc<SessionController>) {
        let providers = providers
            .into_iter()
            .map(|(id, facet)| ComponentImpl {
                id: id.to_string(),
                fail_policy: Default::default(),
                facet,
            })
            .collect();
        let config =
            AppConfig { approvals: ApprovalsConfig { rules: places.system }, ..Default::default() };
        let session = Session { approval_rules: places.session, ..bare_session(SessionId::new()) };
        let mut channel = Channel::build(
            ChannelId::new(),
            session.id,
            ActorId::None,
            Name::new("main").unwrap(),
            Default::default(),
            Classification::CHANNEL_DEFAULT,
            None,
        );
        channel.approval_rules = places.channel;
        let kernel = TestKernel {
            access_policy,
            confidentiality,
            config,
            libraries: vec![&AgentsLibrary],
            ..Default::default()
        }
        .build();
        // Stored too, so that a test can change its rules through its controller: the document
        // alone, of a session that does not run - the channel runs outside one. A policy that
        // refuses everything refuses storing it as well; its tests change no rule.
        let mut stored = session.clone();
        let sessions = &kernel.entity_stores().sessions;
        let _ = sessions.create(&SecurityContext::system(), &mut stored).await;
        let channel = ChannelRuntime::outside_a_session(kernel, stored, channel);
        let session = channel.session_controller_of();
        let executor =
            ToolExecutor::new(providers, agent_runtime(channel.new_participant_runtime(actor)));
        (executor.unwrap(), session)
    }

    async fn guarded(
        access_policy: Arc<dyn AccessPolicy>,
        requires_approval: bool,
        places: Places,
    ) -> ToolExecutor {
        guarded_in(access_policy, requires_approval, places).await.0
    }

    fn rule(tool: &str, decision: RuleDecision) -> ApprovalRule {
        ApprovalRule::new(
            ToolMatcher { tool: tool.to_string(), arguments: Default::default() },
            decision,
            Default::default(),
            None,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_rule_of_a_place_denies_a_call_or_asks_for_it_explicitly() {
        let access_policy: Arc<dyn AccessPolicy> = Arc::new(AllowAllPolicy::new());
        let admitted = |executor: ToolExecutor| async move {
            let mut agent_channel_state = agent_turn(&executor).await;
            let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
            executor.admit(&mut call("test_tool"), &turn.view()).await
        };

        let denied = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places {
                    system: vec![rule("test_tool", RuleDecision::Deny)],
                    ..Default::default()
                },
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                denied,
                ToolCallState { status: ToolCallStatus::Finished(ref r), .. }
                    if r.status == ToolResultStatus::Forbidden
                        && r.content == forbidden_result(&testing::prompts())
            ),
            "the system's, as the policy refuses: {denied:?}"
        );
        let asked = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places {
                    channel: vec![rule("test_tool", RuleDecision::Ask)],
                    ..Default::default()
                },
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                asked,
                ToolCallState {
                    status: ToolCallStatus::WaitingApproval { explicit: true, .. },
                    ..
                }
            ),
            "the channel's, of a tool that would not ask: {asked:?}"
        );
        let both = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places {
                    session: vec![rule("*", RuleDecision::Ask)],
                    channel: vec![rule("test_tool", RuleDecision::Deny)],
                    ..Default::default()
                },
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                both,
                ToolCallState { status: ToolCallStatus::Finished(ref r), .. }
                    if r.status == ToolResultStatus::Forbidden
            ),
            "the strongest of all places: {both:?}"
        );
        let other = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places { session: vec![rule("hr_tool", RuleDecision::Deny)], ..Default::default() },
            )
            .await,
        )
        .await;
        assert!(
            matches!(other, ToolCallState { status: ToolCallStatus::Ready { .. }, .. }),
            "a rule about another tool: {other:?}"
        );
        let default = admitted(guarded(access_policy, true, Places::default()).await).await;
        assert!(
            matches!(
                default,
                ToolCallState {
                    status: ToolCallStatus::WaitingApproval { explicit: false, .. },
                    ..
                }
            ),
            "the tool's own default is no rule: {default:?}"
        );
    }

    #[tokio::test]
    async fn a_rule_that_denies_set_while_a_call_waits_refuses_it_when_run() {
        let (executor, session) =
            guarded_in(Arc::new(AllowAllPolicy::new()), true, Places::default()).await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        assert!(matches!(
            executor.admit(&mut call("test_tool"), &turn.view()).await,
            ToolCallState { status: ToolCallStatus::WaitingApproval { .. }, .. }
        ));

        // Set through its controller, as the running session's are.
        let denying = vec![rule("test_tool", RuleDecision::Deny)];
        let system = SecurityContext::system();
        session.set_approval_rules(&system, denying).await.expect("the rules are changed");
        let result =
            executed(&executor, &call("test_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(result.status, ToolResultStatus::Forbidden, "as it stands when run");
        assert!(result.started_at.is_none(), "it never ran");
    }

    /// Issue 304, rule 4: the call's permission is asked once, as the call
    /// is admitted - before anyone is asked to approve it -, not again when
    /// it runs.
    #[tokio::test]
    async fn the_policy_is_checked_once_as_the_call_is_admitted() {
        let executor = executor(Arc::new(DenyAllPolicy)).await;

        let agent_id = AgentId::new();
        let mut agent_channel_state = offered(&executor, Work { ..Default::default() }).await;
        let mut context = TurnUnderWay::under_way(agent_id, &mut agent_channel_state);

        let admitted = executor.admit(&mut call("test_tool"), &context.view()).await;
        assert!(
            matches!(
                admitted,
                ToolCallState { status: ToolCallStatus::Finished(ref r), .. }
                    if r.status == ToolResultStatus::Forbidden
                        && r.content == forbidden_result(&testing::prompts())
            ),
            "refused before anyone is asked: {admitted:?}"
        );
        let result =
            executed(&executor, &call("test_tool"), None, &mut context, future::pending()).await;
        assert_eq!(
            result.status,
            ToolResultStatus::Ok,
            "running asks the policy nothing more: only an admitted call is run"
        );
    }

    /// A rule is offered only where one can be kept (issue 400): of a call
    /// with a value too long even to be compared by equality, none.
    #[tokio::test]
    async fn a_call_is_offered_a_rule_only_where_one_can_be_kept() {
        use caelumora_domain::approval::{ArgumentMatcher, MAX_EQUALS_CHARS, MAX_PATTERN_CHARS};

        let asking = executor(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel_state = agent_turn(&asking).await;
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let with =
            |text: String| ToolCall { arguments: json!({ "text": text }), ..call("test_tool") };
        let suggested = |admitted| match admitted {
            ToolCallState { status: ToolCallStatus::WaitingApproval { suggested, .. }, .. } => {
                suggested
            }
            other => panic!("its tool requires approval, got {other:?}"),
        };
        let long = suggested(
            asking.admit(&mut with("x".repeat(MAX_PATTERN_CHARS + 1)), &turn.view()).await,
        )
        .expect("a rule by equality");
        assert!(matches!(long.arguments["text"], ArgumentMatcher::Equals { .. }), "{long:?}");
        assert!(
            suggested(
                asking.admit(&mut with("x".repeat(MAX_EQUALS_CHARS + 1)), &turn.view()).await
            )
            .is_none(),
            "no rule that cannot be kept"
        );
    }

    #[tokio::test]
    async fn a_call_is_asked_for_run_or_answered_at_once_as_it_can_succeed() {
        let asking = executor(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel_state = agent_turn(&asking).await;
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let mut asked = call("test_tool");
        assert!(
            matches!(
                asking.admit(&mut asked, &turn.view()).await,
                ToolCallState {
                    status: ToolCallStatus::WaitingApproval { explicit: false, .. },
                    ..
                }
            ),
            "its tool requires approval"
        );
        assert_eq!(asked.description, None, "its tool says nothing of it beyond its arguments");
        let mut described = ToolCall { arguments: json!({ "x": 1 }), ..call("describing_tool") };
        asking.admit(&mut described, &turn.view()).await;
        assert_eq!(
            described.description.as_deref(),
            Some(r#"Do it with {"x":1}"#),
            "stamped with what its tool says it does"
        );
        match asking.admit(&mut call("does_not_exist"), &turn.view()).await {
            ToolCallState { status: ToolCallStatus::Finished(result), .. } => {
                assert_eq!(result.status, ToolResultStatus::UnknownTool);
                assert!(
                    result.content.contains("Available tools: test_tool"),
                    "the tools the turn began with: {}",
                    result.content
                );
            }
            other => panic!("an unknown tool is answered at once, got {other:?}"),
        }

        let refusing = executor(Arc::new(DenyAllPolicy)).await;
        let mut agent_channel_state = agent_turn(&refusing).await;
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        assert!(
            matches!(
                refusing.admit(&mut call("test_tool"), &turn.view()).await,
                ToolCallState { status: ToolCallStatus::Finished(r), .. }
                    if r.status == ToolResultStatus::Forbidden
            ),
            "first the policy"
        );

        let running = guarded(Arc::new(AllowAllPolicy::new()), false, Places::default()).await;
        let mut agent_channel_state = agent_turn(&running).await;
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let admitted = running.admit(&mut call("test_tool"), &turn.view()).await;
        assert!(
            matches!(admitted.status, ToolCallStatus::Ready { answers: None }),
            "no approval needed: to be run"
        );
    }

    /// What `noting_tool`'s calls touch: they write notes.
    fn notes_written() -> Accesses {
        Accesses::Declared(vec![Access::write("notes://**")])
    }

    /// Issue 667: a call keeps what its tool says it reads and writes, as it is admitted - nothing
    /// known of a tool that says nothing.
    #[tokio::test]
    async fn a_call_keeps_what_its_tool_says_it_touches_as_it_is_admitted() {
        let running = guarded(Arc::new(AllowAllPolicy::new()), false, Places::default()).await;
        let mut agent_channel_state = agent_turn(&running).await;
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let noting = running.admit(&mut call("noting_tool"), &turn.view()).await;
        assert_eq!(noting.accesses, notes_written(), "as the tool declares");
        let silent = running.admit(&mut call("test_tool"), &turn.view()).await;
        assert_eq!(silent.accesses, Accesses::Unknown, "nothing known");
    }

    /// A tool whose arguments go to a remote side cleared for `destination` (issue 180).
    fn outward(destination: Classification) -> FixedTools {
        let send_out = Answering {
            description: tool("send_out", false, None),
            answer: |_| json!({ "sent": true }).into(),
        };
        FixedTools {
            destination: Some(destination),
            ..FixedTools::new("sends out".to_string(), vec![Arc::new(send_out)])
        }
    }

    #[tokio::test]
    async fn a_set_whose_remote_side_the_channel_may_not_flow_to_is_withheld_and_its_tools_not_called(
    ) {
        use caelumora_domain::confidentiality::Confidentiality;
        let access_policy: Arc<dyn AccessPolicy> = Arc::new(OwnershipPolicy::new());
        let outward: Arc<dyn ToolProvider> =
            Arc::new(outward(Classification::general(Confidentiality::Internal)));
        let local: Arc<dyn ToolProvider> = Arc::new(mock_tools(false));
        let (executor, _) = guarding(
            access_policy,
            vec![("outward", outward), ("local", local)],
            Places::default(),
        )
        .await;

        let internal = sets_offered(
            &executor,
            Work {
                classification: Classification::general(Confidentiality::Internal),
                ..Default::default()
            },
        )
        .await;
        assert!(
            internal.iter().all(|set| set.unavailable.is_none() && !set.tools.is_empty()),
            "offered where the channel flows to it: {internal:?}"
        );
        assert_eq!(
            internal[0].destination,
            Some(Classification::general(Confidentiality::Internal)),
            "and says where"
        );

        let confidential = sets_offered(
            &executor,
            Work {
                classification: Classification::general(Confidentiality::Confidential),
                ..Default::default()
            },
        )
        .await;
        let (outward, local) = (&confidential[0], &confidential[1]);
        assert!(
            outward.tools.is_empty()
                && outward
                    .unavailable
                    .as_deref()
                    .is_some_and(|why| why.contains("not cleared for this channel")),
            "withheld above it: {outward:?}"
        );
        assert!(
            local.unavailable.is_none() && !local.tools.is_empty(),
            "a set that sends nothing out is offered"
        );

        let mut agent_channel_state = offering(
            Work {
                classification: Classification::general(Confidentiality::Confidential),
                ..Default::default()
            },
            confidential,
        );
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let admitted = executor.admit(&mut call("send_out"), &turn.view()).await;
        assert!(
            matches!(
                &admitted,
                ToolCallState { status: ToolCallStatus::Finished(r), .. }
                    if r.status == ToolResultStatus::UnknownTool
            ),
            "not called by its name: {admitted:?}"
        );
        let result =
            executed(&executor, &call("send_out"), None, &mut turn, future::pending()).await;
        assert_eq!(result.status, ToolResultStatus::UnknownTool, "nor run, approved or not");
        assert!(result.started_at.is_none());
    }

    #[test]
    fn approval_is_configured_for_all_none_or_all_but_what_only_reads() {
        let configured = |value: Value| serde_json::from_value::<ApprovalMode>(value);
        assert_eq!(configured(json!(true)).unwrap(), ApprovalMode::Always);
        assert_eq!(configured(json!(false)).unwrap(), ApprovalMode::Never);
        assert_eq!(configured(json!("unless_read_only")).unwrap(), ApprovalMode::UnlessReadOnly);
        assert!(configured(json!("hints")).is_err());
        for (approval, asks) in [
            (ApprovalMode::Always, [true, true]),
            (ApprovalMode::Never, [false, false]),
            (ApprovalMode::UnlessReadOnly, [false, true]),
        ] {
            assert_eq!(
                [true, false].map(|read_only| approval.required(read_only)),
                asks,
                "{approval:?}: reading, writing"
            );
        }
    }

    /// A turn of an agent in a general internal channel, with the tools of
    /// `executor` as it began with them.
    async fn agent_turn(executor: &ToolExecutor) -> AgentChannelState {
        offered(executor, Work { ..Default::default() }).await
    }

    /// The tool sets `executor` offers in a turn done as `work` says.
    async fn sets_offered(executor: &ToolExecutor, work: Work) -> Vec<ToolSet> {
        let mut state = offering(work, Vec::new());
        let turn = TurnUnderWay::under_way(AgentId::new(), &mut state);
        executor.tool_sets(&turn.situation()).await
    }

    /// A turn under way, done as `work` says, offered what `executor`
    /// offers in it.
    async fn offered(executor: &ToolExecutor, work: Work) -> AgentChannelState {
        let tool_sets = sets_offered(executor, work.clone()).await;
        offering(work, tool_sets)
    }

    /// A turn under way, done as `work` says, offered `tool_sets` as it
    /// began with them.
    fn offering(work: Work, tool_sets: Vec<ToolSet>) -> AgentChannelState {
        let mut state = AgentChannelState::default();
        let tools = state.keep_offer(tool_sets);
        state.thread_mut(ThreadId::default()).turn = Some(TurnState {
            work: Work {
                context: ContextRef {
                    frame: FrameRef { tools, ..work.context.frame },
                    ..work.context
                },
                ..work
            },
            ..Default::default()
        });
        state
    }

    /// An executor whose flow knows the compartment "hr", and which lets
    /// every action (issue 304: the flow is the policy's apart).
    async fn with_hr() -> ToolExecutor {
        use caelumora_domain::confidentiality::{Compartment, Compartments};
        use caelumora_security::confidentiality::ConfidentialityRules;
        let compartments = Compartments::new([(Compartment::new("hr"), vec![])]).unwrap();
        let tools: Arc<dyn ToolProvider> = Arc::new(mock_tools(true));
        guarding_under(
            Arc::new(AllowAllPolicy::new()),
            Arc::new(ConfidentialityRules::new(compartments)),
            vec![("tools", tools)],
            Places::default(),
            ActorId::Agent(AgentId::new()),
        )
        .await
        .0
    }

    #[tokio::test]
    async fn a_call_runs_is_timed_and_classified_as_the_channel_unless_it_says_otherwise() {
        let executor = with_hr().await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);

        let result =
            executed(&executor, &call("test_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(result.status, ToolResultStatus::Ok);
        assert_eq!(result.content, "{\"result\":\"ok\"}");
        assert_eq!(result.classification, Classification::CHANNEL_DEFAULT, "the channel's");
        let started_at = result.started_at.expect("a call that ran has its start");
        let finished_at = result.finished_at.expect("and its end");
        assert!(finished_at >= started_at);
        assert!(
            serde_json::to_string(&result).unwrap().contains("\"started_at\""),
            "and it is stored with the history"
        );

        let unknown =
            executed(&executor, &call("does_not_exist"), None, &mut turn, future::pending()).await;
        assert_eq!(unknown.status, ToolResultStatus::UnknownTool);
        assert!(unknown.content.contains("Available tools: test_tool"), "{}", unknown.content);
        assert_eq!(
            (unknown.id.as_deref(), unknown.tool_name.as_str()),
            (Some("call_1"), "does_not_exist"),
            "the result is the call's"
        );
        assert!(unknown.started_at.is_none(), "it never ran");
    }

    /// A provider whose one tool, `vanishing_tool`, is gone once `gone` is set: as an MCP server's
    /// tools may be (issue 126).
    #[derive(Debug, Default)]
    struct Vanishing {
        gone: AtomicBool,
    }

    impl ToolProvider for Vanishing {
        fn description(&self) -> String {
            "vanishing tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            if self.gone.load(Ordering::SeqCst) {
                return Vec::new();
            }
            vec![Arc::new(Answering {
                description: tool("vanishing_tool", false, None),
                answer: |_| json!({"result": "ok"}).into(),
            })]
        }
    }

    /// Issue 584: a tool is found as the tools are now, when a call is admitted and again when it
    /// runs - one offered as the turn began that is gone since is answered as unknown, and never
    /// ran.
    #[tokio::test]
    async fn a_call_of_a_tool_gone_since_the_turn_began_is_answered_as_unknown() {
        let vanishing = Arc::new(Vanishing::default());
        let provider = Arc::clone(&vanishing) as Arc<dyn ToolProvider>;
        let (executor, _) = guarding(
            Arc::new(AllowAllPolicy::new()),
            vec![("vanishing", provider)],
            Places::default(),
        )
        .await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        assert!(
            matches!(
                executor.admit(&mut call("vanishing_tool"), &turn.view()).await,
                ToolCallState { status: ToolCallStatus::Ready { .. }, .. }
            ),
            "admitted while it is there"
        );

        vanishing.gone.store(true, Ordering::SeqCst);
        let admitted = executor.admit(&mut call("vanishing_tool"), &turn.view()).await;
        assert!(
            matches!(
                &admitted,
                ToolCallState { status: ToolCallStatus::Finished(r), .. }
                    if r.status == ToolResultStatus::UnknownTool
            ),
            "{admitted:?}"
        );
        let ran =
            executed(&executor, &call("vanishing_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(ran.status, ToolResultStatus::UnknownTool);
        assert!(ran.started_at.is_none(), "it never ran");
    }

    #[tokio::test]
    async fn a_call_still_running_when_its_turn_ends_is_interrupted_and_counts_as_run() {
        let executor = executor(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let ending = async {
            time::sleep(Duration::from_millis(20)).await;
            Interruption::TurnEnded
        };

        let result = executed(&executor, &call("hanging_tool"), None, &mut turn, ending).await;
        assert_eq!(
            result.status,
            ToolResultStatus::Interrupted,
            "not waited for once the turn ends"
        );
        assert_eq!(result.content, interrupted_result(&testing::prompts()));
        let started_at = result.started_at.expect("it ran");
        let finished_at = result.finished_at.expect("until it was interrupted");
        assert!(finished_at >= started_at);

        let done = executed(
            &executor,
            &call("test_tool"),
            None,
            &mut turn,
            future::ready(Interruption::TurnEnded),
        )
        .await;
        assert_eq!(done.status, ToolResultStatus::Ok, "a tool that is done has its result");
    }

    #[tokio::test]
    async fn a_call_a_user_interrupts_tells_the_model_who_did_and_that_the_turn_goes_on() {
        let executor = executor(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let interrupting = async {
            time::sleep(Duration::from_millis(20)).await;
            Interruption::ByUser("alice".to_string())
        };

        let result =
            executed(&executor, &call("hanging_tool"), None, &mut turn, interrupting).await;
        assert_eq!(result.status, ToolResultStatus::Interrupted);
        let told: Value = serde_json::from_str(&result.content).expect("a status and a message");
        let message = told["message"].as_str().expect("a message");
        assert!(message.starts_with("alice interrupted this tool call after "), "who: {message}");
        assert!(message.contains("your turn goes on"), "that the turn goes on: {message}");
        assert!(result.started_at.is_some() && result.finished_at.is_some(), "it ran");
    }

    #[tokio::test]
    async fn a_result_that_may_not_flow_into_the_channel_never_reaches_the_model() {
        let executor = with_hr().await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);

        for name in ["hr_tool", "configured_tool"] {
            let result = executed(&executor, &call(name), None, &mut turn, future::pending()).await;
            assert_eq!(
                result.status,
                ToolResultStatus::Withheld,
                "{name}: HR's, and the channel is general"
            );
            assert!(!result.content.contains("salary"), "{name}: {}", result.content);
            assert!(
                result.content.contains("internal {hr}"),
                "the model is told why: {}",
                result.content
            );
            assert_eq!(
                result.classification,
                Classification::CHANNEL_DEFAULT,
                "what the model is told is the channel's"
            );
            assert!(result.started_at.is_some(), "it ran");
        }
    }

    /// Issue 282: what a result showed goes with it to the model, and is withheld with it where it
    /// may not flow into the channel.
    #[tokio::test]
    async fn what_a_result_showed_goes_with_it_where_the_channel_admits_it() {
        let executor = with_hr().await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);

        let shown =
            executed(&executor, &call("showing_tool"), None, &mut turn, future::pending()).await;
        assert_eq!((shown.status, shown.shown.len()), (ToolResultStatus::Ok, 1), "into the result");
        let withheld =
            executed(&executor, &call("showing_hr_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(withheld.status, ToolResultStatus::Withheld, "HR's, and the channel is general");
        assert!(withheld.shown.is_empty(), "withheld with the result");
        assert!(
            withheld.content.contains("internal {hr}"),
            "the model is told why: {}",
            withheld.content
        );
    }

    /// Issue 538: what a tool read is recorded with the turn and kept on its result where the model
    /// is given the result; withheld, neither.
    #[tokio::test]
    async fn what_a_tool_read_goes_with_its_result_where_the_model_is_given_it() {
        let executor = with_hr().await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let history = KnowledgeSource::History { digest: None, from: None };

        let withheld =
            executed(&executor, &call("reading_hr_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(withheld.status, ToolResultStatus::Withheld);
        assert!(withheld.knowledge.is_empty(), "nothing on the result");
        let read =
            executed(&executor, &call("reading_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(read.status, ToolResultStatus::Ok, "{}", read.content);
        let kept: Vec<_> = read.knowledge.iter().map(|k| k.source.clone()).collect();
        assert_eq!(kept, vec![history.clone()], "on the result, for the transcript");

        drop(turn);
        let recorded =
            &agent_channel_state.turn(ThreadId::default()).unwrap().work.context.frame.knowledge;
        assert!(
            matches!(recorded.as_slice(), [k] if k.source == history),
            "and with the turn, but what was withheld: {recorded:?}"
        );
    }

    /// A change a tool stages in the tests.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Noted(String);

    impl StagedChange for Noted {
        const KIND: &'static str = "test_noted";
    }

    /// `output` with what a tool changes of its turn: a change staged, a message given, an
    /// attachment put aside - and asking the turn's course to end the turn.
    fn changed(output: ToolOutput) -> ToolOutput {
        let given =
            Message { content: Some("given".to_string()), ..make_message(MessageId::new()) };
        let output = output.stage(&Noted("noted".to_string())).expect("can be kept");
        let output = output.give(given, None).put_aside(make_content_ref("a.png", b"a"));
        output.steer(Steering::End { then: Landing::Awake })
    }

    /// Issue 667: what a call changes of its turn - what it stages, what it gives to read, what it
    /// puts aside for the answer - is taken over where the model is given its result, and not
    /// where it is withheld, or where what it gave its model cannot be kept; and what it asks of
    /// the course goes with its result there alone (issue 668).
    #[tokio::test]
    async fn what_a_call_changes_of_its_turn_is_taken_over_only_where_its_result_is_given() {
        let executor = with_hr().await;
        let mut agent_channel_state = agent_turn(&executor).await;
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);

        let withheld =
            executed(&executor, &call("changing_hr_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!(withheld.status, ToolResultStatus::Withheld);
        let drawing = call("changing_drawing_tool");
        let not_kept = executed(&executor, &drawing, None, &mut turn, future::pending()).await;
        assert_eq!(not_kept.status, ToolResultStatus::Failed, "no channel keeps the image");
        assert!(withheld.steering.is_none() && not_kept.steering.is_none(), "asking nothing");
        let changed =
            executed(&executor, &call("changing_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(changed.status, ToolResultStatus::Ok, "{}", changed.content);
        assert!(
            matches!(changed.steering, Some(Steering::End { then: Landing::Awake })),
            "asking the course with its result"
        );

        drop(turn);
        let state = agent_channel_state.turn(ThreadId::default()).unwrap();
        assert_eq!(state.staged.of::<Noted>().unwrap(), [Noted("noted".to_string())], "once");
        assert_eq!(state.attachments.len(), 1, "put aside once");
        let given = agent_channel_state.transcript.messages(ThreadId::default());
        let given: Vec<_> = given.iter().filter_map(|m| m.content.as_deref()).collect();
        assert_eq!(given, ["given"], "given once");
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe rest";

    /// Tools that give their model a file (issue 512): `draw` an image, `draw_secret` one whose
    /// result is classified above every channel, `write` a text.
    fn drawing() -> FixedTools {
        let drawn = |name: &str, answer| -> Arc<dyn Tool> {
            Arc::new(Answering { description: tool(name, false, None), answer })
        };
        fn files(file: &str, content: &'static [u8]) -> Vec<ToolContent> {
            vec![ToolContent { name: file.to_string(), bytes: Bytes::from(content) }]
        }
        FixedTools::new(
            "draws".to_string(),
            vec![
                drawn("draw", |_| ToolOutput {
                    files: files("drawn.png", PNG),
                    ..json!({ "drawn": true }).into()
                }),
                drawn("draw_secret", |_| ToolOutput {
                    files: files("drawn.png", PNG),
                    ..ToolOutput::classified(
                        json!({ "drawn": true }),
                        Classification::general(Confidentiality::StrictlyConfidential),
                    )
                }),
                drawn("write", |_| ToolOutput {
                    files: files("notes.pdf", b"%PDF-1.7"),
                    ..json!({ "drawn": true }).into()
                }),
            ],
        )
    }

    /// Issue 512: what a tool gave its model is kept as the result's - in the agent's name, in the
    /// channel's key space, classified as the result - where the result goes to the model, whatever
    /// it gave; nothing is kept otherwise.
    #[tokio::test]
    async fn what_a_tool_gave_is_kept_as_the_results_where_it_may_be_given() {
        let world = testing::world().await;
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let session = world.shared_session(&[helper], &[]).await;
        let main = &session.channels()[0];
        let drawing = ComponentImpl {
            id: "drawing".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(drawing()) as Arc<dyn ToolProvider>,
        };
        let runtime = agent_runtime(participant_runtime_in(main, ActorId::Agent(helper)));
        let executor = ToolExecutor::new(vec![drawing], runtime).unwrap();
        let mut state = AgentChannelState::default();
        let tool_sets = {
            let turn = testing::turn(&session, helper, world.alice, &mut state);
            executor.tool_sets(&turn.situation()).await
        };
        let tools = state.keep_offer(tool_sets);
        let line = ThreadId::line(session.channels()[0].id());
        state.thread_mut(line).turn.as_mut().unwrap().work.context.frame.tools = tools;
        let mut turn = TurnUnderWay::of(
            &mut state,
            line,
            agent_runtime(participant_runtime_in(main, ActorId::Agent(helper))),
        )
        .unwrap();

        let drawn = executed(&executor, &call("draw"), None, &mut turn, future::pending()).await;
        assert_eq!(drawn.status, ToolResultStatus::Ok, "{}", drawn.content);
        let [image] = drawn.files.as_slice() else { panic!("one image: {:?}", drawn.files) };
        assert_eq!(
            (image.name.as_str(), image.media_type.as_str(), &image.classification),
            ("drawn.png", "image/png", &drawn.classification),
            "as its bytes say, classified as the result"
        );
        assert!(
            image.key.starts_with(&format!("attachments/{}/", main.id())),
            "in the channel's key space: {}",
            image.key
        );
        let [kept] = world.attachments_kept().try_into().unwrap();
        assert_eq!(fs::read(kept).unwrap(), PNG, "kept");

        let files = || world.attachments_kept().len();
        let before = files();
        let secret =
            executed(&executor, &call("draw_secret"), None, &mut turn, future::pending()).await;
        assert_eq!(secret.status, ToolResultStatus::Withheld);
        assert!(secret.files.is_empty());
        assert_eq!(files(), before, "nothing kept of a result withheld");
        let other = executed(&executor, &call("write"), None, &mut turn, future::pending()).await;
        assert_eq!(other.status, ToolResultStatus::Ok, "{}", other.content);
        let [other] = other.files.as_slice() else { panic!("one file: {:?}", other.files) };
        assert_eq!(other.media_type, "application/pdf", "kept, whatever it is, as its bytes say");
        assert_eq!(files(), before + 1);
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_result_classified_by_the_tool_is_kept_where_the_channel_admits_it() {
        let executor = with_hr().await;
        let mut agent_channel_state = agent_turn(&executor).await;
        if let Some(turn) = agent_channel_state.thread_mut(ThreadId::default()).turn.as_mut() {
            turn.work.classification = hr();
        }
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut agent_channel_state);
        let result =
            executed(&executor, &call("hr_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(result.status, ToolResultStatus::Ok);
        assert_eq!(result.classification, hr(), "as the tool classified it");
    }

    #[test]
    fn a_result_is_written_without_its_status_when_ok_and_read_back() {
        let result: ToolCallResult = serde_json::from_value(json!({"id": "1", "tool_name": "echo", "content": "hi", "classification": {"level": "internal"}})).unwrap();
        assert_eq!(result.status, ToolResultStatus::Ok);
        assert!(!serde_json::to_string(&result).unwrap().contains("status"), "Ok is not written");

        let denied = ToolCallResult { status: ToolResultStatus::Denied, ..result };
        assert!(serde_json::to_string(&denied).unwrap().contains("\"status\":\"denied\""));
    }

    #[test]
    fn a_result_the_channel_does_not_see_is_marked_for_the_model() {
        let value = json!({"secret": 42});
        let public =
            successful_result(&testing::prompts(), value.clone(), ToolVisibility::SHOWN).unwrap();
        assert_eq!(parse(&public), value, "passed on unchanged");

        let hidden = parse(
            &successful_result(&testing::prompts(), value.clone(), ToolVisibility::CALL_ONLY)
                .unwrap(),
        );
        assert_eq!(hidden["result"], value);
        assert!(hidden["note"].as_str().unwrap().contains("Do not quote or reveal it"));
        let without_result = parse(
            &successful_result(&testing::prompts(), value.clone(), ToolVisibility::WITHOUT_RESULT)
                .unwrap(),
        );
        assert_eq!(without_result, hidden, "the result is what counts, not the arguments");
    }

    #[test]
    fn a_result_that_is_text_is_given_as_text() {
        let text = json!("1. Collect.\n2. Group.");
        assert_eq!(
            successful_result(&testing::prompts(), text.clone(), ToolVisibility::SHOWN).unwrap(),
            "1. Collect.\n2. Group.",
            "not a JSON string"
        );
        let hidden =
            successful_result(&testing::prompts(), text, ToolVisibility::CALL_ONLY).unwrap();
        assert!(
            hidden.starts_with("1. Collect.\n2. Group.\n\n[")
                && hidden.contains("Do not quote or reveal it"),
            "{hidden}"
        );
    }
}
