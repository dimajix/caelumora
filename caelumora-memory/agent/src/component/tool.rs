//! The tools of `agent_memory`: `remember`, `update_memory`, `forget` and `reclassify_memory`, each
//! a type of its own.
//!
//! Each translates a call into what `TurnMemory` does; what it answers tells only what the model
//! asked for.

use super::turn::TurnMemory;
use super::{
    knowledge_of, AGENT_MEMORY_KIND, FORGET_TOOL_NAME, MEMORY_OPERATION_NAME,
    RECLASSIFY_MEMORY_TOOL_NAME, REMEMBER_TOOL_NAME, UPDATE_MEMORY_TOOL_NAME,
};
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agent_internal::tool::NOTE_PRESENTATION;
use caelumora_agent_internal::tool::{
    classification_argument, id_argument, reclassify_parameters, text_argument, FixedTools,
    Invocation, Tool, ToolError, ToolOutput, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::operation::{described, tool_text, Operation};
use caelumora_domain::operation::{
    Access, Accesses, CallVisibility, Invokers, OperationDescription, Parameter, Parameters,
    ValueSchema,
};
use caelumora_domain::prompt_catalogue::{PromptError, PromptTexts};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_memory_domain::extension::MemoryReader;
use caelumora_memory_domain::memory::{Memory, MemoryId};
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
                OperationDescription {
                    summary: Some("Keeps something in the agent's memory.".to_string()),
                    parameters: Parameters::new([Parameter::required("text")]),
                    visibility: CallVisibility::HIDDEN,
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
                    visibility: CallVisibility::HIDDEN,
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
                    visibility: CallVisibility::HIDDEN,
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
                    visibility: CallVisibility::HIDDEN,
                    presentation: NOTE_PRESENTATION,
                    accesses: writing_memory(),
                    ..OperationDescription::new(OperationName::of_tool_name(
                        RECLASSIFY_MEMORY_TOOL_NAME,
                    ))
                },
                (),
            )?,
        }),
        Arc::new(MemoryOperation::new()),
    ];
    Ok(FixedTools::new(tool_text(prompts, NAMESPACE, AGENT_MEMORY_KIND, "description", ())?, tools))
}

/// `/memory @agent` (issues 574, 645): what the agent recalls of its memory where it is invoked,
/// as its prompt part gives it - the entries the plugin hands the work through its
/// `MemoryReader` -, each with its number, as it changes them here, classified as the entries it
/// shows and recording them as the prompt part does (`ToolOutput::of_knowledge`). A person's, never
/// its model's, which is given them anyway; seen by whoever invoked it and whoever may read the
/// agent's context (`CallVisibility::HIDDEN`, issue 651).
#[derive(Debug)]
struct MemoryOperation {
    description: OperationDescription,
}

impl MemoryOperation {
    /// The operation, as a person is told it.
    fn new() -> Self {
        let description = OperationDescription {
            summary: Some(
                "Shows what the agent recalls of its memory here: what it remembered in this and other channels and sessions, as far as it may be told here."
                    .to_string(),
            ),
            visibility: CallVisibility::HIDDEN,
            invokers: Invokers::Person,
            accesses: Accesses::Declared(vec![Access::read("memory://**")]),
            ..OperationDescription::new(OperationName::fixed(MEMORY_OPERATION_NAME))
        };
        Self { description }
    }
}

impl Operation for MemoryOperation {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for MemoryOperation {
    async fn execute(&self, _: &Invocation<'_>, turn: &Turn<'_>) -> ToolResult<ToolOutput> {
        // None where the work reaches no session or its memory cannot be read.
        let Some(memory) = turn.situation().reader::<dyn MemoryReader>().await else {
            return Err(ToolError::ExecutionFailed("the memory cannot be read here".to_string()));
        };
        let listed = Value::String(listed(turn.agent_name(), memory.recalled()));
        let knowledge = knowledge_of(&turn.situation(), &*memory);
        Ok(ToolOutput::of_knowledge(listed, knowledge, turn))
    }
}

/// What `/memory` answers of the agent `agent`, which recalls `recalled` here: each entry with its
/// number, as it changes them here.
fn listed(agent: &str, recalled: &[Memory]) -> String {
    if recalled.is_empty() {
        return format!("{agent} recalls nothing of its memory here.");
    }
    let entries: Vec<String> =
        recalled.iter().map(|entry| format!("- #{} {}", entry.id, entry.text)).collect();
    format!("What {agent} recalls of its memory here:\n{}", entries.join("\n"))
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
            serde_json::json!({
                "status": "reclassified",
                "id": id.0,
                "classification": classification.to_string(),
            }),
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
    use caelumora_agent_internal::testing::prompts_with;
    use caelumora_agent_internal::tool::ToolProvider;
    use serde_json::Value;

    /// The tools its model is offered, without the operation of a person (`/memory`).
    fn the_models() -> Vec<Arc<dyn Tool>> {
        let tools = tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap().tools();
        tools.into_iter().filter(|tool| tool.description().invokers != Invokers::Person).collect()
    }

    /// Issue 645: a person may have the agent remember, update, forget or reclassify what it
    /// remembers - its own state, which nothing else reaches -, and `/memory` is theirs alone.
    #[test]
    fn changing_the_memory_is_anyones_telling_it_a_persons() {
        for tool in tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap().tools() {
            let description = tool.description();
            let invokers = match description.tool_name() == "memory" {
                true => Invokers::Person,
                false => Invokers::Anyone,
            };
            assert_eq!(description.invokers, invokers, "{}", description.tool_name());
        }
    }

    #[test]
    fn every_entry_acted_on_is_shown_as_a_note_to_the_owner_alone() {
        assert!(the_models().iter().map(|t| t.description()).all(|t| (
            t.presentation,
            t.visibility
        ) == (
            NOTE_PRESENTATION,
            CallVisibility::HIDDEN
        )));
    }

    /// Issue 667: every call of its tools writes the agent's memory, and waits for one before it;
    /// `/memory` reads it (issue 645).
    #[test]
    fn every_tool_writes_the_agents_memory() {
        let written = Accesses::Declared(vec![Access::write("memory://**")]);
        assert!(the_models().iter().all(|tool| tool.accesses(&Value::Null) == written));
        let read = Accesses::Declared(vec![Access::read("memory://**")]);
        assert_eq!(MemoryOperation::new().accesses(&Value::Null), read);
    }
}
