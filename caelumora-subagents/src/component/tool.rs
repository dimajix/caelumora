//! The tools of `subagents` (issue 558): `start_subagent`, which starts an agent of one of the
//! personalities the component is configured with on a brief, in a thread of its own at the call -
//! not waiting for it: what comes of the brief is given to the agent to read once it is there -;
//! `ask_subagent`, which gives it more to read; and `end_subagent`, which ends it. Each acts
//! through the `SubAgentWriter` the plugin binds to the turn's work (issue 516), offered where the
//! work can start a sub-agent.

use super::{SubagentsComponent, SUBAGENTS_KIND};
use crate::extension::{SubAgentError, SubAgentWriter};
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_agents::situation::Situation;
use caelumora_agents::tool::{Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult};
use caelumora_agents::turn::Turn;
use caelumora_api::operation::{self, described, tool_text, Operation};
use caelumora_domain::channel::{ThreadId, ThreadOrigin};
use caelumora_domain::operation::{
    Invoker, OperationDescription, Parameter, ParameterKind, Parameters,
};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use caelumora_domain::value::name::Name;
use caelumora_domain::value::operation_name::OperationName;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

/// The tool that starts a sub-agent.
pub const START_SUBAGENT: &str = "start_subagent";
/// The short form a person has the agent start a sub-agent by (`/subagent`, issues 596, 645): its
/// line gives the personality as its first word, so that one whose name holds a space is started
/// by the model alone.
pub const SUBAGENT_SHORT_FORM: &str = "subagent";
/// The tool that gives a sub-agent more to read.
pub const ASK_SUBAGENT: &str = "ask_subagent";
/// The tool that ends a sub-agent.
pub const END_SUBAGENT: &str = "end_subagent";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    personality: String,
    brief: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    thread: ThreadId,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct End {
    thread: ThreadId,
}

/// What starting, asking or ending a sub-agent failed of, as whoever invoked it is told it (issue
/// 596): what they can correct - a personality, one cleared no wider, a thread, a sub-agent to end
/// first - is a parameter; what is refused whatever they do - what the kernel refused, told without
/// the rule, and a depth not allowed - a refusal; what failed a failure.
impl From<SubAgentError> for ToolError {
    fn from(error: SubAgentError) -> Self {
        let told = error.to_string();
        match error {
            SubAgentError::UnknownPersonality(_)
            | SubAgentError::ClearedWider(_)
            | SubAgentError::NoSubAgent(_)
            | SubAgentError::TooMany(_) => ToolError::InvalidParameter(told),
            SubAgentError::TooDeep(_) | SubAgentError::Forbidden(_) => {
                ToolError::PermissionDenied(told)
            }
            SubAgentError::NotWhereStarted(_)
            | SubAgentError::BriefedInTurn(_)
            | SubAgentError::Failed(_) => ToolError::ExecutionFailed(told),
        }
    }
}

/// The writer bound to the turn's work.
async fn writer(turn: &Turn<'_>) -> ToolResult<Arc<dyn SubAgentWriter>> {
    turn.writer::<dyn SubAgentWriter>()
        .await
        .ok_or_else(|| ToolError::ExecutionFailed("no sub-agent can be started here".to_string()))
}

/// `tool`, a tool of this component, described for a model by its texts from `prompts`, rendered
/// with `values` (`described`).
fn tool(
    prompts: &PromptTexts,
    tool: OperationDescription,
    values: impl Serialize,
) -> Result<OperationDescription, PromptError> {
    described(prompts, NAMESPACE, SUBAGENTS_KIND, tool, values)
}

/// The tool `start_subagent`.
#[derive(Debug)]
pub(super) struct StartSubagentTool {
    description: OperationDescription,
    /// The personalities it may start an agent of.
    personalities: Vec<Name>,
    /// What its result tells of what it did: that the sub-agent works on the brief and nothing
    /// more is needed until its answer (issue 616).
    started: String,
}

