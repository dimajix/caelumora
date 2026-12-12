//! Tools as a model is offered them and their calls as they are recorded: a `ToolDescription` with
//! its parameters, who sees its calls and how they are shown, the `ToolSet` of a provider, a
//! `ToolCall` and how it ended (`ToolCallResult`) - with what its tool gave its model
//! (`ToolContent`) -, and where a call stands while its turn runs (`ToolCallState`).
//!
//! A call as it is recorded, and where it stands, is `call`'s; what a call reads and writes is
//! `access`'s (issue 667); here a tool as it is offered.

mod access;
mod call;

pub use access::{Access, AccessMode, Accesses, ResourcePattern};
pub use call::{
    ToolCall, ToolCallResult, ToolCallState, ToolCallStatus, ToolContent, ToolResultStatus,
};

use crate::confidentiality::{Classification, Visibility};
use crate::intern::intern;
use crate::operation::Parameters;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Who sees a tool's calls (issues 54, 133, 281): the call itself - that
/// the tool was called -, its arguments, and its result. Neither the
/// arguments nor the result are seen by more than the call. The agent keeps
/// every call in full; what it publishes to its channel is redacted by
/// these flags (`Message::published`). How sensitive a result is, is
/// another question: its classification (`ToolCallResult::classification`,
/// issue 133).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolVisibility {
    pub call: Visibility,
    pub arguments: Visibility,
    pub result: Visibility,
}

impl ToolVisibility {
    /// Call, arguments and result are published to the channel.
    pub const SHOWN: ToolVisibility = ToolVisibility {
        call: Visibility::Channel,
        arguments: Visibility::Channel,
        result: Visibility::Channel,
    };
    /// Others may see that the tool was called and with what, but not what
    /// it returned.
    pub const WITHOUT_RESULT: ToolVisibility = ToolVisibility {
        call: Visibility::Channel,
        arguments: Visibility::Channel,
        result: Visibility::Owner,
    };
    /// Others may see that the tool was called, but not with what or what
    /// it returned.
    pub const CALL_ONLY: ToolVisibility = ToolVisibility {
        call: Visibility::Channel,
        arguments: Visibility::Owner,
        result: Visibility::Owner,
    };
    /// Nothing of the call leaves the agent.
    pub const HIDDEN: ToolVisibility = ToolVisibility {
        call: Visibility::Owner,
        arguments: Visibility::Owner,
        result: Visibility::Owner,
    };

    pub fn is_shown(&self) -> bool {
        *self == Self::SHOWN
    }
}

impl Default for ToolVisibility {
    fn default() -> Self {
        Self::SHOWN
    }
}

/// How a frontend shows a tool's calls and their results (issue 165), so
/// that it need not recognise a tool by its name, which components and
/// configuration choose. Display only: what a call does, and whether it
/// waits for anyone, does not depend on it.
///
/// Open (issue 323): a name, defined as a constant next to the tools that
/// are shown so (`SKILL_PRESENTATION`, …; the shell's with how a command is
/// called and answered, `caelumora_api::workspace::shell::SHELL_PRESENTATION`), with
/// what it shows of their arguments and results; those of any tool, `DEFAULT`
/// and `QUIET`, are the type's own. A frontend shows those it knows and
/// every other as `DEFAULT`. Written as its name, and read back as the
/// presentation of that name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToolPresentation(&'static str);

impl ToolPresentation {
    /// As every call: its name, its arguments and its result.
    pub const DEFAULT: Self = Self::new("default");

    /// Not at all while it runs and where it succeeded, as `DEFAULT` where it did not: what it did
    /// shows elsewhere - an attachment in the answer -, and the call would only say so again. A
    /// call so shown cannot be interrupted where it is not shown; for a call that ends at once.
    pub const QUIET: Self = Self::new("quiet");

    /// The presentation of `name`, written in `snake_case`.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Its name, as a frontend knows it.
    pub fn name(self) -> &'static str {
        self.0
    }

    pub fn is_default(&self) -> bool {
        *self == Self::DEFAULT
    }
}

impl Default for ToolPresentation {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Serialize for ToolPresentation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for ToolPresentation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|name| Self(intern(&name)))
    }
}

