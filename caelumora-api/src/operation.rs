//! What an operation is, whoever invokes it and wherever it runs (issues 583, 645): what it says
//! of itself (`Operation`), and how its arguments are read (`arguments`). A model invokes one as a
//! tool, the agents' `Tool`; a person as a command, of the kind of its host - a session's the
//! kernel's `ChannelCommand`, an agent's the agents' `AgentCommand`, the terminal's its
//! `TerminalCommand` -, found in a `CommandSet` (`crate::command`).

use caelumora_domain::operation::OperationDescription;
use caelumora_domain::value::operation_name::OperationName;
use serde::de::value::{Error as ValueError, MapDeserializer};
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Debug;
use std::iter;

/// An operation that can be carried out (issues 583, 645), of whichever kind: what every operation
/// says of itself, by which it is found - a tool by the name a call gives, a command by the line
/// it begins. How it is carried out is its kind's - `Tool`, `ChannelCommand`, `AgentCommand`,
/// `TerminalCommand` -, since what it is given to run with differs.
pub trait Operation: Send + Sync + Debug {
    /// The operation as it is offered - its names, its texts, what it takes, how its calls are
    /// approved and shown -, held by it.
    fn description(&self) -> &OperationDescription;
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

/// The arguments `args` of a call of `operation` read as `T`, the struct that names its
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
    args: &'a Value,
) -> Result<T, ArgumentsError> {
    let read = match args {
        Value::Null => {
            T::deserialize(MapDeserializer::<_, ValueError>::new(iter::empty::<(&str, &str)>()))
                .map_err(|e| e.to_string())
        }
        args => T::deserialize(args).map_err(|e| e.to_string()),
    };
    read.map_err(|reason| ArgumentsError { operation: operation.name.clone(), reason })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn note() -> OperationDescription {
        OperationDescription::new(OperationName::fixed("write note"))
    }

    /// Arguments are read as the struct that names the parameters; what does not fit is told as
    /// serde tells it, and no arguments at all are none.
    #[test]
    fn arguments_are_read_as_a_struct_and_none_are_an_empty_object() {
        #[derive(Deserialize, Debug, PartialEq)]
        struct Note<'a> {
            text: &'a str,
            #[serde(default)]
            pinned: bool,
        }
        let args = json!({ "text": "milk" });
        let read: Note = arguments(&note(), &args).unwrap();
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
