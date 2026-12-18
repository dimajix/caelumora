//! A tool call that waits for people (issue 648): put to them as an `Inquiry` - for their approval
//! before it runs, or for their answers to the questions its tool asks - and answered by them: what
//! a person replies (`InquiryReply`), made by their actor into their answer (`Answer`).
//!
//! An inquiry has one lifecycle, whatever it waits for: an agent puts it, people answer it, and who
//! decides it ends it. Who that is is its kind's: an approval the channel's approver, by its
//! strategy over who may approve, by its decision or by closing it once its agent no longer waits;
//! questions the agent that asked, by the first answer that counts, closing them as they are
//! answered or declined. The turn whose call waits is the record of every inquiry
//! (`TurnState::pending_inquiries`): an agent that resumes it puts its inquiries again, under the
//! same ids.

use crate::actor::ActorId;
use crate::agent::AgentId;
use crate::approval::{Approval, ApprovalDecision};
use crate::channel::{ChannelId, ThreadId};
use crate::operation::Invoker;
use crate::question::{Questions, Response};
use crate::session::SessionId;
use crate::tool::ToolCall;
use crate::user::UserId;
use serde::{Deserialize, Serialize};
use std::fmt;

define_id!(InquiryId);

/// A tool call an agent waits for, as it is put to people: for their approval before it runs, or
/// for their answers to the questions its tool asks - and so who decides it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Inquiry {
    /// Whether it may run (issue 13): decided by the channel's approver, by its strategy over who
    /// may approve.
    Approval(Asked<Approval>),
    /// The answers it runs with (issue 165), with every addressee found (`Addressee::Actor`):
    /// settled by the first answer that counts, for the agent that asked.
    Questions(Asked<Questions>),
}

/// A call put to people, waiting for what `asks` says: where and by whom it was made, on whose
/// request, and the call itself - with how its tool describes it (`ToolCall::description`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asked<K> {
    /// The inquiry's, from the agent's request to its end - not the model's call id, which some
    /// backends repeat.
    pub id: InquiryId,
    pub session_id: SessionId,
    pub channel_id: ChannelId,
    /// The thread of the turn whose call waits (issue 595).
    pub thread_id: ThreadId,
    pub agent_id: AgentId,
    /// Who caused the call - the initiator of the turn that made it (`EventContext::initiator_id`,
    /// issue 432): whoever asked the agent, or whoever asked whoever asked; the agent itself where
    /// nobody did.
    pub initiator_id: ActorId,
    pub tool_call: ToolCall,
    #[serde(flatten)]
    pub asks: K,
}

impl<K> Asked<K> {
    /// On whose request the call was made, if not of its agent's own accord: what whoever answers
    /// it is shown beside the call.
    pub fn on_request_of(&self) -> Option<ActorId> {
        (self.initiator_id != ActorId::Agent(self.agent_id)).then_some(self.initiator_id)
    }
}

impl Asked<Approval> {
    /// Whether a rule of `user` may answer it (issue 645): not where a rule of a place asked for a
    /// person's own decision (`Approval::explicit`), nor where another person invoked the call - no
    /// rule answers what someone else chose to invoke; a person's own invocation, and the model's
    /// calls, it may.
    pub fn may_be_answered_by_a_rule_of(&self, user: UserId) -> bool {
        !self.asks.explicit
            && !matches!(self.tool_call.invoker, Invoker::Person(person) if person != user)
    }
}

impl Inquiry {
    /// Its id, whatever it waits for.
    pub fn id(&self) -> InquiryId {
        match self {
            Inquiry::Approval(asked) => asked.id,
            Inquiry::Questions(asked) => asked.id,
        }
    }

    /// To whom alone it is shown, if not to every user of the channel: to those asked, for
    /// sensitive questions.
    pub fn shown_to(&self) -> Option<Vec<ActorId>> {
        match self {
            Inquiry::Approval(_) => None,
            Inquiry::Questions(asked) => asked.asks.shown_to(),
        }
    }

    /// Whether it asks `viewer`: an approval asks everyone - who may approve is the approver's to
    /// count, as it counts an answer -, questions those they are put to (`Questions::is_asked`).
    pub fn is_asked(&self, viewer: ActorId) -> bool {
        match self {
            Inquiry::Approval(_) => true,
            Inquiry::Questions(asked) => asked.asks.is_asked(viewer),
        }
    }
}

/// A person's answer to an inquiry, as their actor sends it, and so whom it goes to: who decides
/// the inquiry.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// To an approval, for the approvers, which hold the inquiry - which agent asked they tell from
    /// it, never from the answer (issue 567): whether they approve, and their part alone (issue
    /// 419) - who, named as then, the rule of theirs that answered if one did, and when -, set by
    /// their actor.
    Approval { approved: bool, decision: ApprovalDecision },
    /// To the questions of agent `agent_id`, for it alone: one response per question, in their
    /// order.
    Responses { agent_id: AgentId, responses: Vec<Response> },
    /// To the questions of agent `agent_id`, for it alone: declined by saying so. A message said
    /// instead declines them as the agent hears it, without an answer (`ToolStep::spoken`, issue
    /// 690).
    Declined { agent_id: AgentId },
}

