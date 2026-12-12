//! `CallPolicy`: the policy of calls (issue 645, T9.4 of the architecture review) - what the
//! kernel decides of a call an agent's work makes, of three parts, asked in this order: whether
//! the access policy lets it be called (`CallTool`), what the strongest rule of the system, the
//! session and the channel decides of it (issue 13), and whether a person who invoked it agreed to
//! it by invoking it. A call refused by the first two asks nothing more.
//!
//! The rules of the places keep their names - `ApprovalRule`, `approval_rules`, stored and given
//! over REST -: the policy is what they decide together with the others. A place's `deny` holds
//! for every invoker. A person who answers for the agent - who may approve its calls
//! (`ChannelLoop::may_approve`) - agrees by invoking, where the channel's approver lets one
//! approver's answer decide (`ApprovalStrategy::Any`): their call runs unasked, also where its
//! tool or a rule of a place would ask, and its record names them as who approved it. Any other
//! person's call is put to the approver, as a call whose tool requires approval is - otherwise
//! they would have the agent act with its owner's rights, asked of no one -; so is one of a person
//! who answers for the agent where the approver needs more answers than theirs, which they give
//! there as everyone does. A call of the model, or of the agent itself, is decided by the rules
//! and its tool's own flag.
//!
//! Who invoked a call is the agent side's word, which the kernel does not take for a person: a
//! call said to be a person's is admitted only as the one the request answered by its work stands
//! for, which the channel's door admitted of them (`ChannelLoop::take_invocation`) - else it is
//! forbidden.

use super::ParticipantRuntime;
use caelumora_api::runtime::CallPermit;
use caelumora_domain::actor::{ActorId, EventId};
use caelumora_domain::approval::{
    ApprovalDecision, ApprovalRule, ApprovalRuleId, ApprovalStrategy, RuleDecision,
};
use caelumora_domain::operation::Invoker;
use caelumora_domain::tool::ToolCall;
use caelumora_domain::user::UserId;
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext};
use chrono::Utc;
use std::sync::Arc;
use tracing::warn;

/// The policy of the calls an agent makes in its channel (issue 645): the access policy, the
/// rules of the system, and the agent's runtime there - which holds the controllers of its session
/// and channel, whose rules are read as they stand when a call is decided, and reaches the running
/// channel, which says who answers for the agent.
#[derive(Debug)]
pub(super) struct CallPolicy {
    access_policy: Arc<dyn AccessPolicy>,
    system: Arc<[ApprovalRule]>,
    participant: ParticipantRuntime,
    /// The event the work answers: for a person's call, the request they were admitted with.
    answers: EventId,
}

impl CallPolicy {
    /// The policy of the calls of the agent `participant` is the runtime of, by `access_policy`
    /// and the rules of the system `system`, for the work that answers the event `answers`.
    pub(super) fn new(
        access_policy: Arc<dyn AccessPolicy>,
        system: Arc<[ApprovalRule]>,
        participant: ParticipantRuntime,
        answers: EventId,
    ) -> Self {
        Self { access_policy, system, participant, answers }
    }

    /// How `call`, made in `acting` - the agent's context for the work -, is admitted:
    /// `Forbidden` where the access policy does not let it be called, and for a call a person
    /// invoked that is not one they were admitted to invoke - the request the work answers
    /// (`ChannelLoop::take_invocation`), which it takes; `Denied` where a rule of a place denies
    /// it, whoever invoked it; for a call a person invoked, `Agreed` where they answer for the
    /// agent and their answer alone decides (`agreement`), else asked of a person - explicitly
    /// where a rule asks; for any other, asked explicitly where a rule asks, else `Open`, its
    /// tool's flag deciding.
    pub(super) async fn admit(&self, acting: &SecurityContext, call: &ToolCall) -> CallPermit {
        let call_tool = ActionType::CallTool(call);
        if self.access_policy.require(acting, call_tool, |_| ()).await.is_err() {
            return CallPermit::Forbidden;
        }
        if let Invoker::Person(person) = call.invoker {
            if !self.invoked_by(person, call) {
                warn!(
                    actor = %self.participant.actor,
                    "A call said to be invoked by {person} answers no request of theirs"
                );
                return CallPermit::Forbidden;
            }
        }
        let rule = self.place_rule(call);
        if let Some((rule, RuleDecision::Deny)) = rule {
            return CallPermit::Denied(rule);
        }
        let asks = matches!(rule, Some((_, RuleDecision::Ask)));
        match call.invoker {
            Invoker::Person(person) => match self.agreement(person).await {
                Some(agreement) => CallPermit::Agreed(agreement),
                None => CallPermit::Ask { explicit: asks },
            },
            Invoker::Model | Invoker::Agent if asks => CallPermit::Ask { explicit: true },
            Invoker::Model | Invoker::Agent => CallPermit::Open,
        }
    }

    /// Whether `call` is one `person` was admitted to invoke of the agent, by the request the work
    /// answers (`ChannelLoop::take_invocation`): not where the channel does not run.
    fn invoked_by(&self, person: UserId, call: &ToolCall) -> bool {
        let Some(running) = self.participant.channel_loop() else { return false };
        let agent = self.participant.actor;
        running.take_invocation(self.answers, person, agent, &call.function_name)
    }

    /// The agreement of `person`, who invoked a call of the agent: their record of approving it,
    /// named as the channel names them, where they answer for the agent
    /// (`ChannelLoop::may_approve`) and the channel's approver lets one approver's answer decide
    /// (`ApprovalStrategy::Any`, as a channel without one does). `None` otherwise, and where the
    /// channel does not run, the agent cannot be read or the person does not take part: then
    /// nobody agreed.
    async fn agreement(&self, person: UserId) -> Option<ApprovalDecision> {
        let strategy = self.participant.channel().approval_strategy().unwrap_or_default();
        if strategy != ApprovalStrategy::Any {
            return None;
        }
        let running = self.participant.channel_loop()?;
        let by = ActorId::User(person);
        let name = running.actor(by)?.name().to_string();
        let agent = self.participant.actor.as_agent_id()?;
        let attributes = match self.participant.agent_attributes(agent).await {
            Ok(attributes) => attributes,
            Err(e) => {
                warn!(%agent, "The agent of a call a person invoked could not be read: {e}");
                return None;
            }
        };
        running.may_approve(person, &attributes).await.then(|| ApprovalDecision {
            by,
            name,
            by_rule: None,
            at: Utc::now(),
        })
    }

    /// The rule of a place that denies `call` now, if one does (issue 13): asked again as an
    /// admitted call is run, since one may have been set while it waited.
    pub(super) fn rule_denying(&self, call: &ToolCall) -> Option<ApprovalRuleId> {
        match self.place_rule(call)? {
            (rule, RuleDecision::Deny) => Some(rule),
            (_, RuleDecision::Ask | RuleDecision::Allow) => None,
        }
    }

    /// The rule of a place that decides `call` now, if one does, with what it decides of it: the
    /// strongest of the system's, the session's and the channel's, as their controllers hold them.
    fn place_rule(&self, call: &ToolCall) -> Option<(ApprovalRuleId, RuleDecision)> {
        let session = self.participant.session_controller().load();
        let channel = self.participant.channel();
        let rules =
            self.system.iter().chain(&session.approval_rules).chain(&channel.approval_rules);
        ApprovalRule::decide(rules, call, session.id, channel.id, Utc::now())
            .map(|(rule, decision)| (rule.id, decision))
    }
}
