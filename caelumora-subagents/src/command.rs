//! The operations on sub-agents (issue 690): `start subagent` - its short form `subagent` -, `ask
//! subagent` and `end subagent`, commands of the session's component `subagents`, which a person
//! gives as commands and an agent's model through `session_operations`, each carried out for its
//! giver (`SubAgents`). A person's start and ask are recorded as their call, at which what they
//! gave hangs (`CommandContext::record_call`); a model's its turn records.

use crate::giver::{SubAgent, SubAgentError, SubAgents, SubAgentsConfig};
use crate::NAMESPACE;
use async_trait::async_trait;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::component::{
    ComponentError, ComponentFacets, ComponentKind, ComponentResult, Params,
};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::{arguments, described, tool_text, Operation};
use caelumora_domain::channel::{ThreadId, ThreadOrigin};
use caelumora_domain::command::CommandOutput;
use caelumora_domain::operation::{
    CallPresentation, Invoker, OperationDescription, Parameter, ParameterKind, Parameters,
};
use caelumora_domain::prompt_catalogue::{context, PromptCatalogue, PromptError, PromptTexts};
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_kernel::agent::AgentManager;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::command::{
    CallRecord, ChannelCommand, CommandContext, CommandProvider,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// The kind of the session's component that brings the operations on sub-agents, and the path of
/// their texts in the catalogue.
pub const SUBAGENTS_KIND: &str = "subagents";
/// The operation that starts a sub-agent.
pub const START_SUBAGENT: &str = "start subagent";
/// The short form a person starts a sub-agent by (`/subagent`, issues 596, 690): its line gives the
/// personality as its first word, so that one whose name holds a space is started by a model alone.
pub const SUBAGENT_SHORT_FORM: &str = "subagent";
/// The operation that gives a sub-agent more to read.
pub const ASK_SUBAGENT: &str = "ask subagent";
/// The operation that ends a sub-agent.
pub const END_SUBAGENT: &str = "end subagent";
/// How the calls of the three are presented (issue 690): a frontend tells a person of a sub-agent
/// started, asked or ended in a sentence of its own, built of the result's JSON - its name and its
/// thread -, not in the words the model is told.
pub const PRESENTATION: CallPresentation = CallPresentation::new("subagent");

/// What was done with a sub-agent (issue 690), and what its model is told to do meanwhile, as the
/// catalogue words it (issue 616): under its key - `started`, `asked`, `ended` - in an operation's
/// result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Done {
    Started(String),
    Asked(String),
    Ended(String),
}

/// What an operation on sub-agents told of what it did (issue 690), to a person and a model alike:
/// `{ "subagent", "thread", "started" | "asked" | "ended" }` - the sub-agent's name, the thread
/// that owns it, and what was done, with what its model is told. Written by the operations, read
/// back by a frontend to tell a person in a sentence of its own, not in the model's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubAgentTold {
    #[serde(rename = "subagent")]
    pub name: Name,
    pub thread: ThreadId,
    #[serde(flatten)]
    pub done: Done,
}

impl SubAgentTold {
    /// What the result of a call presented `subagent` that succeeded tells; none of another, or
    /// one that cannot be read.
    pub fn of_result(result: &ToolCallResult) -> Option<Self> {
        let told = result.presentation == PRESENTATION && result.status.is_ok();
        told.then(|| serde_json::from_str(&result.content).ok()).flatten()
    }
}

/// What the component is configured with.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubAgentsParams {
    /// The names of the personalities a sub-agent may be of in the session, one at least (issue
    /// 690): for everyone in it, persons and agents alike.
    personalities: Vec<Name>,
}

impl Params for SubAgentsParams {
    fn check(&self) -> ComponentResult<()> {
        if self.personalities.is_empty() {
            let wanted = "personalities: a personality to start sub-agents of, at least";
            return Err(ComponentError::InvalidConfig(wanted.to_string()));
        }
        Ok(())
    }
}