impl Answer {
    /// The agent it goes to: the one whose questions it answers; `None` for an answer to an
    /// approval, which goes to the approvers.
    pub fn asker(&self) -> Option<AgentId> {
        match self {
            Answer::Approval { .. } => None,
            Answer::Responses { agent_id, .. } | Answer::Declined { agent_id } => Some(*agent_id),
        }
    }
}

/// Shows what an answer is, never what responses say: they may be sensitive.
impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Answer::Approval { approved, decision } => f
                .debug_struct("Approval")
                .field("approved", approved)
                .field("decision", decision)
                .finish(),
            Answer::Responses { agent_id, responses } => f
                .debug_struct("Responses")
                .field("agent_id", agent_id)
                .field("responses", &responses.len())
                .finish(),
            Answer::Declined { agent_id } => {
                f.debug_struct("Declined").field("agent_id", agent_id).finish()
            }
        }
    }
}

/// What a person replies to an inquiry, before their actor makes it their answer (`Answer`), adding
/// what only it knows: their part in an approval, the agent that asked questions.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InquiryReply {
    /// To an approval: whether they approve the call.
    Approval { approved: bool },
    /// To questions: one response per question, in their order.
    Responses(Vec<Response>),
    /// To questions: declined.
    Declined,
}

/// Shows what a reply is, never what responses say: they may be sensitive.
impl fmt::Debug for InquiryReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InquiryReply::Approval { approved } => {
                f.debug_struct("Approval").field("approved", approved).finish()
            }
            InquiryReply::Responses(responses) => {
                f.debug_tuple("Responses").field(&responses.len()).finish()
            }
            InquiryReply::Declined => f.write_str("Declined"),
        }
    }
}

