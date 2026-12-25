//! The `echo` component: a function that gives back what it is given, for testing.

use crate::{texts_of, NAMESPACE};
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::function::{FixedFunctions, Function, FunctionProvider, FunctionResult};
use caelumora_api::operation::{described, tool_text, Operation};
use caelumora_domain::operation::{Accesses, OperationDescription, Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use serde_json::Value;
use std::sync::Arc;

pub const ECHO_KIND: &str = "echo";

/// The name of its function, as a model calls it and a person gives it.
const ECHO_NAME: &str = "echo";

/// The function `echo`, which answers with its arguments.
#[derive(Debug)]
struct EchoFunction {
    description: OperationDescription,
}

impl Operation for EchoFunction {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Function for EchoFunction {
    async fn call(&self, arguments: &Value) -> FunctionResult<Value> {
        Ok(arguments.clone())
    }

    /// Its message, as it was given; arguments without one as JSON.
    fn tell(&self, value: &Value) -> String {
        match value.get("message").and_then(Value::as_str) {
            Some(message) => message.to_string(),
            None => value.to_string(),
        }
    }
}

/// The functions of the component, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn functions(prompts: &PromptTexts) -> Result<FixedFunctions, PromptError> {
    let echo = EchoFunction {
        description: described(
            prompts,
            NAMESPACE,
            ECHO_KIND,
            OperationDescription {
                summary: Some("Gives back the message it is given.".to_string()),
                parameters: Parameters::new([Parameter::required("message")]),
                accesses: Accesses::Declared(Vec::new()),
                ..OperationDescription::new(OperationName::of_tool_name(ECHO_NAME))
            },
            (),
        )?,
    };
    Ok(FixedFunctions::new(
        tool_text(prompts, NAMESPACE, ECHO_KIND, "description", ())?,
        vec![Arc::new(echo)],
    ))
}

/// Registers the component kind `echo`.
///
/// # Errors
/// `RegisteredTwice` if it is registered already.
pub(crate) fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        ComponentKind::new(ECHO_KIND).uses::<PromptCatalogue>().provides::<dyn FunctionProvider>(),
        |_descriptor, context| async move {
            let texts = texts_of(&context)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn FunctionProvider>(Arc::new(functions(&texts)?));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{function_named, prompts};
    use serde_json::json;

    #[tokio::test]
    async fn it_gives_back_what_it_is_given() {
        let echo = function_named(&functions(&prompts()).unwrap(), ECHO_NAME);
        let given = json!({ "message": "hello" });
        assert_eq!(echo.call(&given).await.unwrap(), given);
    }
}