/// The texts of the operations: what they tell of what they did, and why they were refused where a
/// model is to be told what to do instead, as the catalogue words it (issue 616).
#[derive(Debug, Clone)]
struct Texts {
    /// That the sub-agent works on the brief, and nothing more is needed until its answer.
    started: String,
    /// That the sub-agent is given the brief once it answered what it was given before.
    asked: String,
    /// That the sub-agent is let go and its thread closed.
    ended: String,
    /// Why the turn that gave a sub-agent a brief gives it none more (issue 616).
    briefed_already: String,
    /// Why a sub-agent is asked or ended only from where it was started (issue 690).
    not_where_started: String,
}

impl Texts {
    /// The texts of `prompts`.
    ///
    /// # Errors
    /// `PromptError` if one of them cannot be had.
    fn new(prompts: &PromptTexts) -> Result<Self, PromptError> {
        let text = |key| tool_text(prompts, NAMESPACE, SUBAGENTS_KIND, key, ());
        Ok(Self {
            started: text("started")?,
            asked: text("asked")?,
            ended: text("ended")?,
            briefed_already: text("briefed_already")?,
            not_where_started: text("not_where_started")?,
        })
    }

    /// What `command` failed of, `error`, as whoever invoked it is told it (issue 596): what they
    /// can correct - a personality, one cleared no wider, a sub-agent, one to end first - is an
    /// argument; what is refused whatever they do - what the kernel refused, told without the
    /// rule, and a depth not allowed - a refusal; what failed a failure, a brief in the turn that
    /// gave one and a thread other than where it was started told with what to do instead.
    fn refusal(&self, command: &str, error: SubAgentError) -> CommandError {
        let command = command.to_string();
        let reason = error.to_string();
        match error {
            SubAgentError::UnknownPersonality(_)
            | SubAgentError::ClearedWider(_)
            | SubAgentError::NoSubAgent(_)
            | SubAgentError::TooMany(_) => CommandError::InvalidArguments { command, reason },
            SubAgentError::TooDeep(_) | SubAgentError::Forbidden(_) => {
                CommandError::PermissionDenied { command, reason }
            }
            SubAgentError::BriefedInTurn(_) => {
                CommandError::Failed { command, reason: self.briefed_already.clone() }
            }
            SubAgentError::NotWhereStarted(_) => {
                CommandError::Failed { command, reason: self.not_where_started.clone() }
            }
            SubAgentError::Failed(_) => CommandError::Failed { command, reason },
        }
    }
}

/// The sub-agents of whoever issued `command` in `context`, made and deleted by `agents`, within
/// `limits`.
///
/// # Errors
/// `CommandError::Failed` if the channel belongs to no running session.
fn giver(
    context: &CommandContext<'_>,
    command: &str,
    agents: &Arc<AgentManager>,
    limits: SubAgentsConfig,
) -> CommandResult<SubAgents> {
    let views = context.views(command)?;
    let session = context.session_loop(command)?;
    Ok(SubAgents::new(views, session, context.channel_loop().id(), Arc::clone(agents), limits))
}

/// What an operation tells of what it did with `sub_agent`, `done`, to a person and a model alike
/// (`SubAgentTold`).
fn told_of(sub_agent: &SubAgent, done: Done) -> String {
    let told = SubAgentTold { name: sub_agent.name.clone(), thread: sub_agent.thread, done };
    serde_json::to_string(&told).unwrap_or_default()
}

/// What `call` - recorded as its command began - came to, `outcome`, classified as the channel of
/// `context`, as `CallRecord::ended` answers it: by the recorded call alone, a person's; what it
/// told, or how it failed, a model's.
///
/// # Errors
/// As `CallRecord::ended`.
async fn answered(
    call: CallRecord,
    outcome: CommandResult<String>,
    context: &CommandContext<'_>,
) -> CommandResult<CommandOutput> {
    let classification = context.channel_loop().classification();
    call.ended(outcome.map(|told| (told, classification))).await
}

