//! The `echo` component: a tool that echoes its input, for testing.

use crate::prompt::{texts_of, writing_for_the_model, NAMESPACE};
use crate::tool::{
    described, tool_text, FixedTools, Invocation, Tool, ToolOutput, ToolProvider, ToolResult,
};
use crate::turn::Turn;
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::Operation;
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::tool::Accesses;
use caelumora_domain::value::operation_name::OperationName;
use std::sync::Arc;

pub const ECHO_KIND: &str = "echo";

pub const ECHO_TOOL_NAME: &str = "echo";

/// The tool `echo`, which answers with its arguments.
#[derive(Debug)]
struct EchoTool {
    description: OperationDescription,
}

impl Operation for EchoTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for EchoTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        Ok(ToolOutput::of_turn(invocation.arguments.clone(), turn))
    }
}

/// The tools of the component, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    let echo = EchoTool {
        description: described(
            prompts,
            NAMESPACE,
            ECHO_KIND,
            OperationDescription {
                summary: Some("Gives back the message it is given.".to_string()),
                parameters: Parameters::new([Parameter::required("message")]),
                accesses: Accesses::Declared(Vec::new()),
                ..OperationDescription::new(OperationName::of_tool_name(ECHO_TOOL_NAME))
            },
            (),
        )?,
    };
    Ok(FixedTools::new(
        tool_text(prompts, NAMESPACE, ECHO_KIND, "description", ())?,
        vec![Arc::new(echo)],
    ))
}

pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register_async(
        writing_for_the_model(ComponentKind::new(ECHO_KIND).provides::<dyn ToolProvider>()),
        |_descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools(&texts)?));
            Ok(facets)
        },
    )
}
