//! What an operation is, whoever invokes it and wherever it runs (issues 583, 645): what it says of
//! itself (`Operation`), how it is described by the texts of the prompt catalogue (`described`,
//! `tool_text`), and how its arguments are read (`arguments`). A model invokes one as a tool, the
//! agents' `Tool`; a person as a command, of the kind of its host - a session's the kernel's
//! `ChannelCommand`, the terminal's its `TerminalCommand` -, found in a `CommandSet`
//! (`crate::command`), or as a call of an agent's tool (issue 645); either invokes one that needs
//! no host as its own kind (`crate::function`).

use caelumora_domain::operation::OperationDescription;
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt::Debug;

/// An operation that can be carried out (issues 583, 645), of whichever kind: what every operation
/// says of itself, by which it is found - a tool by the name a call gives, a command by the line
/// it begins. How it is carried out is its kind's - `Tool`, `ChannelCommand`, `TerminalCommand` -,
/// since what it is given to run with differs.
pub trait Operation: Send + Sync + Debug {
    /// The operation as it is offered - its names, its texts, what it takes, how its calls are
    /// approved and shown -, held by it.
    fn description(&self) -> &OperationDescription;
}

/// The text `key` of `prompts` about the operations the component kind `kind` offers (issue 57),
/// among the texts of `namespace` - the agents' or a library's or plugin's -, rendered with
/// `values`: `description` that of its set, `<operation>` that of an operation,
/// `<operation>.<path>` that of a parameter (`Parameters::describe`), any other a text a result
/// gives. The texts of operations are rendered once, when their component is made.
///
/// # Errors
/// `PromptError` if the catalogue has no such text, or it cannot be rendered with `values`.
pub fn tool_text(
    prompts: &PromptTexts,
    namespace: &str,
    kind: &str,
    key: &str,
    values: impl Serialize,
) -> Result<String, PromptError> {
    prompts.render(&format!("{namespace}.tools.{kind}.{key}"), values)
}

/// `operation`, one of the component kind `kind`, with its instructions and the descriptions of
/// its parameters not described yet from the texts of `namespace` in `prompts`, rendered with
/// `values` (`tool_text`) - each found by the name a model is offered it by
/// (`OperationDescription::tool_name`), as the catalogue keeps them.
///
/// # Errors
/// As `tool_text`, for the first text that cannot be had.
pub fn described(
    prompts: &PromptTexts,
    namespace: &str,
    kind: &str,
    mut operation: OperationDescription,
    values: impl Serialize,
) -> Result<OperationDescription, PromptError> {
    let name = operation.tool_name();
    operation.instructions = Some(tool_text(prompts, namespace, kind, &name, &values)?);
    operation
        .parameters
        .describe(&name, &mut |path| tool_text(prompts, namespace, kind, path, &values))?;
    Ok(operation)
}

/// Why the arguments of a call of `operation` are not what it reads (issue 645): serde's account
/// of what does not fit - "missing field `text`", "invalid type: …". Each surface tells it as it
/// fails: a tool's call as `ToolError::InvalidParameter`, a command as
/// `CommandError::InvalidArguments`.
#[derive(Debug, thiserror::Error)]
#[error("{reason}")]
pub struct ArgumentsError {
    pub operation: OperationName,
    pub reason: String,
}

/// The arguments `arguments` of a call of `operation` read as `T`, the struct that names its
/// parameters - the one way an operation reads its arguments, whoever invoked it (issues 111,
/// 645), which may borrow its texts of them. No arguments at all (`Null`) read as an empty object,
/// so that an operation whose parameters are all optional takes a model's call that gives none; a
/// command's are read by its parameters first (`crate::command::read_arguments`), an object
/// always.
///
/// # Errors
/// `ArgumentsError` if they are not what `T` reads: a model's to correct, a command's never, since
/// its parameters read them.
pub fn arguments<'a, T: Deserialize<'a>>(
    operation: &OperationDescription,
    arguments: &'a Value,
) -> Result<T, ArgumentsError> {
    let read = match arguments {
        Value::Null => T::deserialize(Value::Object(Map::new())),
        arguments => T::deserialize(arguments),
    };
    read.map_err(|e| ArgumentsError { operation: operation.name.clone(), reason: e.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn note() -> OperationDescription {
        OperationDescription::new(OperationName::fixed("write note"))
    }

    /// Arguments are read as the struct that names the parameters; what does not fit is told as
    /// serde tells it, what the struct does not name is passed over, and no arguments at all are
    /// none.
    #[test]
    fn arguments_are_read_as_a_struct_and_none_are_an_empty_object() {
        #[derive(Deserialize, Debug, PartialEq)]
        struct Note<'a> {
            text: &'a str,
            #[serde(default)]
            pinned: bool,
        }
        let given = json!({ "text": "milk", "extra": 1 });
        let read: Note = arguments(&note(), &given).unwrap();
        assert_eq!(read, Note { text: "milk", pinned: false }, "borrowed, defaults applied");
        let wrong = json!({ "text": 3 });
        let refused = arguments::<Note>(&note(), &wrong).unwrap_err();
        assert_eq!(refused.operation.as_str(), "write note");
        assert!(refused.reason.starts_with("invalid type"), "{}", refused.reason);
        let missing = arguments::<Note>(&note(), &Value::Null).unwrap_err();
        assert_eq!(missing.reason, "missing field `text`", "none are an empty object");
        #[derive(Deserialize, Debug, PartialEq)]
        struct Optional {
            #[serde(default)]
            pinned: bool,
        }
        let none: Optional = arguments(&note(), &Value::Null).unwrap();
        assert_eq!(none, Optional { pinned: false });
    }
}