/// A tool of an agent: what its model is told of it - its name, what it does, its parameters - and
/// what the model is not told, whether its calls need approval, who sees them, how its results are
/// classified. A backend sends the model the first three alone; the record of what a model was
/// offered keeps all of it, as it was then (issues 137, 194).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDescription {
    pub name: String,
    pub description: String,
    /// What it takes, offered to the model as one object (`Parameters::schema`, issue 645).
    pub parameters: Parameters,
    /// Left out in a record made before issue 194, which kept only what the
    /// model was told: not known, read as no.
    #[serde(default)]
    pub requires_approval: bool,
    /// Who sees its calls. Approvers see the arguments of a call that needs
    /// approval regardless: they cannot decide otherwise.
    #[serde(default, skip_serializing_if = "ToolVisibility::is_shown")]
    pub visibility: ToolVisibility,
    /// How its results are classified where they do not classify
    /// themselves (issue 133) - configured with the tool, e.g. for an MCP
    /// server. `None`: as the channel the call is made in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
    /// How frontends show its calls.
    #[serde(default, skip_serializing_if = "ToolPresentation::is_default")]
    pub presentation: ToolPresentation,
    /// What its calls read and write (issue 667), unless the tool says better of a call
    /// (`Tool::accesses`): nothing known by default, so that a call conflicts with every other.
    #[serde(default, skip_serializing_if = "Accesses::is_unknown")]
    pub accesses: Accesses,
}

/// The tools of one source of an agent - a component, e.g. an MCP server -
/// with what they are for (issue 194).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSet {
    /// The id of the component the tools come from, unique within the
    /// agent.
    pub name: String,
    /// What the tools are for, written for a model.
    pub description: String,
    pub tools: Vec<ToolDescription>,
    /// Why the source gives no tools now, in general terms - never the
    /// error, which may name hosts (issue 32). `None`: available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// Where the arguments of its calls go (issue 180): the classification
    /// its remote side is cleared for. `None`: they stay in the system, or
    /// are bounded otherwise - a workspace's storage by its own ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<Classification>,
}

impl ToolSet {
    /// The available set `name` of `tools`, for `description`.
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        tools: Vec<ToolDescription>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            tools,
            unavailable: None,
            destination: None,
        }
    }

    /// It as it is offered in a channel its remote side is not cleared for
    /// (issue 180): unavailable, without its tools.
    pub fn withheld(self) -> Self {
        Self {
            tools: Vec::new(),
            unavailable: Some("its remote side is not cleared for this channel".to_string()),
            ..self
        }
    }
}

/// Tools and their calls for the tests of this crate and of others.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::{ToolCall, ToolCallResult, ToolCallState, ToolCallStatus, ToolDescription};
    use crate::approval::Approval;
    use crate::operation::Parameters;
    use serde_json::Value;

    /// A call of the tool `function_name`, without arguments, shown as the tool's are.
    pub fn make_tool_call(function_name: &str) -> ToolCall {
        ToolCall::new(Some("call_1".to_string()), function_name, Value::Null)
    }

    /// A call of the tool `name` with empty arguments, under the id `name`: told apart from the
    /// other calls of its step by its id.
    pub fn make_named_call(name: &str) -> ToolCall {
        ToolCall {
            id: Some(name.to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call(name)
        }
    }

    /// The call `name` (`make_named_call`), waiting for a person's decision, and asking nothing
    /// after it.
    pub fn make_waiting_call(name: &str) -> ToolCallState {
        ToolCallState::pending(make_named_call(name), Approval::default(), None)
    }

    /// The call `name`, ready to run.
    pub fn make_ready_call(name: &str) -> ToolCallState {
        ToolCallState::approved(make_named_call(name))
    }

    /// The call `name`, running since the epoch.
    pub fn make_running_call(name: &str) -> ToolCallState {
        let status = ToolCallStatus::Running { started_at: Default::default(), answers: None };
        ToolCallState { status, ..make_ready_call(name) }
    }

    /// The call `name`, ended with an empty result.
    pub fn make_finished_call(name: &str) -> ToolCallState {
        let call = make_named_call(name);
        let result =
            ToolCallResult::of(&call, Default::default(), String::new(), Default::default());
        ToolCallState::answered(call, result)
    }

    /// The tool `name`, which does what its name says and takes no parameters: asking nobody,
    /// shown, classified as its channel and presented as by default.
    pub fn make_tool_description(name: &str) -> ToolDescription {
        ToolDescription {
            name: name.to_string(),
            description: format!("does {name}"),
            parameters: Parameters::default(),
            requires_approval: false,
            visibility: Default::default(),
            classification: None,
            presentation: Default::default(),
            accesses: Default::default(),
        }
    }
}