/// `operation`, described for a model by its texts from `prompts`, rendered with the names a model
/// calls the operations by and `personalities` (`described`).
fn operation(
    prompts: &PromptTexts,
    operation: OperationDescription,
    personalities: &[Name],
) -> Result<OperationDescription, PromptError> {
    let tool = |name| OperationDescription::new(OperationName::fixed(name)).tool_name();
    let names: Vec<String> = personalities.iter().map(Name::to_string).collect();
    let values = context! {
        personalities => names,
        start => tool(START_SUBAGENT),
        ask => tool(ASK_SUBAGENT),
        end => tool(END_SUBAGENT),
    };
    described(prompts, NAMESPACE, SUBAGENTS_KIND, operation, values)
}

/// `start subagent`: starts a sub-agent of one of the session's personalities on a brief, in a
/// thread of its own at the call, not waiting for it - what comes of the brief is given back to
/// its giver to read where the thread was opened.
#[derive(Debug)]
struct StartSubAgent {
    description: OperationDescription,
    /// The personalities it may start an agent of.
    personalities: Vec<Name>,
    agents: Arc<AgentManager>,
    limits: SubAgentsConfig,
    texts: Texts,
}

impl StartSubAgent {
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

    /// Starts a sub-agent of the personality `args` names - one the component lists - on the
    /// brief, its thread hung at the message that carries the call, in the thread it was issued
    /// in: what it tells of it.
    ///
    /// # Errors
    /// As `execute`.
    async fn start(&self, args: &Value, context: &CommandContext<'_>) -> CommandResult<String> {
        #[derive(Deserialize)]
        struct Start {
            personality: String,
            brief: String,
        }
        let Start { personality, brief } = arguments(self.description(), args)?;
        let known = Name::new(&personality).is_ok_and(|named| self.personalities.contains(&named));
        if !known {
            let allowed = self.listed(context.invoker());
            return Err(CommandError::InvalidArguments {
                command: START_SUBAGENT.to_string(),
                reason: format!("'{personality}' is none of {allowed}"),
            });
        }
        let giver = giver(context, START_SUBAGENT, &self.agents, self.limits)?;
        let origin = ThreadOrigin { thread: context.thread(), message: context.calling_message() };
        let starting = giver.start(&personality, origin, brief, context.turn()).await;
        let sub_agent = starting.map_err(|e| self.texts.refusal(START_SUBAGENT, e))?;
        Ok(told_of(&sub_agent, Done::Started(self.texts.started.clone())))
    }
}

impl Operation for StartSubAgent {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl ChannelCommand for StartSubAgent {
    /// Starts a sub-agent of the personality `args` names on the brief, its call recorded as it
    /// begins and its result once known (`CommandContext::record_call`): a person's, at which the
    /// thread hangs, and which answers her alone, how it failed too (`CallRecord::ended`).
    ///
    /// # Errors
    /// Of a model's call: `CommandError::InvalidArguments` for a personality not listed or not
    /// found, or one cleared wider than the giver, or a tree as full as allowed; `PermissionDenied`
    /// for a depth not allowed or what the kernel refused; `Failed` otherwise. Of a person's, what
    /// `record_call` refuses alone.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let call = context.record_call(START_SUBAGENT, self.description.call(args.clone())).await?;
        answered(call, self.start(args, context).await, context).await
    }
}

/// `ask subagent`: gives a sub-agent its giver started more to read, from the thread it was
/// started in; what it answers is given back there, on its own.
#[derive(Debug)]
struct AskSubAgent {
    description: OperationDescription,
    agents: Arc<AgentManager>,
    limits: SubAgentsConfig,
    texts: Texts,
}

impl AskSubAgent {
    /// Gives the sub-agent `args` names - by its name or its thread - the brief, from the thread it
    /// is issued in, given by the model's turn where a model gives it: what it tells of it.
    ///
    /// # Errors
    /// As `execute`.
    async fn ask(&self, args: &Value, context: &CommandContext<'_>) -> CommandResult<String> {
        #[derive(Deserialize)]
        struct Ask {
            subagent: String,
            brief: String,
        }
        let Ask { subagent, brief } = arguments(self.description(), args)?;
        let refused = |e| self.texts.refusal(ASK_SUBAGENT, e);
        let giver = giver(context, ASK_SUBAGENT, &self.agents, self.limits)?;
        let sub_agent = giver.named(&subagent).await.map_err(refused)?;
        let from = ThreadOrigin { thread: context.thread(), message: context.calling_message() };
        let asking = giver.ask(&sub_agent, brief, from, context.turn()).await;
        asking.map_err(refused)?;
        Ok(told_of(&sub_agent, Done::Asked(self.texts.asked.clone())))
    }
}