impl StartSubagentTool {
    /// The tool, starting agents of `personalities`, asked for as `requires_approval` says, its
    /// texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(
        prompts: &PromptTexts,
        personalities: Vec<Name>,
        requires_approval: bool,
    ) -> Result<Self, PromptError> {
        let parameters = Parameters::new([
            Parameter::required("personality").of_kind(ParameterKind::Personality),
            Parameter::required("brief"),
        ]);
        let names: Vec<String> = personalities.iter().map(Name::to_string).collect();
        let values = context! { personalities => names, ask => ASK_SUBAGENT, end => END_SUBAGENT };
        let description = tool(
            prompts,
            OperationDescription {
                aliases: vec![OperationName::fixed(SUBAGENT_SHORT_FORM)],
                summary: Some("Starts a sub-agent on a brief in a thread of its own.".to_string()),
                parameters,
                requires_approval,
                ..OperationDescription::new(OperationName::of_tool_name(START_SUBAGENT))
            },
            values,
        )?;
        let started = tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, "started", ())?;
        Ok(Self { description, personalities, started })
    }

    /// Its personalities as `invoker` is told them, when they named none of them: a person those
    /// their line can give (`Parameters::line_gives`) - so that one whose name holds a space is
    /// started by a model alone -, a model all of them.
    fn listed(&self, invoker: Invoker) -> String {
        let parameters = &self.description.parameters;
        let given = |name: &&Name| match invoker {
            Invoker::Person(_) => parameters.line_gives("personality", name.as_str()),
            Invoker::Model | Invoker::Agent => true,
        };
        let names: Vec<&str> = self.personalities.iter().filter(given).map(Name::as_str).collect();
        format!("the personalities to start a sub-agent of: {}", names.join(", "))
    }
}

impl Operation for StartSubagentTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for StartSubagentTool {
    fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
        let Start { personality, .. } = operation::arguments(self.description(), arguments)?;
        Ok(Some(format!("Start a sub-agent of '{personality}'")))
    }

    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Start { personality, brief } =
            operation::arguments(self.description(), invocation.arguments)?;
        let known = Name::new(&personality).is_ok_and(|named| self.personalities.contains(&named));
        if !known {
            let allowed = self.listed(invocation.invoker);
            return Err(ToolError::InvalidParameter(format!(
                "'{personality}' is none of {allowed}"
            )));
        }
        // Hung at the message whose call this is, in the thread the work happens in.
        let message = turn.calling_message().ok_or_else(|| {
            ToolError::ExecutionFailed("no message calls to hang the thread at".to_string())
        })?;
        let origin = ThreadOrigin { thread: turn.situation().thread_id(), message };
        let writer = writer(turn).await?;
        let thread = writer.start(&personality, origin, brief, turn.turn_id()).await?;
        Ok(json!({ "thread": thread, "started": self.started }).into())
    }
}

/// The tool `ask_subagent`.
#[derive(Debug)]
pub(super) struct AskSubagentTool {
    description: OperationDescription,
    /// What its result tells of what it did: that the sub-agent is given the text once it answered
    /// what it was given before, and nothing more is needed until its answer (issue 616).
    asked: String,
    /// Why a call in the turn that gave the sub-agent a brief is refused: its answer cannot come
    /// before the turn ends (issue 616).
    briefed_already: String,
    /// Why a call in another thread than the one the sub-agent was started in is refused (issue
    /// 690).
    not_where_started: String,
}

impl AskSubagentTool {
    /// The tool, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let parameters =
            Parameters::new([Parameter::required("thread"), Parameter::required("text")]);
        let values = context! { start => START_SUBAGENT };
        let description = tool(
            prompts,
            OperationDescription {
                summary: Some("Asks a sub-agent the agent started a further question.".to_string()),
                parameters,
                ..OperationDescription::new(OperationName::of_tool_name(ASK_SUBAGENT))
            },
            values,
        )?;
        let asked = tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, "asked", ())?;
        let briefed_already = tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, "briefed_already", ())?;
        let not_where_started =
            tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, "not_where_started", ())?;
        Ok(Self { description, asked, briefed_already, not_where_started })
    }
}

