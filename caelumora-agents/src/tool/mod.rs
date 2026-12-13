//! Tools (issues 52, 584): a tool (`Tool`) and what a call of it is carried out with
//! (`Invocation`), the facet that gives an agent tools (`ToolProvider`, `FixedTools`, and
//! `DiscoveredTools` for tools discovered of a remote side) with which of their calls require
//! approval (`ApprovalMode`), and what goes with them, a module each: what a call fails with
//! (`error`), what a tool gives back (`output`), the arguments tools share (`arguments`), how a
//! tool is described by the prompt catalogue (`described`), what the model is given
//! as a call's result (`result`), and the `ToolExecutor` that runs an agent's tool calls with the
//! tools of its providers and with the checks the kernel keeps to itself (`executor`, issues 127,
//! 280). Beside them what tools share: the workspace a tool reads or writes (`workspace_reader`,
//! `workspace_writer`), how an entry of the notes or the memory is presented
//! (`NOTE_PRESENTATION`), a text given a page at a time (`page_of`, issue 282), or kept whole
//! beside a preview (`KeepWholeAbove`, issue 552); and the built-in tool components, one file per
//! component kind. A component that offers tools along with another facet - a prompt part, say -
//! stays in `components`.

mod arguments;
pub mod ask_user;
pub mod calculator;
mod described;
mod discovered;
pub mod echo;
mod error;
mod executor;
mod kept;
mod output;
mod page;
mod providers;
mod result;
pub mod sleep;
pub mod turn_end;

pub use arguments::{classification_argument, id_argument, text_argument};
pub use described::{described, reclassify_parameters, tool_text};
pub use discovered::{named_apart, DiscoveredTools, ToolSource, Undiscovered};
pub use error::{ToolError, ToolResult};
pub use executor::ToolExecutor;
pub use kept::{cut_to_preview, KeepWholeAbove};
pub use output::ToolOutput;
pub use page::{page_of, page_parameters, TextPage, TextPosition};
pub(crate) use result::unrun_results;
pub use result::{successful_result, Interruption};

use crate::situation::Situation;
use crate::turn::Turn;
use async_trait::async_trait;
use caelumora_api::component::LibraryComponents;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::Operation;
use caelumora_api::workspace::{WorkspaceError, WorkspaceReader, WorkspaceResult, WorkspaceWriter};
use caelumora_domain::approval::ToolMatcher;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::operation::Invoker;
use caelumora_domain::question::{GivenAnswers, Questions};
use caelumora_domain::tool::{Accesses, ToolPresentation};
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Debug;
use std::sync::Arc;

/// One of an agent's notes, private notes or memory entries acted on (issues 303, 607): its `id`
/// and what was done to it (`status`), its new `text` where the arguments hold one - written or
/// updated -, and for a reclassification its new `classification`. What was revoked, forgotten or
/// reclassified is named by its number alone. Shared by the notes and the memory, which keep their
/// entries alike.
pub const NOTE_PRESENTATION: ToolPresentation = ToolPresentation::new("note");

/// A tool an agent may call (issues 584, 645): an operation a model invokes - what it is offered of
/// it is its description (`Operation`) -, and how a call of it is described, asked about, matched
/// and carried out - each of the one call, found by the name its model gives it
/// (`OperationDescription::tool_name`, `ToolProviders`), never matching it again.
#[async_trait]
pub trait Tool: Operation {
    /// Carries the call `invocation` out - its arguments, read as the tool's parameters name them
    /// (`caelumora_api::operation::arguments`), the answers to the questions it asked for the call
    /// (`questions`), if it asked any, and who invoked it -, reading its turn through `turn`: what
    /// it changes of the turn comes with its output (issue 667).
    async fn execute(&self, invocation: &Invocation<'_>, turn: &Turn<'_>)
        -> ToolResult<ToolOutput>;

    /// What a call with `arguments` asks a person before it runs (issue 165): the answers are
    /// handed to `execute`, and reach the model only as far as the tool puts them into its result.
    /// By default nothing; an error is the call's, as with `describe`.
    fn questions(&self, _arguments: &Value) -> ToolResult<Option<Questions>> {
        Ok(None)
    }

    /// What other calls are like a call with `arguments` (issue 13): the matcher a rule derived
    /// from it is offered with. By default as the tool's parameters tell (`ToolMatcher::proposed`):
    /// every argument exactly, one written in a language by its meaning; a tool that knows more of
    /// what makes two calls alike says better.
    fn matcher(&self, arguments: &Value) -> ToolMatcher {
        ToolMatcher::proposed(self.description(), arguments)
    }

    /// What a call with `arguments` reads and writes (issue 667): no call of a turn's step runs
    /// before an earlier one it conflicts with has ended. By default what the tool's description
    /// declares (`OperationDescription::accesses`); a tool that knows more of the call - the file
    /// it writes - says better.
    fn accesses(&self, _arguments: &Value) -> Accesses {
        self.description().accesses.clone()
    }

    /// What a call with `arguments` does, in words for a person: put to whoever decides on it, and
    /// shown with the call (`ToolCall::description`, issue 586). By default nothing - the call is
    /// shown by its arguments -, for a tool that says nothing of a call beyond them. An error is
    /// the call's: arguments the tool cannot describe it cannot run with either.
    fn describe(&self, _arguments: &Value) -> ToolResult<Option<String>> {
        Ok(None)
    }
}

/// What a call of a tool is carried out with (issue 645): its arguments, the answers to the
/// questions it asked, if it asked any (`Tool::questions`) - never stored, handed from the
/// decision to the run -, and who invoked it (`ToolCall::invoker`).
#[derive(Debug, Clone, Copy)]
pub struct Invocation<'a> {
    pub arguments: &'a Value,
    pub answers: Option<&'a GivenAnswers>,
    pub invoker: Invoker,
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
    /// The tools of `tools` it offers in `situation` (issue 290): those that may be called there.
    /// `Err` with why it offers none, in general terms - never the error, which may name hosts
    /// (issue 32). By default all of them. A call is checked anyway as it runs: what was offered
    /// may change while the turn goes on. Asked of a model's turn as it begins, of a person's call
    /// turn as their call is made, and - for what an agent would be offered (the agent's
    /// `tool_sets`) - of work that is no turn: what it decides by is the place and who acts, not
    /// the turn's state.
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
    use serde_json::json;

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
}
