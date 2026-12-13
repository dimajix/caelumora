//! The approval of tool calls: who is asked and how their answers decide (`Approver`,
//! `ApprovalStrategy`), what an approval asks (`Approval`, put to people as an `Inquiry` of
//! `crate::inquiry`), and the answers to it and how it stands (`ApprovalVerdict`,
//! `ApprovalDecision`, `ApprovalStatus`). The standing decisions on calls - the rules - are
//! `rule`'s, the reading of a command line for them `shell`'s.

mod rule;
mod shell;

pub use rule::{
    ApprovalRule, ApprovalRuleId, ArgumentMatcher, Coverage, Reach, RuleDecision, RuleError,
    ToolMatcher, MAX_EQUALS_CHARS, MAX_PATTERN_CHARS, MAX_PERSONAL_RULES, MAX_SHELL_WORDS,
    MAX_WORD_CHARS, PROPOSED_SHELL_WORDS,
};

use crate::actor::ActorId;
use crate::agent::AgentId;
use crate::inquiry::InquiryId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

define_id!(ApproverId);

/// The approver of a channel (`ApproverActor` in the kernel): the one that puts the calls an agent
/// waits for to those who may approve them, and decides by their answers as its `strategy` says.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approver {
    pub id: ApproverId,
    pub strategy: ApprovalStrategy,
}

impl Approver {
    /// A new approver, deciding by `strategy`.
    pub fn new(strategy: ApprovalStrategy) -> Self {
        Self { id: ApproverId::new(), strategy }
    }
}

/// How an approver decides by the answers of those who may approve (`decide`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ApprovalStrategy {
    /// Approved by the first who approves; denied once all have denied.
    #[default]
    Any,
    /// Approved by more than half, denied by at least half.
    Majority,
    /// Approved once all have approved; denied by the first who denies.
    All,
}

impl ApprovalStrategy {
    /// The decision this strategy reaches from `responses` - each person's answer, whether they
    /// approved -, counting the answers of `approvers` - those who may approve - and only theirs:
    /// who may not does not count, either way. `None` while it waits for more answers. Without
    /// anyone who may approve, it is unapprovable.
    pub fn decide(
        &self,
        approvers: &[ActorId],
        responses: &HashMap<ActorId, bool>,
    ) -> Option<ApprovalStatus> {
        let user_count = approvers.len();
        if user_count == 0 {
            return Some(ApprovalStatus::Unapprovable);
        }
        let counted = || {
            responses.iter().filter(|(id, _)| approvers.contains(id)).map(|(_, approved)| *approved)
        };
        let approved_count = counted().filter(|&approved| approved).count();
        let denied_count = counted().filter(|&approved| !approved).count();
        let total_responses = counted().count();

        match self {
            ApprovalStrategy::Any => {
                if approved_count > 0 {
                    Some(ApprovalStatus::Approved)
                } else if total_responses >= user_count && denied_count == user_count {
                    Some(ApprovalStatus::Denied)
                } else {
                    None
                }
            }
            ApprovalStrategy::Majority => {
                if approved_count > user_count / 2 {
                    Some(ApprovalStatus::Approved)
                } else if denied_count >= user_count.div_ceil(2) {
                    Some(ApprovalStatus::Denied)
                } else {
                    None
                }
            }
            ApprovalStrategy::All => {
                if approved_count >= user_count {
                    Some(ApprovalStatus::Approved)
                } else if denied_count > 0 {
                    Some(ApprovalStatus::Denied)
                } else {
                    None
                }
            }
        }
    }
}

/// What an approval asks of people (`Inquiry::Approval`): whether a call may run. `explicit` if a
/// rule of a place asked for this very call to be decided by a person - no rule of a person answers
/// it -; `suggested`, what other calls are like this one, as its tool says - the matcher a rule
/// derived from it is offered with -, `None` where no rule a person could keep can be derived
/// (issue 400).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explicit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested: Option<ToolMatcher>,
}

