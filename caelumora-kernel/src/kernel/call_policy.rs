//! `CallPolicy`: the policy of calls (issue 645, T9.4 of the architecture review) - what the
//! kernel decides of a call an agent's work makes, of three parts: whether the access policy lets
//! it be called (`CallTool`), what the strongest rule of the system, the session and the channel
//! decides of it (issue 13), and whether a person who invoked it agreed to it by invoking it.
//!
//! The rules of the places keep their names - `ApprovalRule`, `approval_rules`, stored and given
//! over REST -: the policy is what they decide together with the others. A place's `deny` holds
//! for every invoker. A person who answers for the agent - who may approve its calls
//! (`ApproveAgent`) - agrees by invoking: their call runs unasked, also where its tool or a rule
//! of a place would ask, and its record names them as who approved it. Any other person's call is
//! put to whoever answers for the agent, as a call whose tool requires approval is: otherwise they
//! would have the agent act with its owner's rights, asked of no one. A call of the model is
//! decided as before: by the rules, and its tool's own flag.

use caelumora_api::runtime::CallPermit;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Agent;
use caelumora_domain::approval::{ApprovalDecision, ApprovalRule, ApprovalRuleId, RuleDecision};
use caelumora_domain::channel::Channel;
use caelumora_domain::operation::Invoker;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::Session;
use caelumora_domain::tool::ToolCall;
use caelumora_security::{
    AccessPolicy, AccessQuestions, ActionType, Enforcement, SecurityContext, Verb, APPROVE,
};
use chrono::Utc;
use std::sync::Arc;

/// The policy of the calls an agent makes in a channel (issue 645): the access policy, and the
/// rules of the system, of the channel's session and of the channel as they stand.
#[derive(Debug)]
pub(super) struct CallPolicy {
    access_policy: Arc<dyn AccessPolicy>,
    system: Arc<[ApprovalRule]>,
    session: Arc<Session>,
    channel: Arc<Channel>,
}

impl CallPolicy {
    /// The policy of the calls made in `channel` of `session`, by `access_policy` and the rules of
    /// the system `system`, of the session and of the channel.
    pub(super) fn new(
        access_policy: Arc<dyn AccessPolicy>,
        system: Arc<[ApprovalRule]>,
        session: Arc<Session>,
        channel: Arc<Channel>,
    ) -> Self {
        Self { access_policy, system, session, channel }
    }

    /// How `call`, made in `acting` - the agent's context for the work -, is admitted:
    /// `Forbidden` where the access policy does not let it be called; `Denied` where a rule of a
    /// place denies it, whoever invoked it; for a call a person invoked, `Agreed` with
    /// `agreement` where they gave it (`agreement`), else asked of a person - explicitly where a
    /// rule asks; for any other, asked explicitly where a rule asks, else `Open`, its tool's flag
    /// deciding.
    pub(super) async fn admit(
        &self,
        acting: &SecurityContext,
        call: &ToolCall,
        agreement: Option<ApprovalDecision>,
    ) -> CallPermit {
        let call_tool = ActionType::CallTool(call);
        if self.access_policy.require(acting, call_tool, |_| ()).await.is_err() {
            return CallPermit::Forbidden;
        }
        let rule = self.place_rule(call);
        if let Some((rule, RuleDecision::Deny)) = rule {
            return CallPermit::Denied(rule);
        }
        let asks = matches!(rule, Some((_, RuleDecision::Ask)));
        match (call.invoker, agreement) {
            (Invoker::Person(_), Some(agreement)) => CallPermit::Agreed(agreement),
            (Invoker::Person(_), None) => CallPermit::Ask { explicit: asks },
            (Invoker::Model | Invoker::Agent, _) if asks => CallPermit::Ask { explicit: true },
            (Invoker::Model | Invoker::Agent, _) => CallPermit::Open,
        }
    }

    /// The agreement of `person`, who invoked a call of the agent that has `agent` attributes,
    /// asked in `context` - theirs, as the channel admits what they send -: their record of
    /// approving it, named `name`, where they answer for the agent (`ApproveAgent`, issue 14);
    /// `None` otherwise.
    pub(super) async fn agreement(
        &self,
        person: ActorId,
        context: &SecurityContext,
        name: String,
        agent: &SecurityAttributes,
    ) -> Option<ApprovalDecision> {
        let answers = self.access_policy.may::<Agent>(context, Verb::Custom(&APPROVE), agent).await;
        answers.then(|| ApprovalDecision { by: person, name, by_rule: None, at: Utc::now() })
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
    /// strongest of the system's, the session's and the channel's.
    fn place_rule(&self, call: &ToolCall) -> Option<(ApprovalRuleId, RuleDecision)> {
        let (session, channel) = (&self.session, &self.channel);
        let rules =
            self.system.iter().chain(&session.approval_rules).chain(&channel.approval_rules);
        ApprovalRule::decide(rules, call, session.id, channel.id, Utc::now())
            .map(|(rule, decision)| (rule.id, decision))
    }
}
