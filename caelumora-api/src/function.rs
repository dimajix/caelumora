//! Operations that need no host (issue 645): neither an agent's turn nor the kernel (`Function`),
//! what a call of one fails with (`FunctionError`), and the facet of a component that gives them
//! (`FunctionProvider`, `FixedFunctions`). Each host carries them out alike - an agent's model
//! calls them as tools, a person gives them as commands -, so that one is written once and
//! offered to both.

use crate::operation::{ArgumentsError, Operation};
use async_trait::async_trait;
use serde_json::Value;
use std::fmt::Debug;
use std::sync::Arc;

/// An operation that needs no host (issue 645): neither an agent's turn nor the kernel - carried
/// out alike as a tool its agent's model calls and as a command a person gives. It is given nothing
/// but its call's arguments, and its kind needs no other component: on that alone rests that the
/// function of a plugin of the agent side is among a session's commands, which the kernel builds in
/// its owner's name (`CommandExecutor::AGENT_SIDE_FACETS`); whoever gives it a context revisits
/// that.
#[async_trait]
pub trait Function: Operation {
    /// Carries out a call with `arguments`, read as its parameters name them
    /// (`operation::arguments`). Its result is made of the arguments alone, and is classified as
    /// they are by whichever host carries it out. Asynchronous, as a function that reaches out
    /// awaits.
    ///
    /// # Errors
    /// `FunctionError::InvalidArguments` for arguments it cannot use, `Failed` otherwise.
    async fn call(&self, arguments: &Value) -> FunctionResult<Value>;

    /// `value`, a result of a call, in words for a person who gave it as a command: by default a
    /// string as it is, anything else as JSON.
    fn tell(&self, value: &Value) -> String {
        match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        }
    }
}

/// What a call of a function fails with (issue 645).
#[derive(Debug, thiserror::Error)]
pub enum FunctionError {
    /// Arguments it cannot use, as serde tells what does not fit.
    #[error("{0}")]
    InvalidArguments(String),
    /// Anything else.
    #[error("{0}")]
    Failed(String),
}

/// Arguments that are not what the function reads: the invoker's to correct.
impl From<ArgumentsError> for FunctionError {
    fn from(error: ArgumentsError) -> Self {
        FunctionError::InvalidArguments(error.reason)
    }
}

/// What a function gives back or fails with.
pub type FunctionResult<T> = Result<T, FunctionError>;

/// The facet of a component that gives functions (issue 645): configured for a personality, its
/// agents' models are offered them as tools; for the application's or a session's commands,
/// persons give them as commands.
pub trait FunctionProvider: Send + Sync + Debug {
    /// What its functions are for, written for a model: the description of their tool set.
    fn description(&self) -> String;
    /// Its functions.
    fn functions(&self) -> Vec<Arc<dyn Function>>;
}

/// The functions a component made as it was built: a provider that decides nothing.
#[derive(Debug)]
pub struct FixedFunctions {
    /// What its functions are for (`FunctionProvider::description`).
    pub description: String,
    pub functions: Vec<Arc<dyn Function>>,
}

impl FixedFunctions {
    /// The functions `functions`, whose set is for what `description` says.
    pub fn new(description: String, functions: Vec<Arc<dyn Function>>) -> Self {
        Self { description, functions }
    }
}

impl FunctionProvider for FixedFunctions {
    fn description(&self) -> String {
        self.description.clone()
    }

    fn functions(&self) -> Vec<Arc<dyn Function>> {
        self.functions.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::operation::OperationDescription;
    use caelumora_domain::value::operation_name::OperationName;
    use serde_json::json;

    #[derive(Debug)]
    struct Echo(OperationDescription);

    impl Operation for Echo {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl Function for Echo {
        async fn call(&self, arguments: &Value) -> FunctionResult<Value> {
            Ok(arguments.clone())
        }
    }

    /// A result is told a person as a text where it is one, and as JSON otherwise.
    #[test]
    fn a_result_is_told_as_its_text_or_as_json() {
        let echo = Echo(OperationDescription::new(OperationName::fixed("echo")));
        assert_eq!(echo.tell(&json!("four")), "four", "a text as it is");
        assert_eq!(echo.tell(&json!(4.0)), "4.0");
        assert_eq!(echo.tell(&json!({ "message": "hi" })), r#"{"message":"hi"}"#);
    }
}