impl Operation for AskSubAgent {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl ChannelCommand for AskSubAgent {
    /// Gives the sub-agent `args` names the brief, its call recorded as it begins and its result
    /// once known (`CommandContext::record_call`), which answers a person alone, how it failed too
    /// (`CallRecord::ended`).
    ///
    /// # Errors
    /// Of a model's call: `CommandError::InvalidArguments` for none of the giver's; `Failed` for
    /// one asked from another thread than it was started in, or in the turn that gave it a brief,
    /// or what failed; `PermissionDenied` for what the kernel refused. Of a person's, what
    /// `record_call` refuses alone.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let call = context.record_call(ASK_SUBAGENT, self.description.call(args.clone())).await?;
        answered(call, self.ask(args, context).await, context).await
    }
}

/// `end subagent`: ends a sub-agent its giver started, from the thread it was started in - let go,
/// its thread closed.
#[derive(Debug)]
struct EndSubAgent {
    description: OperationDescription,
    agents: Arc<AgentManager>,
    limits: SubAgentsConfig,
    texts: Texts,
}

impl EndSubAgent {
    /// Ends the sub-agent `args` names - by its name or its thread -, from the thread it is issued
    /// in: what it tells of it.
    ///
    /// # Errors
    /// As `execute`.
    async fn end(&self, args: &Value, context: &CommandContext<'_>) -> CommandResult<String> {
        #[derive(Deserialize)]
        struct End {
            subagent: String,
        }
        let End { subagent } = arguments(self.description(), args)?;
        let refused = |e| self.texts.refusal(END_SUBAGENT, e);
        let giver = giver(context, END_SUBAGENT, &self.agents, self.limits)?;
        let sub_agent = giver.named(&subagent).await.map_err(refused)?;
        giver.end(&sub_agent, context.thread()).await.map_err(refused)?;
        Ok(told_of(&sub_agent, Done::Ended(self.texts.ended.clone())))
    }
}

