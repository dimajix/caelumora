//! The `turn_end` component: tools with which an agent ends its part in a
//! conversation - `stop`, `bye` and `silence`.

use crate::tool::{FixedTools, Invocation, Tool, ToolOutput, ToolProvider, ToolResult};
use crate::turn::Turn;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_body::prompt::{texts_of, writing_for_the_model};
use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{described, tool_text, Operation};
use caelumora_domain::course::{Landing, Steering};
use caelumora_domain::operation::{Access, Accesses, Invokers, OperationDescription};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use std::sync::Arc;
use tracing::info;

pub const TURN_END_KIND: &str = "turn_end";

pub const STOP_TOOL_NAME: &str = "stop";
pub const BYE_TOOL_NAME: &str = "bye";
pub const SILENCE_TOOL_NAME: &str = "silence";

/// The tools that end the turn with the current tool step, each with where the agent lands and
/// what a person is told it does: a successful call of one asks the course to end the turn as its
/// step is collected (`Steering::End`).
const TURN_END_TOOLS: [(&str, Landing, &str); 3] = [
    (STOP_TOOL_NAME, Landing::Asleep, "Ends the agent's turn; it sleeps until it is woken."),
    (
        BYE_TOOL_NAME,
        Landing::Asleep,
        "Ends the agent's turn after its goodbye; it sleeps until it is woken.",
    ),
    (SILENCE_TOOL_NAME, Landing::Awake, "Ends the agent's turn without an answer; it stays awake."),
];

/// A tool that ends the turn with the current tool step (`stop`, `bye`, `silence`): it asks the
/// course to end the turn, the agent landing as `landing` says (`Steering::End`, issue 668), and
/// tells the model so. What it answers tells nothing: classified as the turn (issue 168).
#[derive(Debug)]
struct TurnEndTool {
    description: OperationDescription,
    landing: Landing,
}

impl Operation for TurnEndTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for TurnEndTool {
    async fn execute(
        &self,
        _invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        // What the model is told, and what the log says the agent is made to do.
        let (status, logged) = match self.landing {
            Landing::Asleep => ("stopped", "Stopping"),
            Landing::Awake => ("silent", "Silencing"),
        };
        info!("{} agent {} {}", logged, turn.situation().agent_id(), turn.agent_name());
        let output = ToolOutput::of_turn(serde_json::json!({ "status": status }), turn);
        Ok(output.steer(Steering::End { then: self.landing }))
    }
}

/// The tools of the component, `TURN_END_TOOLS` in their order, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    let tool =
        |(name, landing, summary): &(&str, Landing, &str)| -> Result<Arc<dyn Tool>, PromptError> {
            let description = described(
                prompts,
                NAMESPACE,
                TURN_END_KIND,
                OperationDescription {
                    summary: Some(summary.to_string()),
                    accesses: Accesses::Declared(vec![Access::write("turn://end")]),
                    // The end of the model's own turn: a person ends an agent's turn by
                    // `/agent cancel`.
                    invokers: Invokers::Model,
                    ..OperationDescription::new(OperationName::of_tool_name(name))
                },
                (),
            )?;
            Ok(Arc::new(TurnEndTool { description, landing: *landing }))
        };
    let tools: Result<Vec<_>, _> = TURN_END_TOOLS.iter().map(tool).collect();
    Ok(FixedTools::new(tool_text(prompts, NAMESPACE, TURN_END_KIND, "description", ())?, tools?))
}

pub fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    kinds.register_async(
        writing_for_the_model(ComponentKind::new(TURN_END_KIND).provides::<dyn ToolProvider>()),
        |_descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tools(&texts)?));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use crate::turn::TurnUnderWay;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_domain::agent::AgentId;
    use serde_json::json;
    use serde_json::Value;

    /// What a turn-end tool `name` asks of the course, and what it tells the model.
    async fn ending(provider: &FixedTools, name: &str) -> (Option<Landing>, Value) {
        let mut agent_channel = AgentChannel::default();
        let turn = TurnUnderWay::begun(AgentId::default(), &mut agent_channel);
        let output = testing::tool_named(provider, name)
            .execute(&Invocation::by_model(&json!({})), &turn.view())
            .await
            .unwrap();
        assert!(turn.ending().is_none(), "the tool itself changes nothing of the turn");
        let landing = match output.steering {
            Some(Steering::End { then }) => Some(then),
            _ => None,
        };
        (landing, output.value["status"].clone())
    }

    /// Issue 668: a turn-end tool asks the course to end the turn, the agent landing asleep or
    /// awake as the tool says.
    #[tokio::test]
    async fn a_turn_end_tool_asks_the_course_to_end_the_turn() {
        let provider = tools(&testing::prompts()).unwrap();
        let stopped = ending(&provider, STOP_TOOL_NAME).await;
        assert_eq!(stopped, (Some(Landing::Asleep), json!("stopped")), "the agent sleeps");
        let silent = ending(&provider, SILENCE_TOOL_NAME).await;
        assert_eq!(silent, (Some(Landing::Awake), json!("silent")), "the agent waits");

        let names: Vec<String> =
            provider.tools().iter().map(|t| t.description().tool_name()).collect();
        assert_eq!(names, [STOP_TOOL_NAME, BYE_TOOL_NAME, SILENCE_TOOL_NAME]);
    }

    /// Issue 667: a turn-end tool writes the turn's end, and conflicts with nothing else.
    #[test]
    fn a_turn_end_tool_writes_the_turns_end() {
        let provider = tools(&testing::prompts()).unwrap();
        let end = Accesses::Declared(vec![Access::write("turn://end")]);
        assert!(provider.tools().iter().all(|tool| tool.accesses(&json!({})) == end));
    }
}
