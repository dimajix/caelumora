//! What runs an agent's tool calls (`ToolExecutor`, issues 127, 280): with the tools of its
//! providers, and with the checks the kernel keeps to itself.

use crate::tool::error::not_kept;
use crate::tool::providers::ToolProviders;
use crate::tool::result::{
    forbidden_result, interruption_result, unrun_result, unsuccessful_result, withheld_result,
};
use crate::tool::{
    successful_result, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult,
};
use crate::turn::{Turn, TurnChanges};
use caelumora_agent_body::actor::Interruption;
use caelumora_agent_body::situation::Situation;
use caelumora_api::command::read_arguments;
use caelumora_api::component::{ComponentImpl, ComponentResult};
use caelumora_api::runtime::CallPermit;
use caelumora_domain::approval::{Approval, ApprovalDecision, ToolMatcher};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::ContentRef;
use caelumora_domain::course::Unrun;
use caelumora_domain::operation::{Invoker, OperationDescription, ToldApart};
use caelumora_domain::question::{GivenAnswers, Questions};
use caelumora_domain::tool::{
    ToolCall, ToolCallResult, ToolCallState, ToolContent, ToolResultStatus, ToolSet,
};
use caelumora_domain::user::UserId;
use caelumora_domain::value::operation_name::OperationName;
use chrono::Utc;
use serde_json::Value;
use std::future::Future;
use std::iter;
use std::sync::Arc;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

/// What other calls are like `call`, as its `tool` says (issue 13); `None` where that is no rule a
/// person could keep (`ToolMatcher::check`, issue 400), nor for a person's invocation: the card is
/// the same for every approver, and only the invoker's own rule could answer it
/// (`Asked::may_be_answered_by_a_rule_of`, issue 645) - a rare case, not offered.
fn suggested(tool: &dyn Tool, call: &ToolCall) -> Option<ToolMatcher> {
    if matches!(call.invoker, Invoker::Person(_)) {
        return None;
    }
    let matcher = tool.matcher(&call.arguments);
    matcher.check().is_ok().then_some(matcher)
}

/// What the kernel's policy of calls leaves of a call it admitted (`CallPermit`, issue 645): agreed
/// to by the person who invoked it, put to a person - explicitly where a rule of a place asks -, or
/// asked of nobody.
enum Decided {
    Agreed(ApprovalDecision),
    Asked { explicit: bool },
    Unasked,
}

/// Runs an agent's tool calls with the tools of its components' providers (`ToolProviders`), and
/// has the kernel decide what is the kernel's (issues 127, 133, 280, 516): only an agent calls
/// tools, and only what the kernel admits (`WorkRuntime::admit_tool_call`) - the policy
/// (`CallTool`), asked once before a call is put up for approval (`admit`), the rules of the
/// places the agent works in (issue 13), the system's, its session's and its channel's, as they
/// stand, and whether a user is asked, and could be: a rule that denies refuses a call as the
/// policy does, before anyone is asked and again when it is run (`WorkRuntime::rule_denying`), and
/// a rule that asks puts the call to a person for a decision of their own, whatever its tool
/// says, or has it denied at once where its channel has no approver. And the result the model is
/// given is made here, the one place: what the tool gave, or what went wrong and what to do next
/// (issue 15), classified - as the tool classified it, else as the tool is configured, else as
/// the channel - and withheld if that may not flow into the channel
/// (`WorkRuntime::may_publish`), before the model sees it. A tool only ever sees permitted calls,
/// and never decides what the model is told. It is no component: how a call runs is its tool's
/// business (issue 280), and what is checked is never the choice of whoever may write a
/// personality.
#[derive(Debug)]
pub struct ToolExecutor {
    providers: ToolProviders,
}

impl ToolExecutor {
    /// An executor for the tools of `providers`, in the order of the configuration: guarded, call
    /// by call, by what the kernel decides in the name of the call's work (`WorkRuntime`, issues
    /// 516, 644) - the policy and the rules of the system (`AppConfig::approvals`), of the agent's
    /// session and of its channel (issue 13) -, which puts the questions of its calls to the users
    /// of its channel (issues 371, 374) and keeps what its tools give their model (issue 512).
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if two providers have a tool of the
    /// same name (`ToolProviders::new`).
    pub(crate) fn new(providers: Vec<ComponentImpl<dyn ToolProvider>>) -> ComponentResult<Self> {
        Ok(Self { providers: ToolProviders::new(providers)? })
    }

    /// What `call` asks before it runs, as its `tool` says, checked and put to
    /// the users of the channel (issue 165) - the agent's owner and whoever
    /// caused the call as the context of `turn` names them (issues 255,
    /// 341). Every error is the call's: it cannot be asked.
    fn questions(
        &self,
        tool: &dyn Tool,
        call: &ToolCall,
        turn: &Turn<'_>,
    ) -> ToolResult<Option<Questions>> {
        let Some(questions) = tool.questions(&call.arguments)? else { return Ok(None) };
        questions.check().map_err(|e| ToolError::InvalidParameter(e.to_string()))?;
        let addressed = turn
            .work_runtime()
            .address_questions(questions)
            .ok_or_else(|| ToolError::ExecutionFailed("the channel does not run".to_string()))?;
        addressed.map(Some).map_err(|e| ToolError::InvalidParameter(e.to_string()))
    }

    /// The tool `call` names, as its turn was offered its tools (issues 137, 180, 645) - a model's
    /// call as its turn began with them, a person's as its call turn was offered what they may
    /// invoke (`invoked`) -: found in the very set that offered it, as its provider's tools are
    /// now (`ToolProviders::find`), so that what is checked of the call is checked of the tool
    /// that runs it. `None` where it was not offered - a tool of a set withheld in the turn's
    /// channel, or of none, is not called by name, nor one its invoker may not invoke
    /// (`Invokers`) -, or is gone since: answered as a call of an unknown tool, before the kernel
    /// is asked anything of it.
    fn offered(&self, call: &ToolCall, turn: &Turn<'_>) -> Option<Arc<dyn Tool>> {
        self.offering(turn.situation().tool_sets(), &call.function_name, &call.invoker)
    }

    /// The tool `name` (`OperationDescription::tool_name`) of the set of `sets` that offers it, as
    /// its provider's tools are now (`ToolProviders::find`), where `invoker` may invoke it: the one
    /// lookup of a call's tool, of a model's and of a person's alike.
    fn offering(&self, sets: &[ToolSet], name: &str, invoker: &Invoker) -> Option<Arc<dyn Tool>> {
        let offers = |set: &&ToolSet| set.tools.iter().any(|t| t.is_tool_named(name));
        let set = sets.iter().find(offers)?;
        let tool = self.providers.find(&set.name, name)?;
        tool.description().invokers.admits(invoker).then_some(tool)
    }

    /// What `tool`, which `call` names, declares, as its turn was offered it (issue 137) - as the
    /// tool is now where its turn was offered it not yet, as a person's call is admitted
    /// (`invoked`).
    fn declared(&self, call: &ToolCall, tool: &dyn Tool, turn: &Turn<'_>) -> OperationDescription {
        let situation = turn.situation();
        let offered = situation.tools().find(|t| t.is_tool_named(&call.function_name));
        offered.unwrap_or(tool.description()).clone()
    }

    /// The operations of the agent's tools a person may invoke now (`ToolProviders::for_persons`,
    /// issue 645): the agent's commands, as a person's line names them, and those left out of them
    /// as a line could not tell them from another.
    pub(crate) fn for_persons(&self) -> ToldApart<OperationDescription> {
        self.providers.for_persons()
    }

    /// The call of the operation named `operation` that the person `by` invoked with `line`, the
    /// rest of their line, as it is admitted in `turn` (issue 645), whose call turn is offered
    /// `offered` - what `tool_sets` offers the person there: made with the arguments the
    /// parameters of the very tool that runs it read of the line (`read_arguments`), found as the
    /// tool of every call is (`offering`), marked as theirs (`Invoker::Person`), shown, presented
    /// and heard as that tool declares - and admitted as every call is (`admit`), with that tool.
    /// One of no operation offered to the person - or of a name no words of an operation make -
    /// is answered at once as one of an unknown tool, one whose line its parameters cannot read as
    /// one with invalid arguments, saying why: what the person asked for is recorded either way,
    /// with what came of it.
    pub(crate) async fn invoked(
        &self,
        operation: &str,
        line: &str,
        by: UserId,
        offered: &[ToolSet],
        turn: &Turn<'_>,
    ) -> ToolCallState {
        let id = Some(format!("call_{}", Uuid::new_v4().simple()));
        let invoker = Invoker::Person(by);
        // A person names an operation by its words alone: what no words name, nothing offered is.
        let (named, tool) = match OperationName::new(operation) {
            Ok(name) => {
                let named = OperationDescription::new(name).tool_name();
                let tool = self.offering(offered, &named, &invoker);
                (named, tool)
            }
            Err(_) => (operation.to_string(), None),
        };
        let Some(tool) = tool else {
            let call = ToolCall { invoker, ..ToolCall::new(id, named.clone(), Value::Null) };
            let result = Self::failed(&call, ToolError::UnknownTool(named), &turn.situation());
            return ToolCallState::answered(call, result);
        };
        let described = tool.description();
        let mut call =
            ToolCall { invoker, ..ToolCall::new(id, described.tool_name(), Value::Null) };
        described.stamp(&mut call);
        let arguments = match read_arguments(described, line) {
            Ok(arguments) => arguments,
            Err(e) => {
                let result = Self::failed(
                    &call,
                    ToolError::InvalidParameter(e.to_string()),
                    &turn.situation(),
                );
                return ToolCallState::answered(call, result);
            }
        };
        let mut call = ToolCall { arguments, ..call };
        self.admit_with(tool, &mut call, turn).await
    }

