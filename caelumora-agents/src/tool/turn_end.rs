//! The `turn_end` component: tools with which an agent ends its part in a
//! conversation - `stop`, `bye` and `silence`.

use crate::prompt::{texts_of, writing_for_the_model, NAMESPACE};
use crate::tool::{described, tool_text, FixedTools, Tool, ToolOutput, ToolProvider, ToolResult};
use crate::turn::TurnView;
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::course::Landing;
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::question::Answers;
use caelumora_domain::tool::{ToolDescription, ToolParameters, ToolVisibility};
use serde_json::Value;
use std::sync::Arc;
use tracing::info;

pub const TURN_END_KIND: &str = "turn_end";

pub const STOP_TOOL_NAME: &str = "stop";
pub const BYE_TOOL_NAME: &str = "bye";
pub const SILENCE_TOOL_NAME: &str = "silence";

/// The tools that end the turn with the current tool step, each with where the agent lands: a
/// successful call of one decides the turn's end as its step is collected (`Turn::collected`).
pub(crate) const TURN_END_TOOLS: [(&str, Landing); 3] = [
    (STOP_TOOL_NAME, Landing::Asleep),
    (BYE_TOOL_NAME, Landing::Asleep),
    (SILENCE_TOOL_NAME, Landing::Awake),
];

/// Where the agent lands once a call of `tool` succeeded, if it is a turn-end tool.
pub(crate) fn landing_of(tool: &str) -> Option<Landing> {
    TURN_END_TOOLS.iter().find(|(name, _)| *name == tool).map(|(_, landing)| *landing)
}

/// A tool that ends the turn with the current tool step (`stop`, `bye`, `silence`): it only tells
/// the model `status`; that the turn ends, and where the agent lands, the course takes from the
/// successful call (`TURN_END_TOOLS`). What it answers tells nothing: classified as the turn
/// (issue 168).
#[derive(Debug)]
struct TurnEndTool {
    description: ToolDescription,
    status: &'static str,
    /// What the log says the agent is made to do: "Stopping", "Silencing".
    logged: &'static str,
}

#[async_trait]
impl Tool for TurnEndTool {
    fn description(&self) -> &ToolDescription {
        &self.description
    }

    async fn execute(
        &self,
        _params: &Value,
        _answers: Option<&Answers>,
        turn: &TurnView<'_>,
    ) -> ToolResult<ToolOutput> {
        info!("{} agent {} {}", self.logged, turn.situation().agent_id(), turn.agent_name());
        Ok(ToolOutput::of_turn(serde_json::json!({ "status": self.status }), turn))
    }
}

/// The tools of the component, `TURN_END_TOOLS` in their order, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    let tool = |(name, landing): &(&str, Landing)| -> Result<Arc<dyn Tool>, PromptError> {
        let description = described(
            prompts,
            NAMESPACE,
            TURN_END_KIND,
            ToolDescription {
                name: name.to_string(),
                description: String::new(),
                parameters: ToolParameters::none(),
                requires_approval: false,
                visibility: ToolVisibility::SHOWN,
                classification: None,
                presentation: Default::default(),
            },
            (),
        )?;
        let (status, logged) = match landing {
            Landing::Asleep => ("stopped", "Stopping"),
            Landing::Awake => ("silent", "Silencing"),
        };
        Ok(Arc::new(TurnEndTool { description, status, logged }))
    };
    let tools: Result<Vec<_>, _> = TURN_END_TOOLS.iter().map(tool).collect();
    Ok(FixedTools::new(tool_text(prompts, NAMESPACE, TURN_END_KIND, "description", ())?, tools?))
}

pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register_async(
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
    use crate::turn::Turn;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use serde_json::json;

    #[tokio::test]
    async fn test_stop_tool() {
        let provider = tools(&testing::prompts()).unwrap();
        let mut agent_channel_state = AgentChannelState::default();
        let turn = Turn::begun(AgentId::default(), &mut agent_channel_state);

        let result = testing::tool_named(&provider, STOP_TOOL_NAME)
            .execute(&json!({}), None, &turn.view())
            .await
            .unwrap();
        assert_eq!(result.value["status"], "stopped");
        assert!(turn.ending().is_none(), "the tool itself changes nothing of the turn");
        assert_eq!(landing_of(STOP_TOOL_NAME), Some(Landing::Asleep), "the agent sleeps");
        assert_eq!(landing_of(SILENCE_TOOL_NAME), Some(Landing::Awake), "the agent waits");
        assert_eq!(landing_of("echo"), None, "no turn-end tool");

        let names: Vec<String> =
            provider.tools().iter().map(|t| t.description().name.clone()).collect();
        assert_eq!(names, [STOP_TOOL_NAME, BYE_TOOL_NAME, SILENCE_TOOL_NAME]);
    }
}