/// The approver's decision on the approval `id` of the call of agent `agent_id` - which `agent_id`
/// routes to the agent that asked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalVerdict {
    pub id: InquiryId,
    pub agent_id: AgentId,
    /// Who decided (issue 419): those whose answers made the decision, as the approver counted
    /// them, empty where nobody's did: it timed out, or nobody may approve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<ApprovalDecision>,
}

impl ApprovalVerdict {
    /// A decision on the approval `id` of agent `agent_id`, before the approver says whose answers
    /// made it.
    pub fn new(id: InquiryId, agent_id: AgentId) -> Self {
        Self { id, agent_id, decisions: Vec::new() }
    }
}

/// One person's part in an approval (issue 419): `by`, called `name` then,
/// answered at `at`, by their rule `by_rule` if one answered for them
/// (issue 13). What a person's answer says of them, and what the record of
/// a call keeps of whoever's answers decided it - the reader of the message
/// sees by whom it was approved or denied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalDecision {
    pub by: ActorId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_rule: Option<ApprovalRuleId>,
    pub at: DateTime<Utc>,
}

/// The approver's verdict on an approval - a person's answer is whether they approved
/// (`Answer::Approval`, `ApprovalStrategy::decide`). Where the call stands meanwhile is its
/// `ToolCallStatus` (issue 165).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ApprovalStatus {
    /// It may run.
    Approved,
    /// Those who may approve denied it.
    Denied,
    /// Nobody decided on it in time.
    Timeout,
    /// Nobody may decide on it: nobody taking part may approve its agent's calls, or its agent
    /// left before anyone decided (issues 14, 46, 645) - the approver's verdict alone, never a
    /// person's answer.
    Unapprovable,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user::UserId;

    /// A person's answer that approves.
    const YES: bool = true;
    /// A person's answer that denies.
    const NO: bool = false;

    /// What `strategy` decides of `approvers` people, of whom the first
    /// answered as `answers` says, and one who may not approve approved.
    fn decided(
        strategy: ApprovalStrategy,
        approvers: usize,
        answers: &[bool],
    ) -> Option<ApprovalStatus> {
        let approvers: Vec<ActorId> =
            (0..approvers).map(|_| ActorId::User(UserId::new())).collect();
        let mut responses: HashMap<ActorId, bool> =
            approvers.iter().copied().zip(answers.iter().copied()).collect();
        responses.insert(ActorId::User(UserId::new()), YES);
        strategy.decide(&approvers, &responses)
    }

    #[test]
    fn each_strategy_decides_by_the_answers_of_those_who_may_approve() {
        use ApprovalStatus::{Approved, Denied, Unapprovable};
        use ApprovalStrategy::{All, Any, Majority};
        for strategy in [Any, Majority, All] {
            let nobody = decided(strategy, 0, &[]);
            assert_eq!(nobody, Some(Unapprovable), "{strategy:?}: nobody may approve");
            assert_eq!(
                decided(strategy, 3, &[]),
                None,
                "{strategy:?}: nobody answered; who may not approve does not count"
            );
        }

        assert_eq!(decided(Any, 3, &[NO, YES]), Some(Approved), "one approval is enough");
        assert_eq!(decided(Any, 3, &[NO, NO]), None, "denied only once all denied");
        assert_eq!(decided(Any, 3, &[NO, NO, NO]), Some(Denied));

        assert_eq!(decided(Majority, 3, &[YES]), None);
        assert_eq!(decided(Majority, 3, &[YES, YES]), Some(Approved), "more than half");
        assert_eq!(decided(Majority, 4, &[YES, YES, NO]), None, "half is no majority");
        assert_eq!(
            decided(Majority, 4, &[NO, NO]),
            Some(Denied),
            "half denied: no majority can come"
        );
        assert_eq!(decided(Majority, 3, &[NO, NO]), Some(Denied));

        assert_eq!(decided(All, 3, &[YES, YES]), None);
        assert_eq!(decided(All, 3, &[YES, YES, YES]), Some(Approved));
        assert_eq!(decided(All, 3, &[YES, NO]), Some(Denied), "one denial ends it");
        assert_eq!(decided(All, 3, &[NO]), Some(Denied), "the first denial ends it");
    }
}
