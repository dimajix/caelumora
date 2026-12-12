//! The tools of `agent_memory`: `remember`, `update_memory`, `forget` and
//! `reclassify_memory`, each a type of its own (issue 584), translating a call into what
//! `TurnMemory` does; what they answer tells only what the model asked for.

use super::turn::TurnMemory;
use super::{
    AGENT_MEMORY_KIND, FORGET_TOOL_NAME, RECLASSIFY_MEMORY_TOOL_NAME, REMEMBER_TOOL_NAME,
    UPDATE_MEMORY_TOOL_NAME,
};
use crate::memory::MemoryId;
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agents::tool::NOTE_PRESENTATION;
use caelumora_agents::tool::{
    classification_argument, described, id_argument, reclassify_parameters, text_argument,
    tool_text, FixedTools, Invocation, Tool, ToolError, ToolOutput, ToolResult,
};
use caelumora_agents::turn::Turn;
use caelumora_api::operation::Operation;
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::operation::ValueSchema;
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::tool::{Access, Accesses, ToolVisibility};
use caelumora_domain::value::operation_name::OperationName;
use std::sync::Arc;

/// The tools of the component, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of them cannot be had.
pub(super) fn tools(prompts: &PromptTexts) -> Result<FixedTools, PromptError> {
    let tools: Vec<Arc<dyn Tool>> = vec![
        Arc::new(RememberTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                OperationDescription {
                    summary: Some("Keeps something in the agent's memory.".to_string()),
                    parameters: Parameters::new([Parameter::required("text")]),
                    visibility: ToolVisibility::HIDDEN,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                    ..OperationDescription::new(OperationName::of_tool_name(REMEMBER_TOOL_NAME))
                },
                (),
            )?,
        }),
        Arc::new(UpdateMemoryTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                OperationDescription {
                    summary: Some("Rewrites an entry of the agent's memory.".to_string()),
                    parameters: Parameters::new([
                        Parameter::required("id").taking(ValueSchema::number()),
                        Parameter::required("text"),
                    ]),
                    visibility: ToolVisibility::HIDDEN,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                    ..OperationDescription::new(OperationName::of_tool_name(
                        UPDATE_MEMORY_TOOL_NAME,
                    ))
                },
                (),
            )?,
        }),
        Arc::new(ForgetTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                OperationDescription {
                    summary: Some("Forgets an entry of the agent's memory.".to_string()),
                    parameters: Parameters::new([
                        Parameter::required("id").taking(ValueSchema::number())
                    ]),
                    visibility: ToolVisibility::HIDDEN,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                    ..OperationDescription::new(OperationName::of_tool_name(FORGET_TOOL_NAME))
                },
                (),
            )?,
        }),
        Arc::new(ReclassifyMemoryTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                OperationDescription {
                    summary: Some(
                        "Changes how sensitive an entry of the agent's memory is.".to_string(),
                    ),
                    parameters: reclassify_parameters(prompts)?,
                    requires_approval: true,
                    visibility: ToolVisibility::HIDDEN,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                    ..OperationDescription::new(OperationName::of_tool_name(
                        RECLASSIFY_MEMORY_TOOL_NAME,
                    ))
                },
                (),
            )?,
        }),
    ];
    Ok(FixedTools::new(tool_text(prompts, NAMESPACE, AGENT_MEMORY_KIND, "description", ())?, tools))
}

/// `remember(text)`: remembers `text`, taken over when the turn
/// completes.
#[derive(Debug)]
struct RememberTool {
    description: OperationDescription,
}

impl Operation for RememberTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for RememberTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (id, change) =
            TurnMemory::remember(turn, text_argument(self.description(), invocation.arguments)?)
                .await?;
        ToolOutput::of_turn(serde_json::json!({ "status": "remembered", "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `update_memory(id, text)`: changes the text of an entry that may be
/// recalled here.
#[derive(Debug)]
struct UpdateMemoryTool {
    description: OperationDescription,
}

impl Operation for UpdateMemoryTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for UpdateMemoryTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: MemoryId = id_argument(self.description(), invocation.arguments)?;
        let text = text_argument(self.description(), invocation.arguments)?;
        let Some(change) = TurnMemory::update(turn, id, text).await? else {
            return Err(ToolError::InvalidParameter(format!(
                "you remember nothing numbered {id} here"
            )));
        };
        ToolOutput::of_turn(serde_json::json!({ "status": "updated", "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `forget(id)`: forgets an entry that may be recalled here.
#[derive(Debug)]
struct ForgetTool {
    description: OperationDescription,
}

impl Operation for ForgetTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ForgetTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: MemoryId = id_argument(self.description(), invocation.arguments)?;
        let Some(change) = TurnMemory::forget(turn, id).await? else {
            return Err(ToolError::InvalidParameter(format!(
                "you remember nothing numbered {id} here"
            )));
        };
        ToolOutput::of_turn(serde_json::json!({ "status": "forgotten", "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `reclassify_memory(id, level, compartments?)`: reclassifies an entry
/// that may be recalled here, as the policy allows.
#[derive(Debug)]
struct ReclassifyMemoryTool {
    description: OperationDescription,
}

impl Operation for ReclassifyMemoryTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for ReclassifyMemoryTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: MemoryId = id_argument(self.description(), invocation.arguments)?;
        let classification = classification_argument(self.description(), invocation.arguments)?;
        let change = TurnMemory::reclassify(turn, id, classification.clone()).await?;
        ToolOutput::of_turn(
            serde_json::json!({ "status": "reclassified", "id": id.0, "classification": classification.to_string() }),
            turn,
        )
        .stage(&change)
    }
}

/// What a call of one of its tools touches (issue 667): the agent's memory, which it writes.
fn writing_memory() -> Accesses {
    Accesses::Declared(vec![Access::write("memory://**")])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PROMPTS;
    use caelumora_agents::testing::prompts_with;
    use caelumora_agents::tool::ToolProvider;
    use serde_json::Value;

    #[test]
    fn every_entry_acted_on_is_shown_as_a_note_to_the_owner_alone() {
        let tools = tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap().tools();
        assert!(
            tools
                .iter()
                .map(|t| t.description())
                .all(|t| (t.presentation, t.visibility)
                    == (NOTE_PRESENTATION, ToolVisibility::HIDDEN))
        );
    }

    /// Issue 667: every call of its tools writes the agent's memory, and waits for one before it.
    #[test]
    fn every_tool_writes_the_agents_memory() {
        let tools = tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap().tools();
        let written = Accesses::Declared(vec![Access::write("memory://**")]);
        assert!(tools.iter().all(|tool| tool.accesses(&Value::Null) == written));
    }
}
