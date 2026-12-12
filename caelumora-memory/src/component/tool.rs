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
    tool_text, FixedTools, Tool, ToolError, ToolOutput, ToolResult,
};
use caelumora_agents::turn::Turn;
use caelumora_domain::operation::ValueSchema;
use caelumora_domain::operation::{Parameter, Parameters};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::question::GivenAnswers;
use caelumora_domain::tool::{Access, Accesses, ToolDescription, ToolVisibility};
use serde_json::Value;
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
                ToolDescription {
                    name: REMEMBER_TOOL_NAME.to_string(),
                    description: String::new(),
                    parameters: Parameters::new([Parameter::required("text")]),
                    requires_approval: false,
                    visibility: ToolVisibility::HIDDEN,
                    classification: None,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                },
                (),
            )?,
        }),
        Arc::new(UpdateMemoryTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                ToolDescription {
                    name: UPDATE_MEMORY_TOOL_NAME.to_string(),
                    description: String::new(),
                    parameters: Parameters::new([
                        Parameter::required("id").taking(ValueSchema::number()),
                        Parameter::required("text"),
                    ]),
                    requires_approval: false,
                    visibility: ToolVisibility::HIDDEN,
                    classification: None,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                },
                (),
            )?,
        }),
        Arc::new(ForgetTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                ToolDescription {
                    name: FORGET_TOOL_NAME.to_string(),
                    description: String::new(),
                    parameters: Parameters::new([
                        Parameter::required("id").taking(ValueSchema::number())
                    ]),
                    requires_approval: false,
                    visibility: ToolVisibility::HIDDEN,
                    classification: None,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                },
                (),
            )?,
        }),
        Arc::new(ReclassifyMemoryTool {
            description: described(
                prompts,
                NAMESPACE,
                AGENT_MEMORY_KIND,
                ToolDescription {
                    name: RECLASSIFY_MEMORY_TOOL_NAME.to_string(),
                    description: String::new(),
                    parameters: reclassify_parameters(prompts)?,
                    requires_approval: true,
                    visibility: ToolVisibility::HIDDEN,
                    classification: None,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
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
    description: ToolDescription,
}

#[async_trait]
impl Tool for RememberTool {
    fn description(&self) -> &ToolDescription {
        &self.description
    }

    async fn execute(
        &self,
        params: &Value,
        _answers: Option<&GivenAnswers>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let (id, change) = TurnMemory::remember(turn, text_argument(params)?).await?;
        ToolOutput::of_turn(serde_json::json!({ "status": "remembered", "id": id.0 }), turn)
            .stage(&change)
    }
}

/// `update_memory(id, text)`: changes the text of an entry that may be
/// recalled here.
#[derive(Debug)]
struct UpdateMemoryTool {
    description: ToolDescription,
}

#[async_trait]
impl Tool for UpdateMemoryTool {
    fn description(&self) -> &ToolDescription {
        &self.description
    }

    async fn execute(
        &self,
        params: &Value,
        _answers: Option<&GivenAnswers>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: MemoryId = id_argument(params)?;
        let text = text_argument(params)?;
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
    description: ToolDescription,
}

#[async_trait]
impl Tool for ForgetTool {
    fn description(&self) -> &ToolDescription {
        &self.description
    }

    async fn execute(
        &self,
        params: &Value,
        _answers: Option<&GivenAnswers>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: MemoryId = id_argument(params)?;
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
    description: ToolDescription,
}

#[async_trait]
impl Tool for ReclassifyMemoryTool {
    fn description(&self) -> &ToolDescription {
        &self.description
    }

    async fn execute(
        &self,
        params: &Value,
        _answers: Option<&GivenAnswers>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let id: MemoryId = id_argument(params)?;
        let classification = classification_argument(params)?;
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
