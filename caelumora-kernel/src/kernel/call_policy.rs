//! `CallPolicy`: the policy of calls (issue 645, T9.4 of the architecture review) - what the
//! kernel decides of a call an agent's work makes: whether the access policy lets it be called
//! (`CallTool`), what the strongest rule of the system, the session and the channel decides of it
//! (issue 13), whether a person who invoked it agreed to it by invoking it, and else whether a
//! person is asked - by a rule, its invoker or its tool's own flag - and could be. A call refused
//! by the first two is refused whoever agreed.
//!
//! The rules of the places keep their names - `ApprovalRule`, `approval_rules`, stored and given
//! over REST -: the policy is what they decide together with the others. A place's `deny` holds
//! for every invoker. A person who answers for the agent - who may approve its calls
//! (`ChannelLoop::may_approve`) - agrees by invoking, where the channel's approver decides by `Any`
//! (`ApprovalStrategy::Any`) or it has none: their call runs unasked, also where its tool or a
//! rule of a place would ask, and its record names them as who approved it. Any other person's
//! call is put to the approver, as a call whose tool requires approval is - otherwise they would
//! have the agent act with its owner's rights, asked of no one -, and is answered there by a click
//! alone: a person's rules answer the model's calls and their own invocations, never another's
//! (`UserActor::answer_by_rule`). So is one of a person who answers for the agent put where the
//! approver decides by `Majority` or `All`, also where they alone may approve, which they answer
//! there as everyone does. A call of the model, or of the agent itself, is decided by the rules and
//! its tool's own flag. A call that would be put to a person so is refused at once where the
//! channel has no approver (`CallPermit::Unapprovable`): nobody could decide it, and its agent's
//! thread would wait for it for ever (issue 610).
//!
//! What a person's call asks in their own name - whether they answer for the agent - is asked
//! before anything is asked of the agent on their word (SECURITY.md, *The order*, rule 3): first
//! whether the call is theirs at all, then their agreement, then the access policy and the rules.
//!
//! Who invoked a call is the agent side's word, which the kernel does not take for admitting a
//! person's: a call said to be a person's is admitted only as the one the request answered by its
//! work stands for, which the channel's door admitted of them, with the arguments read of their
//! line (`ChannelLoop::take_invocation`) - else it is forbidden. To whom the call is given whole,
//! its invoker, is the word of the plugin of the agent side, as its visibility is (SECURITY.md).

use super::ParticipantRuntime;
use caelumora_api::runtime::CallPermit;
use caelumora_domain::actor::{ActorId, EventId};
use caelumora_domain::approval::{
    ApprovalDecision, ApprovalRule, ApprovalRuleId, ApprovalStrategy, RuleDecision,
};
use caelumora_domain::operation::{Invoker, OperationDescription};
use caelumora_domain::tool::ToolCall;
use caelumora_domain::user::UserId;
use caelumora_security::{ActionType, Enforcement, SecurityContext};
use chrono::Utc;
use tracing::warn;

/// The policy of the calls an agent makes in its channel (issue 645): of the agent's runtime there,
/// which lends the access policy and the rules of the system, and the controllers of its session
/// and channel, whose rules are read as they stand when a call is decided, and reaches the running
/// channel, which says who answers for the agent.
#[derive(Debug)]
pub(super) struct CallPolicy {
    participant: ParticipantRuntime,
    /// The event the work answers: for a person's call, the request they were admitted with.
    answers: EventId,
}

impl CallPolicy {
    /// The policy of the calls of the agent `participant` is the runtime of, for the work that
    /// answers the event `answers`.
    pub(super) fn new(participant: ParticipantRuntime, answers: EventId) -> Self {
        Self { participant, answers }
    }

    /// How `call` of the operation `declared`, made in `acting`, the agent's context for the work,
    /// is admitted: `Forbidden` for a call a person invoked that is not one they were admitted to
    /// invoke - the request the work answers (`ChannelLoop::take_invocation`), which it takes -,
    /// and where the access policy does not let it be called; `Denied` where a rule of a place
    /// denies it, whoever invoked it; for a call a person invoked, `Agreed` where they answer for
    /// the agent and their answer alone decides (`agreement`, asked first: their own), else put to
    /// a person; for any other, put to a person where a rule asks or its tool requires approval
    /// (`OperationDescription::requires_approval`), else `Unasked`. A call put to a person is
    /// asked - explicitly where a rule asks -, or `Unapprovable` where the channel has no approver.
    pub(super) async fn admit(
        &self,
        acting: &SecurityContext,
        call: &ToolCall,
        declared: &OperationDescription,
    ) -> CallPermit {
        let agreement = match call.invoker {
            Invoker::Person(person) if !self.takes_invocation(person, call) => {
                warn!(
                    actor = %self.participant.actor,
                    "A call said to be invoked by {person} answers no request of theirs"
                );
                return CallPermit::Forbidden;
            }
            Invoker::Person(person) => self.agreement(person).await,
            Invoker::Model | Invoker::Agent => None,
        };
        let call_tool = ActionType::CallTool(call);
        let policy = self.participant.access_policy();
        if policy.require(acting, call_tool, |_| ()).await.is_err() {
            return CallPermit::Forbidden;
        }
        let rule = self.place_rule(call);
        if let Some((rule, RuleDecision::Deny)) = rule {
            return CallPermit::Denied(rule);
        }
        let explicit = matches!(rule, Some((_, RuleDecision::Ask)));
        let asked = match (call.invoker, agreement) {
            (_, Some(agreement)) => return CallPermit::Agreed(agreement),
            (Invoker::Person(_), None) => true,
            (Invoker::Model | Invoker::Agent, None) => explicit || declared.requires_approval,
        };
        match (asked, self.participant.channel().approval_strategy()) {
            (false, _) => CallPermit::Unasked,
            (true, Some(_)) => CallPermit::Ask { explicit },
            (true, None) => CallPermit::Unapprovable,
        }
    }

    /// Takes the invocation of `call` by `person` - whether it is one they were admitted to invoke
    /// of the agent, by the request the work answers, with the arguments read of their line
    /// (`ChannelLoop::take_invocation`), taken once -: not where the channel does not run.
    fn takes_invocation(&self, person: UserId, call: &ToolCall) -> bool {
        let Some(running) = self.participant.channel_loop() else { return false };
        let agent = self.participant.actor;
        running.take_invocation(self.answers, person, agent, call)
    }

    /// The agreement of `person`, who invoked a call of the agent: their record of approving it,
    /// named as the channel names them, where they answer for the agent
    /// (`ChannelLoop::may_approve`) and the channel's approver decides by `Any`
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
        running.may_approve(person, &attributes, by).await.then(|| ApprovalDecision {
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
        let system = self.participant.approval_rules();
        let rules = system.iter().chain(&session.approval_rules).chain(&channel.approval_rules);
        ApprovalRule::decide(rules, call, session.id, channel.id, Utc::now())
            .map(|(rule, decision)| (rule.id, decision))
    }
}