    /// Runs `call` with the tool it names, as it was offered to its invoker (`offered`), if it may
    /// be run now - offered still, no rule of a place denying it (`check`) -,
    /// with the `answers` to the questions its tool asked, reading its turn through `turn`, and
    /// answers it either way - with what the call changes of its turn, where it is to
    /// be taken over (`admitted`), nothing otherwise (issue 667).
    /// A call of a tool that is gone since it was admitted never ran: it has no timing. Once
    /// `interrupted` ends - the turn is cancelled or stopped (issue 161), or a user interrupts
    /// this call alone (issue 276) - the call is no longer waited for:
    /// whatever the executor and its tool are doing is dropped, and the call
    /// is answered as interrupted, saying why, with when it started, so that
    /// it counts as having run. Dropping a tool does not undo what it did
    /// (issue 20).
    pub(crate) async fn execute(
        &self,
        call: &ToolCall,
        answers: Option<&GivenAnswers>,
        turn: &Turn<'_>,
        interrupted: impl Future<Output = Interruption>,
    ) -> (ToolCallResult, TurnChanges) {
        let unchanged = |result| (result, TurnChanges::default());
        let tool = match self.check(call, turn).await {
            Ok(tool) => tool,
            Err(e) => return unchanged(Self::failed(call, e, &turn.situation())),
        };
        let started_at = Utc::now();
        let invocation = Invocation { arguments: &call.arguments, answers, invoker: call.invoker };
        // A tool that is done when it is interrupted has its result.
        let ran = tokio::select! {
            biased;
            outcome = tool.execute(&invocation, turn) => Ok(outcome),
            interruption = interrupted => Err(interruption),
        };
        let finished_at = Utc::now();
        let outcome = match ran {
            Ok(outcome) => outcome,
            Err(interruption) => {
                let after = (finished_at - started_at).to_std().unwrap_or_default();
                info!(
                    tool = %call.function_name,
                    duration_ms = after.as_millis(),
                    by_user = matches!(interruption, Interruption::ByUser(_)),
                    "Tool interrupted"
                );
                // A fixed text of the agents': as the turn (issue 168).
                let mut result = ToolCallResult::of(
                    call,
                    ToolResultStatus::Interrupted,
                    interruption_result(&interruption, &turn.situation().texts(), after),
                    turn.situation().label(),
                );
                result.started_at = Some(started_at);
                result.finished_at = Some(finished_at);
                return unchanged(result);
            }
        };
        // Session, channel and agent are on the turn's span.
        debug!(
            tool = %call.function_name,
            duration_ms = (finished_at - started_at).num_milliseconds(),
            ok = outcome.is_ok(),
            "Tool ran"
        );
        let (mut result, changes) = match outcome {
            Ok(output) => self.admitted(call, tool.as_ref(), output, turn).await,
            Err(e) => {
                warn!("Tool call '{}' failed: {}", call.function_name, e);
                unchanged(Self::failed(call, e, &turn.situation()))
            }
        };
        result.started_at = Some(started_at);
        result.finished_at = Some(finished_at);
        (result, changes)
    }

    /// The result for `call`, which failed with `error` in `situation`: what went wrong and what to
    /// do next, classified as the channel - also for a call whose output could not be taken over
    /// (`AgentMachine`), nothing of what it gave kept.
    pub(crate) fn failed(
        call: &ToolCall,
        error: ToolError,
        situation: &Situation<'_>,
    ) -> ToolCallResult {
        let available: Vec<String> = situation.tools().map(|t| t.tool_name()).collect();
        let (status, content) = error.to_result(&situation.texts(), &available);
        ToolCallResult::of(call, status, content, situation.classification())
    }

    /// The result for `call`, whose tool gave `output`: classified as the tool classified it, else
    /// as the tool is configured - as the turn began with its tools - else as the channel, and
    /// withheld - with what it showed (issue 282) - if that, or what it showed, may not flow into
    /// the channel (`WorkRuntime::may_publish`, in the agent's name: the result enters its context
    /// in the channel). The files it gave are kept as the result's (`keep`, issue 512) only where
    /// it is not withheld; what cannot be kept fails the call. What it read or wrote is kept on the
    /// result where the model is given the result (issue 538), and what it asks of the
    /// course (issue 668); what it changes of `turn` is returned beside it there, to be taken over
    /// (`TurnUnderWay::take_call`, issue 667) - none of it where it is withheld or fails.
    async fn admitted(
        &self,
        call: &ToolCall,
        tool: &dyn Tool,
        output: ToolOutput,
        turn: &Turn<'_>,
    ) -> (ToolCallResult, TurnChanges) {
        let unchanged = |result| (result, TurnChanges::default());
        let channel = turn.situation().classification();
        let configured = self.declared(call, tool, turn).classification;
        let classification =
            output.classification.or(configured).unwrap_or_else(|| channel.clone());
        let work = turn.work_runtime();
        let parts = iter::once(&classification)
            .chain(output.shown.iter().map(|shown| &shown.classification));
        if let Some(refused) = parts.into_iter().find(|part| !work.may_publish(part, &channel)) {
            debug!(
                tool = %call.function_name,
                classification = %refused,
                "Withheld a result the channel does not admit"
            );
            return unchanged(ToolCallResult::of(
                call,
                ToolResultStatus::Withheld,
                withheld_result(&turn.situation().texts(), refused),
                channel,
            ));
        }
        match successful_result(&turn.situation().texts(), output.value, call.visibility) {
            Ok(content) => match self.keep(output.files, &classification, turn).await {
                Ok(files) => {
                    let result = ToolCallResult {
                        files,
                        shown: output.shown,
                        knowledge: output.knowledge,
                        steering: output.steering,
                        ..ToolCallResult::of(call, ToolResultStatus::Ok, content, classification)
                    };
                    (result, output.changes)
                }
                Err(e) => {
                    warn!("What tool call '{}' gave was not kept: {}", call.function_name, e);
                    unchanged(Self::failed(call, e, &turn.situation()))
                }
            },
            // Not given without the mark that it is the agent's alone.
            Err(e) => {
                error!(
                    tool = %call.function_name,
                    "Withheld a result only its agent may see, which cannot be marked so: {e}"
                );
                unchanged(ToolCallResult::of(
                    call,
                    ToolResultStatus::Withheld,
                    unsuccessful_result(ToolResultStatus::Withheld, Err(e)),
                    channel,
                ))
            }
        }
    }