impl Operation for EndSubAgent {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl ChannelCommand for EndSubAgent {
    /// Ends the sub-agent `args` names, its call recorded as it begins and its result once known
    /// (`CommandContext::record_call`), which answers a person alone, how it failed too
    /// (`CallRecord::ended`).
    ///
    /// # Errors
    /// Of a model's call: `CommandError::InvalidArguments` for none of the giver's; `Failed` for
    /// one ended from another thread than it was started in, or what failed; `PermissionDenied`
    /// for what the kernel refused. Of a person's, what `record_call` refuses alone.
    async fn execute(
        &self,
        args: &Value,
        context: &CommandContext<'_>,
    ) -> CommandResult<CommandOutput> {
        let call = context.record_call(END_SUBAGENT, self.description.call(args.clone())).await?;
        answered(call, self.end(args, context).await, context).await
    }
}

/// The three operations, starting sub-agents of `personalities` made and deleted by `agents`
/// within `limits`, their texts from `prompts`.
///
/// # Errors
/// `PromptError` if one of their texts cannot be had.
fn commands(
    prompts: &PromptTexts,
    personalities: Vec<Name>,
    agents: &Arc<AgentManager>,
    limits: SubAgentsConfig,
) -> Result<Vec<Arc<dyn ChannelCommand>>, PromptError> {
    let texts = Texts::new(prompts)?;
    let subagent = || Parameter::required("subagent").of_kind(ParameterKind::Agent);
    let start = OperationDescription {
        aliases: vec![OperationName::fixed(SUBAGENT_SHORT_FORM)],
        summary: Some("Starts a sub-agent on a brief, in a thread of its own.".to_string()),
        parameters: Parameters::new([
            Parameter::required("personality").of_kind(ParameterKind::Personality),
            Parameter::required("brief"),
        ]),
        presentation: PRESENTATION,
        ..OperationDescription::new(OperationName::fixed(START_SUBAGENT))
    };
    let ask = OperationDescription {
        summary: Some("Gives a sub-agent you started more to read.".to_string()),
        parameters: Parameters::new([subagent(), Parameter::required("brief")]),
        presentation: PRESENTATION,
        ..OperationDescription::new(OperationName::fixed(ASK_SUBAGENT))
    };
    let end = OperationDescription {
        summary: Some("Ends a sub-agent you started.".to_string()),
        parameters: Parameters::new([subagent()]),
        presentation: PRESENTATION,
        ..OperationDescription::new(OperationName::fixed(END_SUBAGENT))
    };
    Ok(vec![
        Arc::new(StartSubAgent {
            description: operation(prompts, start, &personalities)?,
            personalities: personalities.clone(),
            agents: Arc::clone(agents),
            limits,
            texts: texts.clone(),
        }),
        Arc::new(AskSubAgent {
            description: operation(prompts, ask, &personalities)?,
            agents: Arc::clone(agents),
            limits,
            texts: texts.clone(),
        }),
        Arc::new(EndSubAgent {
            description: operation(prompts, end, &personalities)?,
            agents: Arc::clone(agents),
            limits,
            texts,
        }),
    ])
}

/// Registers the kind `subagents` with `registry`: a session's component that brings the
/// operations on sub-agents, starting them within `limits` by the kernel's agents' manager, their
/// texts from the catalogue in its default variant - built once for the session, not for a model.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register(
    registry: &mut ComponentRegistry,
    limits: SubAgentsConfig,
) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new(SUBAGENTS_KIND)
            .params::<SubAgentsParams>()
            .uses::<PromptCatalogue>()
            .uses::<AgentManager>()
            .provides::<dyn CommandProvider>(),
        move |descriptor, context| {
            let SubAgentsParams { personalities } = SubAgentsParams::read(&descriptor.params)?;
            let catalogue = Arc::clone(context.service::<PromptCatalogue>()?);
            let prompts = PromptTexts::new(catalogue, None);
            let agents = context.service::<AgentManager>()?;
            let commands = commands(&prompts, personalities, agents, limits)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn CommandProvider>(Arc::new(commands));
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::operation::CallPresentation;
    use caelumora_domain::tool::ToolResultStatus;
    use serde_json::json;

    /// Issue 690: what an operation tells of a sub-agent is the agreed object - its name, its
    /// thread, and the text under what was done -, read back as it was written from the result of
    /// a call presented so that succeeded, and from no other.
    #[test]
    fn what_is_told_of_a_sub_agent_is_read_back_as_written() {
        let told = SubAgentTold {
            name: Name::new("curious-researcher").unwrap(),
            thread: ThreadId::new(),
            done: Done::Asked("For the model.".to_string()),
        };
        let written = serde_json::to_value(&told).unwrap();
        let thread = told.thread.to_string();
        let agreed = json!({
            "subagent": "curious-researcher",
            "thread": thread,
            "asked": "For the model.",
        });
        assert_eq!(written, agreed);
        let presented = OperationDescription {
            presentation: PRESENTATION,
            ..OperationDescription::new(OperationName::fixed(ASK_SUBAGENT))
        };
        let call = presented.call(json!({}));
        let result = |status, content: &str| {
            let classification = Classification::CHANNEL_DEFAULT;
            ToolCallResult::of(&call, status, content.to_string(), classification)
        };
        let told_back =
            SubAgentTold::of_result(&result(ToolResultStatus::Ok, &written.to_string()));
        assert_eq!(told_back, Some(told), "read back");
        let undone = result(ToolResultStatus::Ok, "{\"subagent\": \"x\"}");
        assert_eq!(SubAgentTold::of_result(&undone), None, "nothing done");
        let failed = result(ToolResultStatus::Failed, &written.to_string());
        assert_eq!(SubAgentTold::of_result(&failed), None, "nor of a call that failed");
        let other = ToolCallResult {
            presentation: CallPresentation::DEFAULT,
            ..result(ToolResultStatus::Ok, &written.to_string())
        };
        assert_eq!(SubAgentTold::of_result(&other), None, "nor of another presentation");
    }
}