impl Operation for AskSubagentTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for AskSubagentTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let Ask { thread, text } = operation::arguments(self.description(), invocation.arguments)?;
        // Never answered within the turn: the answer is given to read between turns, so that the
        // kernel refuses a second brief from it - told the model with what to do instead.
        let from = turn.situation().thread_id();
        let asking = writer(turn).await?.ask(thread, text, from, turn.turn_id()).await;
        asking.map_err(|error| match error {
            SubAgentError::BriefedInTurn(_) => {
                ToolError::ExecutionFailed(self.briefed_already.clone())
            }
            SubAgentError::NotWhereStarted(_) => {
                ToolError::ExecutionFailed(self.not_where_started.clone())
            }
            other => other.into(),
        })?;
        Ok(json!({ "thread": thread, "asked": self.asked }).into())
    }
}

/// The tool `end_subagent`.
#[derive(Debug)]
pub(super) struct EndSubagentTool {
    description: OperationDescription,
    /// What its result tells of what it did: that the sub-agent is let go and its thread closed
    /// (issue 616).
    ended: String,
    /// Why a call in another thread than the one the sub-agent was started in is refused (issue
    /// 690).
    not_where_started: String,
}

impl EndSubagentTool {
    /// The tool, its texts from `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of its texts cannot be had.
    pub(super) fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let parameters = Parameters::new([Parameter::required("thread")]);
        let values = context! { start => START_SUBAGENT };
        let description = tool(
            prompts,
            OperationDescription {
                summary: Some("Ends a sub-agent the agent started.".to_string()),
                parameters,
                ..OperationDescription::new(OperationName::of_tool_name(END_SUBAGENT))
            },
            values,
        )?;
        let ended = tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, "ended", ())?;
        let not_where_started =
            tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, "not_where_started", ())?;
        Ok(Self { description, ended, not_where_started })
    }
}

impl Operation for EndSubagentTool {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for EndSubagentTool {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let End { thread } = operation::arguments(self.description(), invocation.arguments)?;
        let from = turn.situation().thread_id();
        let ending = writer(turn).await?.end(thread, from).await;
        ending.map_err(|error| match error {
            SubAgentError::NotWhereStarted(_) => {
                ToolError::ExecutionFailed(self.not_where_started.clone())
            }
            other => other.into(),
        })?;
        Ok(json!({ "thread": thread, "ended": self.ended }).into())
    }
}

#[async_trait]
impl ToolProvider for SubagentsComponent {
    fn description(&self) -> String {
        self.description.clone()
    }

    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        self.tools.clone()
    }

    /// Its tools where the work can start a sub-agent: where its session runs (issue 558).
    async fn offered(&self, situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
        if !situation.has_writer::<dyn SubAgentWriter>().await {
            return Err("no sub-agent can be started here".to_string());
        }
        Ok(self.tools())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PROMPTS;
    use caelumora_agents::testing::prompts_with;
    use caelumora_domain::user::UserId;

    /// Issue 645: a model is told every personality it may start a sub-agent of, a person only
    /// those their line can give - not one whose name holds a space (step 1 of the issue).
    #[test]
    fn a_model_is_told_every_personality_and_a_person_those_a_line_gives() {
        let names = ["researcher", "research assistant"].map(|name| Name::new(name).unwrap());
        let tool = StartSubagentTool::new(&prompts_with(NAMESPACE, PROMPTS), names.to_vec(), false)
            .expect("its texts are there");
        let model = tool.listed(Invoker::Model);
        assert!(model.ends_with("researcher, research assistant"), "{model}");
        let person = tool.listed(Invoker::Person(UserId::new()));
        assert!(person.ends_with(": researcher"), "{person}");
    }
}