/// Inquiries for the tests of this crate and of others.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::{Asked, InquiryId};
    use crate::actor::ActorId;
    use crate::agent::AgentId;
    use crate::approval::Approval;
    use crate::channel::{ChannelId, ThreadId};
    use crate::question::testing::make_questions;
    use crate::question::Questions;
    use crate::session::SessionId;
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolCall;

    /// What agent `agent_id` asks to be approved in the line of channel `channel_id` of session
    /// `session_id`, of its own accord: a call of `test_tool`, described so, without a matcher
    /// suggested.
    pub fn make_asked_approval(
        session_id: SessionId,
        channel_id: ChannelId,
        agent_id: AgentId,
    ) -> Asked<Approval> {
        Asked {
            id: InquiryId::new(),
            session_id,
            channel_id,
            thread_id: ThreadId::line(channel_id),
            agent_id,
            initiator_id: ActorId::Agent(agent_id),
            tool_call: ToolCall {
                description: Some("call test_tool".to_string()),
                ..make_tool_call("test_tool")
            },
            asks: Approval::default(),
        }
    }

    /// What agent `agent_id` asks in the line of channel `channel_id` of session `session_id` by a
    /// call of `ask`, of its own accord: one question without choices, put to `addressee`.
    pub fn make_asked_questions(
        session_id: SessionId,
        channel_id: ChannelId,
        agent_id: AgentId,
        addressee: ActorId,
    ) -> Asked<Questions> {
        Asked {
            id: InquiryId::new(),
            session_id,
            channel_id,
            thread_id: ThreadId::line(channel_id),
            agent_id,
            initiator_id: ActorId::Agent(agent_id),
            tool_call: make_tool_call("ask"),
            asks: make_questions(addressee),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{make_asked_approval, make_asked_questions};
    use super::{Asked, Inquiry};
    use crate::actor::ActorId;
    use crate::agent::AgentId;
    use crate::approval::Approval;
    use crate::channel::ChannelId;
    use crate::operation::Invoker;
    use crate::session::SessionId;
    use crate::tool::ToolCall;
    use crate::user::UserId;

    #[test]
    fn an_approval_asks_everyone_and_is_shown_to_everyone() {
        let inquiry = Inquiry::Approval(make_asked_approval(
            SessionId::new(),
            ChannelId::new(),
            AgentId::new(),
        ));
        assert!(inquiry.is_asked(ActorId::User(UserId::new())), "anyone is asked an approval");
        assert_eq!(inquiry.shown_to(), None, "an approval is shown to every user");
    }

    /// Issue 645: a person's rule answers the model's calls and their own invocations, never what
    /// another person invoked, nor what a rule of a place asked a person to decide.
    #[test]
    fn a_rule_answers_no_one_elses_invocation() {
        let (alice, bob) = (UserId::new(), UserId::new());
        let models = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        let invoked_by = |person| Asked {
            tool_call: ToolCall { invoker: Invoker::Person(person), ..models.tool_call.clone() },
            ..models.clone()
        };
        let explicit =
            Asked { asks: Approval { explicit: true, suggested: None }, ..models.clone() };
        assert!(models.may_be_answered_by_a_rule_of(alice), "the model's call");
        assert!(invoked_by(alice).may_be_answered_by_a_rule_of(alice), "her own invocation");
        assert!(!invoked_by(bob).may_be_answered_by_a_rule_of(alice), "his invocation");
        assert!(!explicit.may_be_answered_by_a_rule_of(alice), "asked of a person by a place");
    }

    #[test]
    fn an_ask_is_written_under_its_kind_with_what_it_asks_beside_the_call() {
        let plain = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        let explicit = Approval { explicit: true, suggested: None };
        let inquiry = Inquiry::Approval(Asked { asks: explicit, ..plain.clone() });
        let json = serde_json::to_value(&inquiry).unwrap();
        assert_eq!(json["approval"]["id"], serde_json::json!(inquiry.id()), "{json}");
        assert_eq!(json["approval"]["explicit"], true, "beside the call: {json}");
        assert_eq!(serde_json::from_value::<Inquiry>(json).unwrap(), inquiry);
        let json = serde_json::to_value(Inquiry::Approval(plain.clone())).unwrap();
        assert!(json["approval"].get("explicit").is_none(), "nothing written of a plain one");
        let read = serde_json::from_value::<Inquiry>(json).unwrap();
        assert_eq!(read, Inquiry::Approval(plain), "and nothing written is read as plain");
    }

    #[test]
    fn questions_ask_those_they_are_put_to_and_sensitive_ones_are_shown_to_them_alone() {
        let alice = ActorId::User(UserId::new());
        let bob = ActorId::User(UserId::new());
        let mut asked =
            make_asked_questions(SessionId::new(), ChannelId::new(), AgentId::new(), alice);
        let inquiry = Inquiry::Questions(asked.clone());
        assert!(inquiry.is_asked(alice), "the questions are put to alice");
        assert!(!inquiry.is_asked(bob), "they are not put to bob");
        assert_eq!(inquiry.shown_to(), None, "questions not sensitive are shown to every user");
        asked.asks.sensitive = true;
        let sensitive = Inquiry::Questions(asked);
        assert_eq!(sensitive.shown_to(), Some(vec![alice]), "sensitive ones to those asked alone");
        let json = serde_json::to_value(&sensitive).unwrap();
        assert_eq!(json["questions"]["id"], serde_json::json!(sensitive.id()), "{json}");
        assert!(json["questions"]["questions"].is_array(), "beside the call: {json}");
        assert_eq!(json["questions"]["sensitive"], true, "{json}");
        assert_eq!(
            serde_json::from_value::<Inquiry>(json).unwrap(),
            sensitive,
            "read back as written"
        );
    }

    /// Issue 648: an inquiry names on whose request its call was made, where another than its
    /// agent caused it.
    #[test]
    fn an_inquiry_names_on_whose_request_its_call_was_made() {
        let own = make_asked_approval(SessionId::new(), ChannelId::new(), AgentId::new());
        assert_eq!(own.on_request_of(), None, "of its agent's own accord");
        let alice = ActorId::User(UserId::new());
        let asked = Asked { initiator_id: alice, ..own };
        assert_eq!(asked.on_request_of(), Some(alice), "on alice's request");
        let json = serde_json::to_value(Inquiry::Approval(asked)).unwrap();
        assert_eq!(json["approval"]["initiator_id"], serde_json::json!(alice), "{json}");
    }

    #[test]
    fn a_reply_is_written_under_its_kind() {
        use super::InquiryReply;
        use crate::question::Response;
        let approved = InquiryReply::Approval { approved: true };
        let json = serde_json::to_value(&approved).unwrap();
        assert_eq!(json, serde_json::json!({ "approval": { "approved": true } }));
        let responses = InquiryReply::Responses(vec![Response::Text { text: "Kaya".to_string() }]);
        let json = serde_json::to_value(&responses).unwrap();
        assert_eq!(json, serde_json::json!({ "responses": [{ "kind": "text", "text": "Kaya" }] }));
        assert_eq!(serde_json::to_value(InquiryReply::Declined).unwrap(), "declined");
        let read = serde_json::from_value::<InquiryReply>(serde_json::json!("declined")).unwrap();
        assert_eq!(read, InquiryReply::Declined);
        assert_eq!(format!("{responses:?}"), "Responses(1)", "never what it says");
    }
}
