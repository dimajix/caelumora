//! Functions as tools (issue 645): the bridge by which an agent's model calls an operation that
//! needs no host (`Function`) - the providers of an agent's tools, its function components among
//! them (`tool_providers`), the tools of a component that gives functions (`FunctionTools`), each
//! a function as a tool of the model alone (`FunctionTool`), its result classified as the turn's
//! label.

use crate::tool::{Invocation, Tool, ToolOutput, ToolProvider, ToolResult};
use crate::turn::Turn;
use async_trait::async_trait;
use caelumora_api::component::{ComponentContainer, ComponentImpl, ComponentResult};
use caelumora_api::function::{Function, FunctionProvider};
use caelumora_api::operation::Operation;
use caelumora_domain::operation::{Invokers, OperationDescription};
use std::sync::Arc;

/// The providers of the tools of an agent built of `components`: those that give tools, and those
/// that give functions, as tools (`FunctionTools`) - in the order of the configuration, each with
/// its component's id and fail policy.
///
/// # Errors
/// `ComponentError::Undeclared` if the components were not built for both facets.
pub(crate) fn tool_providers(
    components: &ComponentContainer,
) -> ComponentResult<Vec<ComponentImpl<dyn ToolProvider>>> {
    components.get_all_or::<dyn ToolProvider, dyn FunctionProvider>(|functions| {
        Arc::new(FunctionTools(functions))
    })
}

/// The functions of a component as an agent's tools (issue 645), its model's alone: its tool set,
/// described as the component describes its functions.
#[derive(Debug)]
struct FunctionTools(Arc<dyn FunctionProvider>);

impl ToolProvider for FunctionTools {
    fn description(&self) -> String {
        self.0.description()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        let functions = self.0.functions().into_iter();
        functions.map(|function| Arc::new(FunctionTool::of(function)) as Arc<dyn Tool>).collect()
    }
}

/// A function as a tool of the model alone (issue 645), whatever the function declares: a person
/// gives a function as a command of the session, never through an agent's call. Called with the
/// call's arguments, its result made of them alone and so classified as the turn's label
/// (`ToolOutput::of_turn`).
#[derive(Debug)]
struct FunctionTool {
    function: Arc<dyn Function>,
    /// The function's description, offered to the model alone (`Invokers::Model`).
    description: OperationDescription,
}

impl FunctionTool {
    /// `function` as a tool of the model alone.
    fn of(function: Arc<dyn Function>) -> Self {
        let description =
            OperationDescription { invokers: Invokers::Model, ..function.description().clone() };
        Self { function, description }
    }
}

impl Operation for FunctionTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for FunctionTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let value = self.function.call(invocation.arguments).await?;
        Ok(ToolOutput::of_turn(value, turn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::agent::AgentActor;
    use crate::agent_channel::AgentChannel;
    use crate::library::AgentsLibrary;
    use crate::tool::sleep::SLEEP_KIND;
    use crate::tool::ToolError;
    use crate::turn::TurnUnderWay;
    use caelumora_api::function::{FixedFunctions, FunctionError, FunctionResult};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_functions::echo::ECHO_KIND;
    use caelumora_functions::library::FunctionsLibrary;
    use caelumora_kernel::component::BuildContext;
    use caelumora_kernel::testing::TestKernel;
    use caelumora_security::SecurityContext;
    use serde_json::{json, Value};

    /// A function that gives back its arguments, refuses a call that gives none, and fails on a
    /// call that gives `"fail"`.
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
            match arguments {
                Value::Null => Err(FunctionError::InvalidArguments("give one".to_string())),
                Value::String(text) if text == "fail" => {
                    Err(FunctionError::Failed("it failed".to_string()))
                }
                given => Ok(given.clone()),
            }
        }
    }

    /// Issue 645: a component's functions are its agent's tools, described as it describes them
    /// but offered to its model alone, whatever a function declares; a call's result is classified
    /// as the turn's label, made of the call's arguments alone; arguments it cannot use are the
    /// model's to correct, any other failure the call's.
    #[tokio::test]
    async fn a_function_is_called_as_a_tool_of_the_model_alone_classified_as_the_turn() {
        let echo = Echo(OperationDescription::new(OperationName::of_tool_name("echo")));
        assert_eq!(echo.description().invokers, Invokers::Anyone, "as it declares itself");
        let provider = FixedFunctions::new("Echoes.".to_string(), vec![Arc::new(echo)]);
        let tools = FunctionTools(Arc::new(provider));
        assert_eq!(tools.description(), "Echoes.");
        let echo = tools.tools().remove(0);
        assert_eq!(echo.description().tool_name(), "echo");
        assert_eq!(echo.description().invokers, Invokers::Model, "the model's alone");
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let turn = turn.view();

        let given = json!({ "message": "hi" });
        let output = echo.execute(&Invocation::by_model(&given), &turn).await.unwrap();
        assert_eq!(output.value, given);
        assert_eq!(output.classification, Some(turn.situation().label()));
        let refused = echo.execute(&Invocation::by_model(&Value::Null), &turn).await;
        assert!(
            matches!(refused, Err(ToolError::InvalidParameter(ref reason)) if reason == "give one"),
            "{refused:?}"
        );
        let failed = echo.execute(&Invocation::by_model(&json!("fail")), &turn).await;
        assert!(
            matches!(failed, Err(ToolError::ExecutionFailed(ref reason)) if reason == "it failed"),
            "{failed:?}"
        );
    }

    /// Issue 645: an agent's tool providers stand in the order of the configuration, whichever
    /// facet each provides - a component that gives functions before one that gives tools owns a
    /// name first and is listed first.
    #[tokio::test]
    async fn functions_and_tools_stand_as_they_are_configured() {
        let kernel =
            TestKernel { libraries: vec![&AgentsLibrary, &FunctionsLibrary], ..Default::default() }
                .build();
        let context = BuildContext::new(SecurityContext::system(), kernel.services().clone());
        let config = ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("echo", ECHO_KIND),
                ComponentDescriptor::new("sleep", SLEEP_KIND),
            ],
        };
        let built = kernel
            .component_builder()
            .build(&config, AgentActor::COMPONENT_FACETS, &context)
            .await
            .unwrap();
        let ids: Vec<String> =
            tool_providers(&built).unwrap().into_iter().map(|provider| provider.id).collect();
        assert_eq!(ids, ["echo", "sleep"]);
    }
}