    /// Keeps `files`, what the tool of a call in `turn` gave its model, as its result's (issue
    /// 512): in the agent's name, classified `classification` as the result
    /// (`WorkRuntime::create_content`) - images and texts alone, as their bytes say, as many as a
    /// message may carry attachments, all of them or none.
    ///
    /// # Errors
    /// `ExecutionFailed` for what could not be kept so, saying why.
    async fn keep(
        &self,
        files: Vec<ToolContent>,
        classification: &Classification,
        turn: &Turn<'_>,
    ) -> ToolResult<Vec<ContentRef>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let work = turn.work_runtime();
        work.create_content(classification.clone(), files).await.map_err(not_kept)
    }

    /// The state `call`, invoked in `turn`, starts with, as it is admitted (issue 155): a call that
    /// cannot succeed is answered at once (`Finished`) rather than put to a user who could only
    /// approve it in vain - in the order `execute` would find out: first whether its tool is
    /// offered to its invoker and not gone since (`offered`, issue 645), as one of an unknown tool
    /// where not, before the kernel is asked anything; then what the kernel's policy of calls
    /// decides of it (`WorkRuntime::admit_tool_call`, issues 516, 645) - the policy (`CallTool`),
    /// a rule of a place that denies it (issue 13; `execute` asks the rules again), and a call
    /// nobody could decide, its channel having no approver (`denied`, issue 610) -, then the call
    /// itself (issue 118) and the questions it asks (issue 165). Otherwise a user is asked
    /// (`WaitingApproval`) where the policy puts it to one - a rule of a place, explicitly, for a
    /// decision of their own, a person who does not answer for the agent invoked it, or its tool,
    /// as the turn began with it (issue 137), requires approval; not where a person who answers
    /// for the agent invoked it, whose invocation is their agreement, kept as who approved it. The
    /// questions are asked once it is approved, or at once (`WaitingAnswers`), and a call
    /// that asks nothing is `Ready`. A call that comes so far is stamped with what its tool says it
    /// does (`ToolCall::description`, issue 586), which whoever decides on it is shown and its
    /// channel shows with it, and keeps what it reads and writes, as its tool says
    /// (`Tool::accesses`, issue 667); one answered before has neither.
    pub(crate) async fn admit(&self, call: &mut ToolCall, turn: &Turn<'_>) -> ToolCallState {
        let Some(tool) = self.offered(call, turn) else {
            let agent = turn.situation().agent_id();
            info!(
                "Tool call '{}' by agent {} names a tool not offered to its invoker",
                call.function_name, agent
            );
            let result = Self::failed(
                call,
                ToolError::UnknownTool(call.function_name.clone()),
                &turn.situation(),
            );
            return ToolCallState::answered(call.clone(), result);
        };
        self.admit_with(tool, call, turn).await
    }

    /// The state `call` starts with as it is admitted (`admit`), as one of `tool`, the one it was
    /// offered.
    async fn admit_with(
        &self,
        tool: Arc<dyn Tool>,
        call: &mut ToolCall,
        turn: &Turn<'_>,
    ) -> ToolCallState {
        let agent = turn.situation().agent_id();
        // The one question of the call's permission (issue 304, rule 4) is asked as it is admitted,
        // not again when it runs: the kernel's.
        let declared = self.declared(call, tool.as_ref(), turn);
        let permit = turn.work_runtime().admit_tool_call(call, &declared).await;
        let forbidden = || {
            let result = ToolCallResult::of(
                call,
                ToolResultStatus::Forbidden,
                forbidden_result(&turn.situation().texts()),
                turn.situation().label(),
            );
            ToolCallState::answered(call.clone(), result)
        };
        let decided = match permit {
            CallPermit::Forbidden => {
                info!(
                    "Tool call '{}' by agent {} forbidden by the access policy",
                    call.function_name, agent
                );
                return forbidden();
            }
            CallPermit::Denied(rule_id) => {
                info!(
                    rule = %rule_id,
                    "Tool call '{}' by agent {} denied by a rule",
                    call.function_name,
                    agent
                );
                return forbidden();
            }
            CallPermit::Unapprovable => {
                info!(
                    "Tool call '{}' by agent {} denied: nobody in its channel can approve it",
                    call.function_name, agent
                );
                // Told as a call put to the approver that nobody may approve (issue 14) is.
                let why = Unrun::Unapprovable;
                let told = unrun_result(&turn.situation().texts(), &why);
                let result = ToolCallResult::of(call, why.status(), told, turn.situation().label());
                return ToolCallState::answered(call.clone(), result);
            }
            CallPermit::Agreed(agreement) => Decided::Agreed(agreement),
            CallPermit::Ask { explicit } => Decided::Asked { explicit },
            CallPermit::Unasked => Decided::Unasked,
        };
        call.description = match tool.describe(&call.arguments) {
            Ok(description) => description,
            Err(e @ ToolError::InvalidParameter(_)) => {
                info!("Tool call '{}' by agent {} cannot run: {}", call.function_name, agent, e);
                return ToolCallState::answered(
                    call.clone(),
                    Self::failed(call, e, &turn.situation()),
                );
            }
            Err(e) => {
                warn!("Cannot describe tool call '{}': {}", call.function_name, e);
                None
            }
        };
        let questions = match self.questions(tool.as_ref(), call, turn) {
            Ok(questions) => questions,
            Err(e) => {
                info!(
                    "Tool call '{}' by agent {} cannot ask its questions: {}",
                    call.function_name, agent, e
                );
                return ToolCallState::answered(
                    call.clone(),
                    Self::failed(call, e, &turn.situation()),
                );
            }
        };
        let pending = |explicit, questions| {
            let suggested = suggested(tool.as_ref(), call);
            ToolCallState::pending(call.clone(), Approval { explicit, suggested }, questions)
        };
        let unasked = |questions| match questions {
            Some(questions) => ToolCallState::asking(call.clone(), questions),
            None => ToolCallState::approved(call.clone()),
        };
        let admitted = match decided {
            Decided::Agreed(agreement) => unasked(questions).agreed_to(agreement),
            Decided::Asked { explicit } => pending(explicit, questions),
            Decided::Unasked => unasked(questions),
        };
        admitted.touching(tool.accesses(&call.arguments))
    }

    /// The tool sets offered to `invoker` in `situation` (issues 180, 290, 645): of each provider's
    /// what `invoker` may invoke (`ToolProviders::tool_sets`), and a set whose destination the
    /// work's channel may not flow into (`Situation::may_publish`, in the name the work acts in)
    /// offered as unavailable, without its tools - its arguments would carry what the channel
    /// holds out of the system.
    pub async fn tool_sets(&self, situation: &Situation<'_>, invoker: &Invoker) -> Vec<ToolSet> {
        let channel = &situation.classification();
        let mut offered = Vec::new();
        for set in self.providers.tool_sets(situation, invoker).await {
            let withheld = match (&set.destination, &set.unavailable) {
                (Some(destination), None) => !situation.may_publish(channel, destination),
                _ => false,
            };
            if withheld {
                debug!(
                    set = %set.name,
                    %channel,
                    "Withheld a tool set whose remote side is not cleared for the channel"
                );
            }
            offered.push(if withheld { set.withheld() } else { set });
        }
        offered
    }

    /// The tool `call` names if it may be run now: offered to its invoker (`offered`), and no rule
    /// of a place denying it - one may have been set while the call waited. Whether the policy
    /// permits it was asked as it was admitted (`admit`), once (issue 304); that its caller is an
    /// agent, the runtime it acts through says, which the kernel makes for an agent alone (issue
    /// 516).
    async fn check(&self, call: &ToolCall, turn: &Turn<'_>) -> ToolResult<Arc<dyn Tool>> {
        let Some(tool) = self.offered(call, turn) else {
            return Err(ToolError::UnknownTool(call.function_name.clone()));
        };
        // A rule that denies may have been set while the call waited.
        match turn.work_runtime().rule_denying(call) {
            Some(rule_id) => Err(ToolError::PermissionDenied(format!("rule {rule_id}"))),
            None => Ok(tool),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;
    use crate::testing::InternalAgents;
    use crate::tool::FixedTools;
    use crate::turn::TurnUnderWay;
    use async_trait::async_trait;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_body::testing::agent_runtime;
    use caelumora_api::operation::Operation;
    use caelumora_api::runtime::ActorRuntime;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::approval::{ApprovalRule, ApprovalStrategy, Approver, RuleDecision};
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::channel::{Channel, InternalActor};
    use caelumora_domain::confidentiality::{Compartment, Confidentiality};
    use caelumora_domain::config::{AppConfig, ApprovalsConfig};
    use caelumora_domain::content::testing::make_content_ref;
    use caelumora_domain::context::KnowledgeRef;
    use caelumora_domain::context::{ContextRef, FrameRef, KnowledgeSource};
    use caelumora_domain::course::Landing;
    use caelumora_domain::course::Steering;
    use caelumora_domain::digest;
    use caelumora_domain::digest::Digest;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::Message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::operation::{Access, Accesses, Invoker, Invokers, OperationDescription};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
    use caelumora_domain::tool::{ToolCallStatus, ToolResultStatus};
    use caelumora_domain::turn::StagedChange;
    use caelumora_domain::turn::TurnState;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_domain::work::Work;
    use caelumora_kernel::session::testing::detached_participant_in;
    use caelumora_kernel::session::SessionController;
    use caelumora_kernel::testing::{participant_runtime_in, TestKernel, World};
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_security::Policies;
    use caelumora_security::{
        AccessPolicy, ActionType, AllowAllPolicy, OwnershipPolicy, SecurityContext,
    };
    use caelumora_store::Persistence;
    use serde::{Deserialize, Serialize};
    use serde_json::json;
    use serde_json::Value;
    use std::fs;
    use std::future;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;
    use tokio_util::bytes::Bytes;

    /// What `executor` answers `call` with in `turn`, what it changes of the turn taken over as the
    /// agent takes it over (`TurnUnderWay::take_call`).
    async fn executed(
        executor: &ToolExecutor,
        call: &ToolCall,
        answers: Option<&GivenAnswers>,
        turn: &mut TurnUnderWay<'_>,
        interrupted: impl Future<Output = Interruption>,
    ) -> ToolCallResult {
        let (result, changes) = executor.execute(call, answers, &turn.view(), interrupted).await;
        turn.take_call(&result, changes).expect("taken over");
        result
    }

    /// A tool that answers what `answer` makes of the turn.
    #[derive(Debug)]
    struct Answering {
        description: OperationDescription,
        answer: fn(&Turn<'_>) -> ToolOutput,
    }

    impl Operation for Answering {
        fn description(&self) -> &OperationDescription {
            &self.description
        }
    }

    #[async_trait]
    impl Tool for Answering {
        async fn execute(
            &self,
            _invocation: &Invocation<'_>,
            turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            Ok((self.answer)(turn))
        }
    }

    /// A tool that never ends.
    #[derive(Debug)]
    struct Hanging(OperationDescription);

    impl Operation for Hanging {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl Tool for Hanging {
        async fn execute(
            &self,
            _invocation: &Invocation<'_>,
            _turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            future::pending().await
        }
    }

    /// A tool that says what a call of it does, by its arguments.
    #[derive(Debug)]
    struct Describing(OperationDescription);

    impl Operation for Describing {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait]
    impl Tool for Describing {
        async fn execute(
            &self,
            _invocation: &Invocation<'_>,
            _turn: &Turn<'_>,
        ) -> ToolResult<ToolOutput> {
            Ok(json!({ "done": true }).into())
        }
        fn describe(&self, arguments: &Value) -> ToolResult<Option<String>> {
            Ok(Some(format!("Do it with {arguments}")))
        }
    }

    fn hr() -> Classification {
        Classification::new(Confidentiality::Internal, [Compartment::new("hr")]).unwrap()
    }

    fn tool(
        name: &str,
        requires_approval: bool,
        classification: Option<Classification>,
    ) -> OperationDescription {
        OperationDescription {
            instructions: Some("desc".to_string()),
            requires_approval,
            classification,
            ..make_tool_description(name)
        }
    }

    /// `test_tool` does not classify its result; `hr_tool` classifies it as
    /// HR's; `configured_tool` does not classify, but is configured as HR's;
    /// `hanging_tool` never ends; `showing_tool` shows an attachment of the channel's,
    /// `showing_hr_tool` one of HR's (issue 282); `reading_tool` read the channel's history,
    /// `reading_hr_tool` read it too and classifies its result as HR's (issue 538); `changing_tool`
    /// stages, gives and puts aside (`changed`), `changing_hr_tool` too, classifying its result as
    /// HR's, and `changing_drawing_tool` too, giving its model an image (issue 667); `noting_tool`
    /// declares that its calls write notes (issue 667). Each asks for approval if
    /// `requires_approval`.
    fn mock_tools(requires_approval: bool) -> FixedTools {
        let answering = |name: &str, classification, answer| -> Arc<dyn Tool> {
            Arc::new(Answering {
                description: tool(name, requires_approval, classification),
                answer,
            })
        };
        fn shown(classification: Classification) -> ToolOutput {
            ToolOutput {
                shown: vec![ContentRef { classification, ..make_content_ref("a.png", b"a") }],
                ..json!({"shown": true}).into()
            }
        }
        FixedTools::new(
            "mock tools".to_string(),
            vec![
                answering("test_tool", None, |_| json!({"result": "ok"}).into()),
                answering("hr_tool", None, |_| ToolOutput::classified(json!({"salary": 1}), hr())),
                answering("configured_tool", Some(hr()), |_| json!({"salary": 2}).into()),
                Arc::new(Hanging(tool("hanging_tool", requires_approval, None))),
                Arc::new(Describing(tool("describing_tool", requires_approval, None))),
                answering("showing_tool", None, |_| shown(Classification::CHANNEL_DEFAULT)),
                answering("showing_hr_tool", None, |_| shown(hr())),
                answering("reading_tool", None, |turn| ToolOutput {
                    knowledge: vec![history_read(turn, None)],
                    ..json!({"read": true}).into()
                }),
                answering("reading_hr_tool", None, |turn| ToolOutput {
                    knowledge: vec![history_read(turn, Some(digest::prompt("hr")))],
                    ..ToolOutput::classified(json!({"read": true}), hr())
                }),
                answering("changing_tool", None, |_| changed(json!({"changed": true}).into())),
                answering("changing_hr_tool", None, |_| {
                    changed(ToolOutput::classified(json!({"changed": true}), hr()))
                }),
                answering("changing_drawing_tool", None, |_| {
                    let file = ToolContent { name: "a.png".to_string(), bytes: Bytes::from(PNG) };
                    changed(ToolOutput { files: vec![file], ..json!({"changed": true}).into() })
                }),
                Arc::new(Answering {
                    description: OperationDescription {
                        accesses: notes_written(),
                        ..tool("noting_tool", requires_approval, None)
                    },
                    answer: |_| json!({"noted": true}).into(),
                }),
            ],
        )
    }

    /// That the work of `turn` read its channel's history as of `digest`.
    fn history_read(turn: &Turn<'_>, digest: Option<Digest>) -> KnowledgeRef {
        KnowledgeRef {
            channel: turn.situation().channel_id(),
            session: turn.situation().session_id(),
            source: KnowledgeSource::History { digest, from: None },
            classification: None,
            private: false,
        }
    }

    /// Refuses everyone but the system, which may do everything.
    #[derive(Debug)]
    struct DenyAllPolicy;

    #[async_trait]
    impl AccessPolicy for DenyAllPolicy {
        async fn check(&self, context: &SecurityContext, _action: ActionType<'_>) -> bool {
            context.is_system()
        }
    }

    fn call(name: &str) -> ToolCall {
        ToolCall { arguments: json!({}), ..make_tool_call(name) }
    }

    async fn guarded_by(access_policy: Arc<dyn AccessPolicy>) -> Guarded {
        guarded(access_policy, true, Places::default()).await
    }

    /// The places an agent works in: their rules (issue 13), and how its channel's approver
    /// decides - by `Any` unless said otherwise, none where `None` (issue 610).
    struct Places {
        system: Vec<ApprovalRule>,
        session: Vec<ApprovalRule>,
        channel: Vec<ApprovalRule>,
        approver: Option<ApprovalStrategy>,
    }

    impl Default for Places {
        fn default() -> Self {
            let (system, session, channel) = (Vec::new(), Vec::new(), Vec::new());
            Self { system, session, channel, approver: Some(ApprovalStrategy::Any) }
        }
    }

    /// The mock tools - each requiring approval if `requires_approval` -
    /// guarded by `access_policy` and the rules of `places`.
    async fn guarded(
        access_policy: Arc<dyn AccessPolicy>,
        requires_approval: bool,
        places: Places,
    ) -> Guarded {
        guarding(access_policy, vec![("tools", Arc::new(mock_tools(requires_approval)))], places)
            .await
    }

    /// The tools of `providers`, by their component ids, guarded by
    /// `access_policy` and the rules of `places`.
    async fn guarding(
        access_policy: Arc<dyn AccessPolicy>,
        providers: Vec<(&str, Arc<dyn ToolProvider>)>,
        places: Places,
    ) -> Guarded {
        let agent = ActorId::Agent(AgentId::new());
        guarding_under(
            access_policy,
            Arc::new(ConfidentialityRules::default()),
            providers,
            places,
            agent,
        )
        .await
    }

    /// As `guarding`, the flow decided by `confidentiality` (issue 304): for
    /// the actor `actor` - an agent, as tools are called -, whose runtime
    /// holds the policies, the system's rules and the session of the test
    /// (issue 371).
    async fn guarding_under(
        access_policy: Arc<dyn AccessPolicy>,
        confidentiality: Arc<dyn ConfidentialityPolicy>,
        providers: Vec<(&str, Arc<dyn ToolProvider>)>,
        places: Places,
        actor: ActorId,
    ) -> Guarded {
        let providers = providers
            .into_iter()
            .map(|(id, facet)| ComponentImpl {
                id: id.to_string(),
                fail_policy: Default::default(),
                facet,
            })
            .collect();
        let config =
            AppConfig { approvals: ApprovalsConfig { rules: places.system }, ..Default::default() };
        let session = Session { approval_rules: places.session, ..bare_session(SessionId::new()) };
        let mut channel = Channel::build(
            ChannelId::new(),
            session.id,
            ActorId::None,
            Name::new("main").unwrap(),
            Default::default(),
            Classification::CHANNEL_DEFAULT,
            None,
        );
        channel.approval_rules = places.channel;
        let approver =
            places.approver.map(|strategy| InternalActor::Approver(Approver::new(strategy)));
        channel.internal_actors = approver.into_iter().collect();
        let kernel = TestKernel {
            store: Persistence::in_memory(Policies::new(access_policy, confidentiality)),
            config,
            agent_side: vec![Arc::new(InternalAgents)],
            ..Default::default()
        }
        .build();
        // Stored too, so that a test can change its rules through its controller: the document
        // alone, of a session that does not run - the channel runs outside one.
        let mut stored = session.clone();
        let sessions = &kernel.entity_stores().sessions;
        sessions.create(&SecurityContext::system(), &mut stored).await.unwrap();
        let participant = detached_participant_in(kernel, stored, channel, actor);
        let session = participant.session_controller_of();
        let runtime = agent_runtime(participant);
        Guarded { executor: ToolExecutor::new(providers).unwrap(), runtime, session }
    }

    /// The tools of an agent in a channel of a test, guarded by what its runtime decides: what
    /// its turns act through (issue 644).
    struct Guarded {
        executor: ToolExecutor,
        runtime: Arc<dyn ActorRuntime>,
        /// The controller of the channel's session, for its rules to be changed.
        session: Arc<SessionController>,
    }

    impl Guarded {
        /// The turn under way in the default thread of `agent_channel`, acting through the agent's
        /// runtime.
        fn turn<'s>(&self, agent_channel: &'s mut AgentChannel) -> TurnUnderWay<'s> {
            let runtime = Arc::clone(&self.runtime);
            TurnUnderWay::of(agent_channel, ThreadId::default(), runtime)
                .expect("a turn is under way")
        }

        /// A turn of the agent in a general internal channel, with the tools of its executor as
        /// it began with them.
        async fn agent_turn(&self) -> AgentChannel {
            self.offered(Work { ..Default::default() }, &Invoker::Model).await
        }

        /// A call turn of a person's in a general internal channel, offered what its executor
        /// offers persons there.
        async fn persons_turn(&self) -> AgentChannel {
            self.offered(Work { ..Default::default() }, &Invoker::Person(UserId::new())).await
        }

        /// The tool sets its executor offers `invoker` in a turn done as `work` says.
        async fn sets_offered(&self, work: Work, invoker: &Invoker) -> Vec<ToolSet> {
            let mut agent_channel = offered_state(work, Vec::new());
            let turn = self.turn(&mut agent_channel);
            self.executor.tool_sets(&turn.situation(), invoker).await
        }

        /// A turn under way, done as `work` says, offered what its executor offers `invoker` in
        /// it.
        async fn offered(&self, work: Work, invoker: &Invoker) -> AgentChannel {
            let tool_sets = self.sets_offered(work.clone(), invoker).await;
            offered_state(work, tool_sets)
        }
    }

    fn rule(tool: &str, decision: RuleDecision) -> ApprovalRule {
        ApprovalRule::new(
            ToolMatcher { tool: tool.to_string(), arguments: Default::default() },
            decision,
            Default::default(),
            None,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_rule_of_a_place_denies_a_call_or_asks_for_it_explicitly() {
        let access_policy: Arc<dyn AccessPolicy> = Arc::new(AllowAllPolicy::new());
        let admitted = |guarded: Guarded| async move {
            let mut agent_channel = guarded.agent_turn().await;
            let turn = guarded.turn(&mut agent_channel);
            guarded.executor.admit(&mut call("test_tool"), &turn.view()).await
        };

        let denied = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places {
                    system: vec![rule("test_tool", RuleDecision::Deny)],
                    ..Default::default()
                },
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                denied.status(),
                ToolCallStatus::Finished(r)
                    if r.status == ToolResultStatus::Forbidden
                        && r.content == forbidden_result(&testing::prompts())
            ),
            "the system's, as the policy refuses: {denied:?}"
        );
        let asked = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places {
                    channel: vec![rule("test_tool", RuleDecision::Ask)],
                    ..Default::default()
                },
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                asked.status(),
                ToolCallStatus::WaitingApproval { approval: Approval { explicit: true, .. }, .. }
            ),
            "the channel's, of a tool that would not ask: {asked:?}"
        );
        let both = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places {
                    session: vec![rule("*", RuleDecision::Ask)],
                    channel: vec![rule("test_tool", RuleDecision::Deny)],
                    ..Default::default()
                },
            )
            .await,
        )
        .await;
        assert!(
            matches!(
                both.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::Forbidden
            ),
            "the strongest of all places: {both:?}"
        );
        let other = admitted(
            guarded(
                Arc::clone(&access_policy),
                false,
                Places { session: vec![rule("hr_tool", RuleDecision::Deny)], ..Default::default() },
            )
            .await,
        )
        .await;
        assert!(
            matches!(other.status(), ToolCallStatus::Ready { .. }),
            "a rule about another tool: {other:?}"
        );
        let default = admitted(guarded(access_policy, true, Places::default()).await).await;
        assert!(
            matches!(
                default.status(),
                ToolCallStatus::WaitingApproval { approval: Approval { explicit: false, .. }, .. }
            ),
            "the tool's own default is no rule: {default:?}"
        );
    }

    /// Issue 645: a call said to be a person's that answers no request the channel admitted of
    /// them is forbidden by the kernel - who invoked a call is not the agent side's word -; the
    /// model's call of the same tool runs.
    #[tokio::test]
    async fn a_call_said_to_be_a_persons_that_answers_no_request_of_theirs_is_forbidden() {
        let guarded = guarded(Arc::new(AllowAllPolicy::new()), false, Places::default()).await;
        let mut agent_channel = guarded.agent_turn().await;
        let turn = guarded.turn(&mut agent_channel);
        let invoker = Invoker::Person(UserId::new());
        let mut forged = ToolCall { invoker, ..call("test_tool") };
        let refused = guarded.executor.admit(&mut forged, &turn.view()).await;
        assert!(
            matches!(
                refused.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::Forbidden
            ),
            "forbidden: {refused:?}"
        );
        let modelled = guarded.executor.admit(&mut call("test_tool"), &turn.view()).await;
        assert!(matches!(modelled.status(), ToolCallStatus::Ready { .. }), "{modelled:?}");
    }

    #[tokio::test]
    async fn a_rule_that_denies_set_while_a_call_waits_refuses_it_when_run() {
        let guarded = guarded(Arc::new(AllowAllPolicy::new()), true, Places::default()).await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);
        assert!(matches!(
            guarded.executor.admit(&mut call("test_tool"), &turn.view()).await.status(),
            ToolCallStatus::WaitingApproval { .. }
        ));

        // Set through its controller, as the running session's are.
        let denying = vec![rule("test_tool", RuleDecision::Deny)];
        let system = SecurityContext::system();
        guarded.session.set_approval_rules(&system, denying).await.expect("the rules are changed");
        let result =
            executed(&guarded.executor, &call("test_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!(result.status, ToolResultStatus::Forbidden, "as it stands when run");
        assert!(result.started_at.is_none(), "it never ran");
    }

    /// Issue 304, rule 4: the call's permission is asked once, as the call
    /// is admitted - before anyone is asked to approve it -, not again when
    /// it runs.
    #[tokio::test]
    async fn the_policy_is_checked_once_as_the_call_is_admitted() {
        let guarded = guarded_by(Arc::new(DenyAllPolicy)).await;

        let mut agent_channel = guarded.agent_turn().await;
        let mut context = guarded.turn(&mut agent_channel);

        let admitted = guarded.executor.admit(&mut call("test_tool"), &context.view()).await;
        assert!(
            matches!(
                admitted.status(),
                ToolCallStatus::Finished(r)
                    if r.status == ToolResultStatus::Forbidden
                        && r.content == forbidden_result(&testing::prompts())
            ),
            "refused before anyone is asked: {admitted:?}"
        );
        let result =
            executed(&guarded.executor, &call("test_tool"), None, &mut context, future::pending())
                .await;
        assert_eq!(
            result.status,
            ToolResultStatus::Ok,
            "running asks the policy nothing more: only an admitted call is run"
        );
    }

    /// A rule is offered only where one can be kept (issue 400): of a call
    /// with a value too long even to be compared by equality, none.
    #[tokio::test]
    async fn a_call_is_offered_a_rule_only_where_one_can_be_kept() {
        use caelumora_domain::approval::{ArgumentMatcher, MAX_EQUALS_CHARS, MAX_PATTERN_CHARS};

        let asking = guarded_by(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel = asking.agent_turn().await;
        let turn = asking.turn(&mut agent_channel);
        let with =
            |text: String| ToolCall { arguments: json!({ "text": text }), ..call("test_tool") };
        let suggested = |admitted: ToolCallState| match admitted.status() {
            ToolCallStatus::WaitingApproval { approval, .. } => approval.suggested.clone(),
            other => panic!("its tool requires approval, got {other:?}"),
        };
        let long = suggested(
            asking.executor.admit(&mut with("x".repeat(MAX_PATTERN_CHARS + 1)), &turn.view()).await,
        )
        .expect("a rule by equality");
        assert!(matches!(long.arguments["text"], ArgumentMatcher::Equals { .. }), "{long:?}");
        assert!(
            suggested(
                asking
                    .executor
                    .admit(&mut with("x".repeat(MAX_EQUALS_CHARS + 1)), &turn.view())
                    .await
            )
            .is_none(),
            "no rule that cannot be kept"
        );
    }

    #[tokio::test]
    async fn a_call_is_asked_for_run_or_answered_at_once_as_it_can_succeed() {
        let asking = guarded_by(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel = asking.agent_turn().await;
        let turn = asking.turn(&mut agent_channel);
        let mut asked = call("test_tool");
        assert!(
            matches!(
                asking.executor.admit(&mut asked, &turn.view()).await.status(),
                ToolCallStatus::WaitingApproval { approval: Approval { explicit: false, .. }, .. }
            ),
            "its tool requires approval"
        );
        assert_eq!(asked.description, None, "its tool says nothing of it beyond its arguments");
        let mut described = ToolCall { arguments: json!({ "x": 1 }), ..call("describing_tool") };
        asking.executor.admit(&mut described, &turn.view()).await;
        assert_eq!(
            described.description.as_deref(),
            Some(r#"Do it with {"x":1}"#),
            "stamped with what its tool says it does"
        );
        match asking.executor.admit(&mut call("does_not_exist"), &turn.view()).await.status() {
            ToolCallStatus::Finished(result) => {
                assert_eq!(result.status, ToolResultStatus::UnknownTool);
                assert!(
                    result.content.contains("Available tools: test_tool"),
                    "the tools the turn began with: {}",
                    result.content
                );
            }
            other => panic!("an unknown tool is answered at once, got {other:?}"),
        }

        let refusing = guarded_by(Arc::new(DenyAllPolicy)).await;
        let mut agent_channel = refusing.agent_turn().await;
        let turn = refusing.turn(&mut agent_channel);
        assert!(
            matches!(
                refusing.executor.admit(&mut call("test_tool"), &turn.view()).await.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::Forbidden
            ),
            "first the policy"
        );

        let running = guarded(Arc::new(AllowAllPolicy::new()), false, Places::default()).await;
        let mut agent_channel = running.agent_turn().await;
        let turn = running.turn(&mut agent_channel);
        let admitted = running.executor.admit(&mut call("test_tool"), &turn.view()).await;
        assert!(
            matches!(admitted.status(), ToolCallStatus::Ready { answers: None }),
            "no approval needed: to be run"
        );
    }

    /// Issue 645: in a channel without an approver nobody could decide a call put to a person
    /// (issue 610): one whose tool requires approval is denied at once, the model told that nobody
    /// here can approve it, rather than waiting for ever; one whose tool asks nobody runs.
    #[tokio::test]
    async fn a_call_nobody_could_approve_is_denied_at_once() {
        let unapproved = Places { approver: None, ..Places::default() };
        let asking = guarded(Arc::new(AllowAllPolicy::new()), true, unapproved).await;
        let mut agent_channel = asking.agent_turn().await;
        let turn = asking.turn(&mut agent_channel);
        match asking.executor.admit(&mut call("test_tool"), &turn.view()).await.status() {
            ToolCallStatus::Finished(result) => {
                let (status, decisions) = (result.status, result.decisions.len());
                assert_eq!((status, decisions), (ToolResultStatus::Denied, 0), "by nobody");
                let told = &result.content;
                assert!(told.contains("No one here can approve"), "the model told so: {told}");
            }
            other => panic!("denied at once, not {other:?}"),
        }

        let unapproved = Places { approver: None, ..Places::default() };
        let running = guarded(Arc::new(AllowAllPolicy::new()), false, unapproved).await;
        let mut agent_channel = running.agent_turn().await;
        let turn = running.turn(&mut agent_channel);
        let admitted = running.executor.admit(&mut call("test_tool"), &turn.view()).await;
        assert!(
            matches!(admitted.status(), ToolCallStatus::Ready { answers: None }),
            "no approval needed: to be run, approver or not"
        );
    }

    /// What `noting_tool`'s calls touch: they write notes.
    fn notes_written() -> Accesses {
        Accesses::Declared(vec![Access::write("notes://**")])
    }

    /// Issue 667: a call keeps what its tool says it reads and writes, as it is admitted - nothing
    /// known of a tool that says nothing.
    #[tokio::test]
    async fn a_call_keeps_what_its_tool_says_it_touches_as_it_is_admitted() {
        let running = guarded(Arc::new(AllowAllPolicy::new()), false, Places::default()).await;
        let mut agent_channel = running.agent_turn().await;
        let turn = running.turn(&mut agent_channel);
        let noting = running.executor.admit(&mut call("noting_tool"), &turn.view()).await;
        assert_eq!(noting.accesses, notes_written(), "as the tool declares");
        let silent = running.executor.admit(&mut call("test_tool"), &turn.view()).await;
        assert_eq!(silent.accesses, Accesses::Unknown, "nothing known");
    }

    /// A tool whose arguments go to a remote side cleared for `destination` (issue 180).
    fn outward(destination: Classification) -> FixedTools {
        let send_out = Answering {
            description: tool("send_out", false, None),
            answer: |_| json!({ "sent": true }).into(),
        };
        FixedTools {
            destination: Some(destination),
            ..FixedTools::new("sends out".to_string(), vec![Arc::new(send_out)])
        }
    }

    #[tokio::test]
    async fn a_set_whose_remote_side_the_channel_may_not_flow_to_is_withheld_and_its_tools_not_called(
    ) {
        use caelumora_domain::confidentiality::Confidentiality;
        let access_policy: Arc<dyn AccessPolicy> = Arc::new(OwnershipPolicy::new());
        let outward: Arc<dyn ToolProvider> =
            Arc::new(outward(Classification::general(Confidentiality::Internal)));
        let local: Arc<dyn ToolProvider> = Arc::new(mock_tools(false));
        let guarded = guarding(
            access_policy,
            vec![("outward", outward), ("local", local)],
            Places::default(),
        )
        .await;

        let internal = guarded
            .sets_offered(
                Work {
                    classification: Classification::general(Confidentiality::Internal),
                    ..Default::default()
                },
                &Invoker::Model,
            )
            .await;
        assert!(
            internal.iter().all(|set| set.unavailable.is_none() && !set.tools.is_empty()),
            "offered where the channel flows to it: {internal:?}"
        );
        assert_eq!(
            internal[0].destination,
            Some(Classification::general(Confidentiality::Internal)),
            "and says where"
        );

        let confidential = guarded
            .sets_offered(
                Work {
                    classification: Classification::general(Confidentiality::Confidential),
                    ..Default::default()
                },
                &Invoker::Model,
            )
            .await;
        let (outward, local) = (&confidential[0], &confidential[1]);
        assert!(
            outward.tools.is_empty()
                && outward
                    .unavailable
                    .as_deref()
                    .is_some_and(|why| why.contains("not cleared for this channel")),
            "withheld above it: {outward:?}"
        );
        assert!(
            local.unavailable.is_none() && !local.tools.is_empty(),
            "a set that sends nothing out is offered"
        );

        let mut agent_channel = offered_state(
            Work {
                classification: Classification::general(Confidentiality::Confidential),
                ..Default::default()
            },
            confidential,
        );
        let mut turn = guarded.turn(&mut agent_channel);
        let admitted = guarded.executor.admit(&mut call("send_out"), &turn.view()).await;
        assert!(
            matches!(
                admitted.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            ),
            "not called by its name: {admitted:?}"
        );
        let result =
            executed(&guarded.executor, &call("send_out"), None, &mut turn, future::pending())
                .await;
        assert_eq!(result.status, ToolResultStatus::UnknownTool, "nor run, approved or not");
        assert!(result.started_at.is_none());
        // A person's call alike (issue 645): it reaches no tool its channel may not flow to.
        let persons = || ToolCall { invoker: Invoker::Person(UserId::new()), ..call("send_out") };
        let admitted = guarded.executor.admit(&mut persons(), &turn.view()).await;
        assert!(
            matches!(
                admitted.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            ),
            "nor a person's: {admitted:?}"
        );
        let result =
            executed(&guarded.executor, &persons(), None, &mut turn, future::pending()).await;
        assert_eq!(result.status, ToolResultStatus::UnknownTool, "nor run for them");
    }

    /// A turn under way, done as `work` says, offered `tool_sets` as it
    /// began with them.
    fn offered_state(work: Work, tool_sets: Vec<ToolSet>) -> AgentChannel {
        let mut state = AgentChannelState::default();
        let tools = state.record.keep_offer(tool_sets);
        state.threads.entry(ThreadId::default()).or_default().turn = Some(TurnState {
            work: Work {
                context: ContextRef {
                    frame: FrameRef { tools, ..work.context.frame },
                    ..work.context
                },
                ..work
            },
            ..Default::default()
        });
        AgentChannel::new(state)
    }

    /// An executor whose flow knows the compartment "hr", and which lets
    /// every action (issue 304: the flow is the policy's apart).
    async fn with_hr() -> Guarded {
        use caelumora_domain::confidentiality::{Compartment, Compartments};
        use caelumora_security::confidentiality::ConfidentialityRules;
        let compartments = Compartments::new([(Compartment::new("hr"), vec![])]).unwrap();
        let tools: Arc<dyn ToolProvider> = Arc::new(mock_tools(true));
        guarding_under(
            Arc::new(AllowAllPolicy::new()),
            Arc::new(ConfidentialityRules::new(compartments)),
            vec![("tools", tools)],
            Places::default(),
            ActorId::Agent(AgentId::new()),
        )
        .await
    }

    #[tokio::test]
    async fn a_call_runs_is_timed_and_classified_as_the_channel_unless_it_says_otherwise() {
        let guarded = with_hr().await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);

        let result =
            executed(&guarded.executor, &call("test_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!(result.status, ToolResultStatus::Ok);
        assert_eq!(result.content, "{\"result\":\"ok\"}");
        assert_eq!(result.classification, Classification::CHANNEL_DEFAULT, "the channel's");
        let started_at = result.started_at.expect("a call that ran has its start");
        let finished_at = result.finished_at.expect("and its end");
        assert!(finished_at >= started_at);
        assert!(
            serde_json::to_string(&result).unwrap().contains("\"started_at\""),
            "and it is stored with the history"
        );

        let unknown = executed(
            &guarded.executor,
            &call("does_not_exist"),
            None,
            &mut turn,
            future::pending(),
        )
        .await;
        assert_eq!(unknown.status, ToolResultStatus::UnknownTool);
        assert!(unknown.content.contains("Available tools: test_tool"), "{}", unknown.content);
        assert_eq!(
            (unknown.id.as_deref(), unknown.tool_name.as_str()),
            (Some("call_1"), "does_not_exist"),
            "the result is the call's"
        );
        assert!(unknown.started_at.is_none(), "it never ran");
    }

    /// A provider whose one tool, `vanishing_tool`, is gone once `gone` is set: as an MCP server's
    /// tools may be (issue 126).
    #[derive(Debug, Default)]
    struct Vanishing {
        gone: AtomicBool,
    }

    impl ToolProvider for Vanishing {
        fn description(&self) -> String {
            "vanishing tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            if self.gone.load(Ordering::SeqCst) {
                return Vec::new();
            }
            vec![Arc::new(Answering {
                description: tool("vanishing_tool", false, None),
                answer: |_| json!({"result": "ok"}).into(),
            })]
        }
    }

    /// Issue 584: a tool is found as the tools are now, when a call is admitted and again when it
    /// runs - one offered as the turn began that is gone since is answered as unknown, and never
    /// ran.
    #[tokio::test]
    async fn a_call_of_a_tool_gone_since_the_turn_began_is_answered_as_unknown() {
        let vanishing = Arc::new(Vanishing::default());
        let provider = Arc::clone(&vanishing) as Arc<dyn ToolProvider>;
        let guarded = guarding(
            Arc::new(AllowAllPolicy::new()),
            vec![("vanishing", provider)],
            Places::default(),
        )
        .await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);
        assert!(
            matches!(
                guarded.executor.admit(&mut call("vanishing_tool"), &turn.view()).await.status(),
                ToolCallStatus::Ready { .. }
            ),
            "admitted while it is there"
        );

        vanishing.gone.store(true, Ordering::SeqCst);
        let admitted = guarded.executor.admit(&mut call("vanishing_tool"), &turn.view()).await;
        assert!(
            matches!(
                admitted.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            ),
            "{admitted:?}"
        );
        let ran = executed(
            &guarded.executor,
            &call("vanishing_tool"),
            None,
            &mut turn,
            future::pending(),
        )
        .await;
        assert_eq!(ran.status, ToolResultStatus::UnknownTool);
        assert!(ran.started_at.is_none(), "it never ran");
    }

    /// Issue 645: a call of a tool not offered to its invoker is answered as unknown, as it is
    /// admitted and again when it runs, before the kernel is asked anything - here a policy that
    /// would forbid it -, and never runs: a person's call of the model's own tool.
    #[tokio::test]
    async fn a_call_of_a_tool_its_invoker_may_not_invoke_is_answered_as_unknown() {
        let models = Answering {
            description: OperationDescription {
                invokers: Invokers::Model,
                ..tool("models", false, None)
            },
            answer: |_| json!({ "done": true }).into(),
        };
        let provider = FixedTools::new("tools".to_string(), vec![Arc::new(models)]);
        let guarded = guarding(
            Arc::new(DenyAllPolicy),
            vec![("tools", Arc::new(provider))],
            Places::default(),
        )
        .await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);
        let persons = || ToolCall { invoker: Invoker::Person(UserId::new()), ..call("models") };

        let admitted = guarded.executor.admit(&mut persons(), &turn.view()).await;
        assert!(
            matches!(
                admitted.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            ),
            "unknown, not forbidden: the kernel is not asked: {admitted:?}"
        );
        let ran = executed(&guarded.executor, &persons(), None, &mut turn, future::pending()).await;
        assert_eq!(ran.status, ToolResultStatus::UnknownTool);
        assert!(ran.started_at.is_none(), "it never ran");
    }

    /// A provider of the tool `test_tool`, which it has once `has` is set, and offers where it has
    /// it unless it `withholds` it - as a workspace has a tool that writes and offers it not where
    /// it may only be read, or as an MCP server discovers a tool after its agent was built.
    #[derive(Debug, Default)]
    struct Discovering {
        has: AtomicBool,
        withholds: bool,
    }

    #[async_trait]
    impl ToolProvider for Discovering {
        fn description(&self) -> String {
            "discovering tools".to_string()
        }
        fn tools(&self) -> Vec<Arc<dyn Tool>> {
            if !self.has.load(Ordering::SeqCst) {
                return Vec::new();
            }
            vec![Arc::new(Answering {
                description: tool("test_tool", false, None),
                answer: |_| json!({"result": "ran"}).into(),
            })]
        }
        async fn offered(&self, _situation: &Situation<'_>) -> Result<Vec<Arc<dyn Tool>>, String> {
            Ok(if self.withholds { Vec::new() } else { self.tools() })
        }
    }

    /// Issue 645: a call reaches the tool of the set it was offered in, whoever invoked it - here
    /// a tool of a name its first provider has and does not offer, which a second provider
    /// discovered after the agent was built: neither the model's call of the name nor a person's
    /// reaches the second's, which is not offered (`ToolProviders::owners`); both are answered as
    /// calls of an unknown tool, and nothing runs.
    #[tokio::test]
    async fn a_call_reaches_only_the_tool_of_the_set_it_was_offered_in() {
        let first = Discovering { has: AtomicBool::new(true), withholds: true };
        let second = Arc::new(Discovering::default());
        let guarded = guarding(
            Arc::new(AllowAllPolicy::new()),
            vec![
                ("first", Arc::new(first)),
                ("second", Arc::clone(&second) as Arc<dyn ToolProvider>),
            ],
            Places::default(),
        )
        .await;
        second.has.store(true, Ordering::SeqCst);
        let unknown = |state: &ToolCallState| {
            matches!(
                state.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            )
        };

        let mut models_turn = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut models_turn);
        let admitted = guarded.executor.admit(&mut call("test_tool"), &turn.view()).await;
        assert!(unknown(&admitted), "the model's: {admitted:?}");
        let ran =
            executed(&guarded.executor, &call("test_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!(ran.status, ToolResultStatus::UnknownTool);
        assert!(ran.started_at.is_none(), "it never ran");

        let mut persons_turn = guarded.persons_turn().await;
        let turn = guarded.turn(&mut persons_turn);
        let person = UserId::new();
        let offered = guarded.executor.tool_sets(&turn.situation(), &Invoker::Person(person)).await;
        let invoked =
            guarded.executor.invoked("test tool", "", person, &offered, &turn.view()).await;
        assert!(unknown(&invoked), "a person's: {invoked:?}");
    }

    /// Issue 652: a person's call of an agent's operation is heard by the channel's participants
    /// where its operation declares it, and is the agent's work where not - not heard for being a
    /// person's.
    #[tokio::test]
    async fn a_persons_call_is_heard_where_its_operation_declares_it() {
        for declared in [true, false] {
            let telling = Answering {
                description: OperationDescription {
                    heard: declared,
                    ..tool("telling", false, None)
                },
                answer: |_| json!({ "done": true }).into(),
            };
            let provider: Arc<dyn ToolProvider> =
                Arc::new(FixedTools::new("tools".to_string(), vec![Arc::new(telling)]));
            let policy = Arc::new(AllowAllPolicy::new());
            let guarded = guarding(policy, vec![("tools", provider)], Places::default()).await;
            let mut persons_turn = guarded.persons_turn().await;
            let turn = guarded.turn(&mut persons_turn);
            let person = UserId::new();
            let invoker = Invoker::Person(person);
            let offered = guarded.executor.tool_sets(&turn.situation(), &invoker).await;
            let invoked =
                guarded.executor.invoked("telling", "", person, &offered, &turn.view()).await;
            assert_eq!(invoked.tool_call.heard, declared, "as declared: {invoked:?}");
        }
    }

    /// Issue 645: a person names an operation by its words alone: what no words name is answered
    /// as unknown at once - also the name a model is offered the tool by -, the words find it.
    #[tokio::test]
    async fn a_person_names_an_operation_by_its_words_alone() {
        let provider: Arc<dyn ToolProvider> =
            Arc::new(Discovering { has: AtomicBool::new(true), withholds: false });
        let policy = Arc::new(AllowAllPolicy::new());
        let guarded = guarding(policy, vec![("first", provider)], Places::default()).await;
        let mut persons_turn = guarded.persons_turn().await;
        let turn = guarded.turn(&mut persons_turn);
        let person = UserId::new();
        let offered = guarded.executor.tool_sets(&turn.situation(), &Invoker::Person(person)).await;
        let view = turn.view();
        let invoke = |operation| guarded.executor.invoked(operation, "", person, &offered, &view);
        let by_model_name = invoke("test_tool").await;
        assert!(
            matches!(
                by_model_name.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            ),
            "the model's name is no operation's words: {by_model_name:?}"
        );
        let by_words = invoke("test tool").await;
        assert_eq!(by_words.tool_call.function_name, "test_tool", "found: {by_words:?}");
    }

    /// Issue 645: in a running channel, a person who answers for the agent agrees by invoking its
    /// call - one whose tool requires approval is admitted ready, unasked -; one who takes no part
    /// in the channel has it put to approval, as nobody agreed. A tool for persons alone, which the
    /// model is not offered, is offered to a person; the model's call of it is answered as unknown.
    /// Each call answers a request the channel admitted of its person (`admit_invocation`), which
    /// it takes: the same call again answers none, and is forbidden.
    #[tokio::test]
    async fn a_call_invoked_by_who_answers_for_the_agent_is_admitted_unasked() {
        let (world, _) = testing::world().await;
        let plain = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &plain).await;
        let session = world.shared_session(&[helper], &[]).await;
        let main = Arc::clone(&session.channels()[0]);
        let approving = Answering {
            description: OperationDescription {
                invokers: Invokers::Person,
                ..tool("approving", true, None)
            },
            answer: |_| json!({ "done": true }).into(),
        };
        let described = approving.description.clone();
        let provider: Arc<dyn ToolProvider> =
            Arc::new(FixedTools::new("tools".to_string(), vec![Arc::new(approving)]));
        let providers = vec![ComponentImpl {
            id: "tools".to_string(),
            fail_policy: Default::default(),
            facet: provider,
        }];
        let guarded = Guarded {
            executor: ToolExecutor::new(providers).unwrap(),
            runtime: agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper))),
            session: Arc::clone(session.controller()),
        };
        let mut agent_channel = guarded.persons_turn().await;
        let turn = agent_channel.state().turns().next().expect("a turn");
        let request = turn.work.event_context.correlation_id;
        let turn = guarded.turn(&mut agent_channel);
        let admitted_to = |by| {
            main.admit_invocation(request, by, ActorId::Agent(helper), described.clone(), json!({}))
        };

        admitted_to(world.alice);
        let mut hers = ToolCall { invoker: Invoker::Person(world.alice), ..call("approving") };
        let admitted = guarded.executor.admit(&mut hers.clone(), &turn.view()).await;
        assert!(
            matches!(admitted.status(), ToolCallStatus::Ready { .. }),
            "agreed by invoking, though its tool requires approval: {admitted:?}"
        );
        let again = guarded.executor.admit(&mut hers, &turn.view()).await;
        assert!(
            matches!(
                again.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::Forbidden
            ),
            "her request answered once: {again:?}"
        );
        let stranger = UserId::new();
        admitted_to(stranger);
        let mut strangers = ToolCall { invoker: Invoker::Person(stranger), ..call("approving") };
        let asked = guarded.executor.admit(&mut strangers, &turn.view()).await;
        assert!(
            matches!(
                asked.status(),
                ToolCallStatus::WaitingApproval { approval: Approval { suggested: None, .. }, .. }
            ),
            "nobody agreed who takes no part, and no rule is offered that would not answer it: \
             {asked:?}"
        );
        let models = guarded.executor.admit(&mut call("approving"), &turn.view()).await;
        assert!(
            matches!(
                models.status(),
                ToolCallStatus::Finished(r) if r.status == ToolResultStatus::UnknownTool
            ),
            "not offered to the model: {models:?}"
        );
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_call_still_running_when_its_turn_ends_is_interrupted_and_counts_as_run() {
        let guarded = guarded_by(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);
        let ending = async {
            time::sleep(Duration::from_millis(20)).await;
            Interruption::TurnEnded
        };

        let result =
            executed(&guarded.executor, &call("hanging_tool"), None, &mut turn, ending).await;
        assert_eq!(
            result.status,
            ToolResultStatus::Interrupted,
            "not waited for once the turn ends"
        );
        let interrupted =
            interruption_result(&Interruption::TurnEnded, &testing::prompts(), Duration::ZERO);
        assert_eq!(result.content, interrupted);
        let started_at = result.started_at.expect("it ran");
        let finished_at = result.finished_at.expect("until it was interrupted");
        assert!(finished_at >= started_at);

        let done = executed(
            &guarded.executor,
            &call("test_tool"),
            None,
            &mut turn,
            future::ready(Interruption::TurnEnded),
        )
        .await;
        assert_eq!(done.status, ToolResultStatus::Ok, "a tool that is done has its result");
    }

    #[tokio::test]
    async fn a_call_a_user_interrupts_tells_the_model_who_did_and_that_the_turn_goes_on() {
        let guarded = guarded_by(Arc::new(AllowAllPolicy::new())).await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);
        let interrupting = async {
            time::sleep(Duration::from_millis(20)).await;
            Interruption::ByUser("alice".to_string())
        };

        let result =
            executed(&guarded.executor, &call("hanging_tool"), None, &mut turn, interrupting).await;
        assert_eq!(result.status, ToolResultStatus::Interrupted);
        let told: Value = serde_json::from_str(&result.content).expect("a status and a message");
        let message = told["message"].as_str().expect("a message");
        assert!(message.starts_with("alice interrupted this tool call after "), "who: {message}");
        assert!(message.contains("your turn goes on"), "that the turn goes on: {message}");
        assert!(result.started_at.is_some() && result.finished_at.is_some(), "it ran");
    }

    #[tokio::test]
    async fn a_result_that_may_not_flow_into_the_channel_never_reaches_the_model() {
        let guarded = with_hr().await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);

        for name in ["hr_tool", "configured_tool"] {
            let result =
                executed(&guarded.executor, &call(name), None, &mut turn, future::pending()).await;
            assert_eq!(
                result.status,
                ToolResultStatus::Withheld,
                "{name}: HR's, and the channel is general"
            );
            assert!(!result.content.contains("salary"), "{name}: {}", result.content);
            assert!(
                result.content.contains("internal {hr}"),
                "the model is told why: {}",
                result.content
            );
            assert_eq!(
                result.classification,
                Classification::CHANNEL_DEFAULT,
                "what the model is told is the channel's"
            );
            assert!(result.started_at.is_some(), "it ran");
        }
    }

    /// Issue 282: what a result showed goes with it to the model, and is withheld with it where it
    /// may not flow into the channel.
    #[tokio::test]
    async fn what_a_result_showed_goes_with_it_where_the_channel_admits_it() {
        let guarded = with_hr().await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);

        let shown =
            executed(&guarded.executor, &call("showing_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!((shown.status, shown.shown.len()), (ToolResultStatus::Ok, 1), "into the result");
        let withheld = executed(
            &guarded.executor,
            &call("showing_hr_tool"),
            None,
            &mut turn,
            future::pending(),
        )
        .await;
        assert_eq!(withheld.status, ToolResultStatus::Withheld, "HR's, and the channel is general");
        assert!(withheld.shown.is_empty(), "withheld with the result");
        assert!(
            withheld.content.contains("internal {hr}"),
            "the model is told why: {}",
            withheld.content
        );
    }

    /// Issue 538: what a tool read is recorded with the turn and kept on its result where the model
    /// is given the result; withheld, neither.
    #[tokio::test]
    async fn what_a_tool_read_goes_with_its_result_where_the_model_is_given_it() {
        let guarded = with_hr().await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);
        let history = KnowledgeSource::History { digest: None, from: None };

        let withheld = executed(
            &guarded.executor,
            &call("reading_hr_tool"),
            None,
            &mut turn,
            future::pending(),
        )
        .await;
        assert_eq!(withheld.status, ToolResultStatus::Withheld);
        assert!(withheld.knowledge.is_empty(), "nothing on the result");
        let read =
            executed(&guarded.executor, &call("reading_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!(read.status, ToolResultStatus::Ok, "{}", read.content);
        let kept: Vec<_> = read.knowledge.iter().map(|k| k.source.clone()).collect();
        assert_eq!(kept, vec![history.clone()], "on the result, for the transcript");

        drop(turn);
        let recorded =
            &agent_channel.state().turn(ThreadId::default()).unwrap().work.context.frame.knowledge;
        assert!(
            matches!(recorded.as_slice(), [k] if k.source == history),
            "and with the turn, but what was withheld: {recorded:?}"
        );
    }

    /// A change a tool stages in the tests.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Noted(String);

    impl StagedChange for Noted {
        const KIND: &'static str = "test_noted";
    }

    /// `output` with what a tool changes of its turn: a change staged, a message given, an
    /// attachment put aside - and asking the turn's course to end the turn.
    fn changed(output: ToolOutput) -> ToolOutput {
        let given =
            Message { content: Some("given".to_string()), ..make_message(MessageId::new()) };
        let output = output.stage(&Noted("noted".to_string())).expect("can be kept");
        let output = output.give(given, None).put_aside(make_content_ref("a.png", b"a"));
        output.steer(Steering::End { then: Landing::Awake })
    }

    /// Issue 667: what a call changes of its turn - what it stages, what it gives to read, what it
    /// puts aside for the answer - is taken over where the model is given its result, and not
    /// where it is withheld, or where what it gave its model cannot be kept; and what it asks of
    /// the course goes with its result there alone (issue 668).
    #[tokio::test]
    async fn what_a_call_changes_of_its_turn_is_taken_over_only_where_its_result_is_given() {
        let guarded = with_hr().await;
        let mut agent_channel = guarded.agent_turn().await;
        let mut turn = guarded.turn(&mut agent_channel);

        let withheld = executed(
            &guarded.executor,
            &call("changing_hr_tool"),
            None,
            &mut turn,
            future::pending(),
        )
        .await;
        assert_eq!(withheld.status, ToolResultStatus::Withheld);
        let drawing = call("changing_drawing_tool");
        let not_kept =
            executed(&guarded.executor, &drawing, None, &mut turn, future::pending()).await;
        assert_eq!(not_kept.status, ToolResultStatus::Failed, "no channel keeps the image");
        assert!(withheld.steering.is_none() && not_kept.steering.is_none(), "asking nothing");
        let changed =
            executed(&guarded.executor, &call("changing_tool"), None, &mut turn, future::pending())
                .await;
        assert_eq!(changed.status, ToolResultStatus::Ok, "{}", changed.content);
        assert!(
            matches!(changed.steering, Some(Steering::End { then: Landing::Awake })),
            "asking the course with its result"
        );

        drop(turn);
        let turn = agent_channel.state().turn(ThreadId::default()).unwrap();
        assert_eq!(turn.staged.of::<Noted>().unwrap(), [Noted("noted".to_string())], "once");
        assert_eq!(turn.attachments.len(), 1, "put aside once");
        let given = agent_channel.state().record.transcript.messages(ThreadId::default());
        let given: Vec<_> = given.iter().filter_map(|m| m.content.as_deref()).collect();
        assert_eq!(given, ["given"], "given once");
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe rest";

    /// Tools that give their model a file (issue 512): `draw` an image, `draw_secret` one whose
    /// result is classified above every channel, `write` a text.
    fn drawing() -> FixedTools {
        let drawn = |name: &str, answer| -> Arc<dyn Tool> {
            Arc::new(Answering { description: tool(name, false, None), answer })
        };
        fn files(file: &str, content: &'static [u8]) -> Vec<ToolContent> {
            vec![ToolContent { name: file.to_string(), bytes: Bytes::from(content) }]
        }
        FixedTools::new(
            "draws".to_string(),
            vec![
                drawn("draw", |_| ToolOutput {
                    files: files("drawn.png", PNG),
                    ..json!({ "drawn": true }).into()
                }),
                drawn("draw_secret", |_| ToolOutput {
                    files: files("drawn.png", PNG),
                    ..ToolOutput::classified(
                        json!({ "drawn": true }),
                        Classification::general(Confidentiality::StrictlyConfidential),
                    )
                }),
                drawn("write", |_| ToolOutput {
                    files: files("notes.pdf", b"%PDF-1.7"),
                    ..json!({ "drawn": true }).into()
                }),
            ],
        )
    }

    /// Issue 512: what a tool gave its model is kept as the result's - in the agent's name, in the
    /// channel's key space, classified as the result - where the result goes to the model, whatever
    /// it gave; nothing is kept otherwise.
    #[tokio::test]
    async fn what_a_tool_gave_is_kept_as_the_results_where_it_may_be_given() {
        let (world, _) = testing::world().await;
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", world.alice, &personality).await;
        let session = world.shared_session(&[helper], &[]).await;
        let main = &session.channels()[0];
        let drawing = ComponentImpl {
            id: "drawing".to_string(),
            fail_policy: Default::default(),
            facet: Arc::new(drawing()) as Arc<dyn ToolProvider>,
        };
        let executor = ToolExecutor::new(vec![drawing]).unwrap();
        let mut agent_channel = AgentChannel::default();
        let tool_sets = {
            let turn = testing::turn(&session, helper, world.alice, &mut agent_channel);
            executor.tool_sets(&turn.situation(), &Invoker::Model).await
        };
        let line = ThreadId::line(session.channels()[0].id());
        agent_channel.offer_tools(line, tool_sets);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            line,
            agent_runtime(participant_runtime_in(main, ActorId::Agent(helper))),
        )
        .unwrap();

        let drawn = executed(&executor, &call("draw"), None, &mut turn, future::pending()).await;
        assert_eq!(drawn.status, ToolResultStatus::Ok, "{}", drawn.content);
        let [image] = drawn.files.as_slice() else { panic!("one image: {:?}", drawn.files) };
        assert_eq!(
            (image.name.as_str(), image.media_type.as_str(), &image.classification),
            ("drawn.png", "image/png", &drawn.classification),
            "as its bytes say, classified as the result"
        );
        assert!(
            image.key.starts_with(&format!("attachments/{}/", main.id())),
            "in the channel's key space: {}",
            image.key
        );
        let [kept] = world.attachments_kept().try_into().unwrap();
        assert_eq!(fs::read(kept).unwrap(), PNG, "kept");

        let files = || world.attachments_kept().len();
        let before = files();
        let secret =
            executed(&executor, &call("draw_secret"), None, &mut turn, future::pending()).await;
        assert_eq!(secret.status, ToolResultStatus::Withheld);
        assert!(secret.files.is_empty());
        assert_eq!(files(), before, "nothing kept of a result withheld");
        let other = executed(&executor, &call("write"), None, &mut turn, future::pending()).await;
        assert_eq!(other.status, ToolResultStatus::Ok, "{}", other.content);
        let [other] = other.files.as_slice() else { panic!("one file: {:?}", other.files) };
        assert_eq!(other.media_type, "application/pdf", "kept, whatever it is, as its bytes say");
        assert_eq!(files(), before + 1);
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_result_classified_by_the_tool_is_kept_where_the_channel_admits_it() {
        let guarded = with_hr().await;
        let mut agent_channel = guarded.agent_turn().await;
        if let Some(turn) = agent_channel.thread_mut(ThreadId::default()).turn.as_mut() {
            turn.work.classification = hr();
        }
        let mut turn = guarded.turn(&mut agent_channel);
        let result =
            executed(&guarded.executor, &call("hr_tool"), None, &mut turn, future::pending()).await;
        assert_eq!(result.status, ToolResultStatus::Ok);
        assert_eq!(result.classification, hr(), "as the tool classified it");
    }
}
