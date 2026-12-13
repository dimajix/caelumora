//! Tools as a model is offered them in sets and their calls as they are recorded: the `ToolSet` of
//! a provider, a `ToolCall` and how it ended (`ToolCallResult`) - with what its tool gave its model
//! (`ToolContent`) -, and where a call stands while its turn runs (`ToolCallState`).
//!
//! A call as it is recorded, and where it stands, is `call`'s; here what a set is. What a tool says
//! of itself - who sees its calls and how they are shown, what a call reads and writes - is the
//! description of its operation (`operation::OperationDescription`, issue 645).

mod call;

pub use call::{
    ToolCall, ToolCallResult, ToolCallState, ToolCallStatus, ToolContent, ToolResultStatus,
};

use crate::confidentiality::Classification;
use crate::operation::OperationDescription;
use serde::{Deserialize, Serialize};

/// The tools of one source of an agent - a component, e.g. an MCP server -
/// with what they are for (issue 194).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSet {
    /// The id of the component the tools come from, unique within the
    /// agent.
    pub name: String,
    /// What the tools are for, written for a model.
    pub description: String,
    pub tools: Vec<OperationDescription>,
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
        tools: Vec<OperationDescription>,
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
    use super::{ToolCall, ToolCallResult, ToolCallState, ToolCallStatus};
    use crate::approval::Approval;
    use crate::operation::OperationDescription;
    use crate::value::operation_name::OperationName;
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

    /// The tool a model is offered as `name`, which does what its name says and takes no
    /// parameters: asking nobody, shown, classified as its channel and presented as by default.
    pub fn make_tool_description(name: &str) -> OperationDescription {
        OperationDescription {
            instructions: Some(format!("does {name}")),
            ..OperationDescription::new(OperationName::of_tool_name(name))
        }
    }
}
