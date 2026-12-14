//! What the tests of several crates read of a history held in memory, and how they record in it by
//! hand (issues 392, 599): its items and messages as they stand, what a message was produced from,
//! and what happened, recorded without an envelope where a context says. Nothing in production
//! reads a history so: the items are read from the store (`HistoryStore::page`), and so is what a
//! message was produced from (`HistoryStore::said`); and what a channel records comes in an
//! envelope (`History::enter`, `Recorded::of`).

use super::{fold, Audience, History, HistoryEntry, Recorded};
use crate::actor::{ActorEvent, ActorId, EventContext};
use crate::chain::{Chain, Position};
use crate::confidentiality::Classification;
use crate::digest::Digest;
use crate::message::{Message, MessageId};
use crate::work::TurnId;
use chrono::{DateTime, Utc};
use std::collections::HashMap;

/// The items of `history` as they stand, in the order they happened: every
/// message said, with every change since folded into it, and the marks of
/// turns, steps, commands, activities and compactions; no change, which is in
/// the message it changes. What a store derives as its items
/// (`StandingItems`), read by the one rule of folding (`fold`).
pub fn items_of(history: &History) -> Vec<HistoryEntry> {
    let mut folded: HashMap<Position, Message> =
        fold(history.entries()).into_iter().map(|(node, message)| (node.seq, message)).collect();
    history
        .entries()
        .filter_map(|node| match &node.entry.entry {
            HistoryEntry::Said { .. } => {
                folded.remove(&node.seq).map(|message| HistoryEntry::Said { message })
            }
            entry => entry.is_item().then(|| entry.clone()),
        })
        .collect()
}

/// The messages of `history` as they stand (`items_of`).
pub fn messages_of(history: &History) -> Vec<Message> {
    items_of(history).iter().filter_map(HistoryEntry::said).cloned().collect()
}

/// What `history` recorded the message `id` was produced from, and in which
/// turn (`HistoryEntry::context`); `None` if its holder did not produce it.
pub fn recorded_context(
    history: &History,
    id: MessageId,
) -> Option<(Option<Digest>, Digest, TurnId)> {
    let said = history
        .entries()
        .rev()
        .find(|node| node.entry.entry.said().is_some_and(|message| message.id == id))?;
    said.entry.entry.context()
}

/// What the tests build a history with by hand (issue 599): messages said, items and changes,
/// each recorded where a context says, as a channel records what comes in an envelope.
impl Chain<Recorded> {
    /// Appends `msgs`, each said where `context` says, as `push` records it.
    pub fn extend(&mut self, context: &EventContext, msgs: Vec<Message>) {
        for m in msgs {
            self.push(context, m);
        }
    }

    /// Appends `msg`, said where `context` says - with what it was produced from, if it says.
    pub fn push(&mut self, context: &EventContext, msg: Message) {
        self.record(context, HistoryEntry::Said { message: msg });
    }

    /// Records `item` where `context` says, what happened that is no change of a message
    /// (`is_item`): a message said - as `push` records it, with what it was produced from -, how a
    /// turn ended (issue 258), after its messages, where a step of its plan began (issue 263),
    /// before the messages of the step, a command carried out (issue 269) or an activity ended
    /// (issue 284), before the turn's end, a compaction (issue 16), before what replaced the older
    /// messages, someone added or removed (issue 408). A change is recorded by its own method -
    /// `modify`, `revoke` and `reclassify`, which say whether it applies, and `fit_into`, which
    /// always records.
    pub(crate) fn record(&mut self, context: &EventContext, item: HistoryEntry) {
        debug_assert!(item.is_item(), "a change is recorded by its own method");
        self.enter(delivered(item, context));
    }

    /// Records where `context` says that the message `modified.id` reads as `modified` from now
    /// on (issue 234). `false`, and nothing is recorded, if there is no such message or it cannot
    /// be modified so as it stands (`Message::modify`): taken back, or by another sender; one
    /// before what it holds is recorded (`is_changed`).
    pub fn modify(&mut self, context: &EventContext, modified: Message) -> bool {
        self.enter(delivered(HistoryEntry::Modified { message: modified }, context))
    }

    /// Records where `context` says that the message `id` was taken back at `at` (issue 234).
    /// `false`, and nothing is recorded, if there is no such message or it was taken back
    /// already; one before what it holds is recorded (`is_changed`).
    pub fn revoke(&mut self, context: &EventContext, id: MessageId, at: DateTime<Utc>) -> bool {
        self.enter(delivered(HistoryEntry::Revoked { message: id, at }, context))
    }

    /// Records where `context` says that message `id` is classified `classification` from now on
    /// (issue 133). `false`, and nothing is recorded, if there is no such message or it was taken
    /// back (`Message::reclassify`); one before what it holds is recorded (`is_changed`).
    pub fn reclassify(
        &mut self,
        context: &EventContext,
        id: MessageId,
        classification: Classification,
    ) -> bool {
        let reclassified = HistoryEntry::Reclassified { message: id, classification };
        self.enter(delivered(reclassified, context))
    }

    /// Records where `context` says that the channel is classified `channel` now, which every
    /// message said so far fits into from now on (`Classification::fitted_into`), in the system's
    /// name, as the channel tells it (`ActorEvent::ChannelFitted`, issue 650).
    pub fn fit_into(&mut self, context: &EventContext, channel: &Classification) {
        self.enter(delivered(HistoryEntry::Fitted { channel: channel.clone() }, context));
    }
}

/// That `participant` joined, by their own act.
pub fn joined(participant: ActorId) -> HistoryEntry {
    HistoryEntry::ParticipantJoined {
        participant,
        name: String::new(),
        by: participant,
        by_name: String::new(),
        at: Utc::now(),
        into_channel: false,
    }
}

/// Every event the history records, each with its sender - `agent` unless it is a user's, an
/// approver's or the channel's -, about `user`, with every kind of time an event can hold: what
/// the tests of the history and of its digests judge every recorded event by.
#[expect(clippy::too_many_lines, reason = "a fixture of every kind of event, one each")]
pub fn recorded_events(agent: ActorId, user: ActorId) -> Vec<(ActorId, ActorEvent)> {
    use crate::actor::{Rejection, RequestReason, RetryTarget};
    use crate::agent::RetryRefused;
    use crate::approval::{ApprovalDecision, ApprovalStatus, ApprovalVerdict, ApproverId};
    use crate::channel::{ChannelId, ThreadId, ThreadOrigin};
    use crate::confidentiality::Visibility;
    use crate::context::FrameRef;
    use crate::digest;
    use crate::digest::message_chain;
    use crate::inquiry::testing::{make_asked_approval, make_asked_questions};
    use crate::inquiry::{Answer, Inquiry, InquiryId};
    use crate::message::testing::{id, make_message};
    use crate::message::MessageRole;
    use crate::operation::{CallVisibility, Invoker};
    use crate::session::SessionId;
    use crate::tool::testing::make_tool_call;
    use crate::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use crate::turn::GivenUpReason;
    let turn_id = TurnId::new();
    let heard = Message {
        sender_id: agent,
        role: MessageRole::Assistant,
        content: Some("hello".to_string()),
        ..make_message(id(1))
    };
    let step = Message { internal: true, ..heard.clone() };
    let transcript = message_chain(None, &heard);
    let ActorId::Agent(agent_id) = agent else { panic!("{agent} is no agent") };
    let ActorId::User(person) = user else { panic!("{user} is no user") };
    let hidden = |name: &str, invoker| ToolCall {
        visibility: CallVisibility::HIDDEN,
        invoker,
        ..make_tool_call(name)
    };
    // Its reasoning and a call of its own its owner's, produced in a turn from what it saw.
    let thinking = Message {
        reasoning: Some("weighing".to_string()),
        reasoning_visibility: Visibility::Owner,
        tool_calls: vec![hidden("recall", Invoker::Model)],
        turn_id: Some(turn_id),
        ..heard.clone()
    }
    .produced_from_context(Some(transcript), digest::frame(&FrameRef::default()));
    // A call the person asked for, which only they see whole.
    let called =
        Message { tool_calls: vec![hidden("run", Invoker::Person(person))], ..heard.clone() };
    // A call that ran, approved by the person at a time, and its result.
    let decision =
        ApprovalDecision { by: user, name: "user".to_string(), by_rule: None, at: Utc::now() };
    let ran = Message {
        tool_results: vec![ToolCallResult {
            started_at: Some(Utc::now()),
            finished_at: Some(Utc::now()),
            decisions: vec![decision],
            ..ToolCallResult::of(
                &make_tool_call("look"),
                ToolResultStatus::Ok,
                "found".to_string(),
                Default::default(),
            )
        }],
        ..heard.clone()
    };
    // A message as it reads after it was changed, and taken back.
    let changed =
        Message { modified: Some(Utc::now()), revoked: Some(Utc::now()), ..heard.clone() };
    let approver = ActorId::Approver(ApproverId::new());
    let (session, channel) = (SessionId::new(), ChannelId::new());
    let approval = make_asked_approval(session, channel, agent_id);
    let decided = |status| ActorEvent::InquiryDecided {
        verdict: ApprovalVerdict::new(approval.id, agent_id),
        status,
    };
    let questions = |sensitive| {
        let mut asked = make_asked_questions(session, channel, agent_id, user);
        asked.asks.sensitive = sensitive;
        ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked), to: None }
    };
    let by_agent = [
        ActorEvent::CompleteMessageGenerated(heard.clone()),
        ActorEvent::CompleteMessageGenerated(step),
        ActorEvent::CompleteMessageGenerated(thinking),
        ActorEvent::CompleteMessageGenerated(called),
        ActorEvent::CompleteMessageGenerated(ran),
        ActorEvent::MessageModified(changed),
        ActorEvent::MessageGiven { message: heard.clone() },
        ActorEvent::MessageWithdrawn { message: heard.id, at: Utc::now() },
        ActorEvent::ThreadOpened {
            thread: ThreadId::new(),
            origin: ThreadOrigin { thread: ThreadId::new(), message: heard.id },
        },
        ActorEvent::ThreadClosed { thread: ThreadId::new() },
        ActorEvent::ThreadDelegated {
            thread: ThreadId::new(),
            recipient: agent,
            recipient_name: "agent".to_string(),
        },
        ActorEvent::ContextCompacted { turn_id, from: transcript, to: transcript },
        ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: false },
        ActorEvent::TurnFinished { turn_id, messages: Vec::new(), deferred: true },
        ActorEvent::TurnGivenUp { turn_id, reason: GivenUpReason::Left },
        ActorEvent::PlanStepStarted {
            turn_id,
            step_index: 0,
            total_steps: 1,
            description: "first".to_string(),
        },
        ActorEvent::CommandExecuted {
            command: "compact".to_string(),
            args: String::new(),
            output: "done".to_string(),
            to: None,
            turn_id: Some(turn_id),
        },
        ActorEvent::ActivityFinished {
            turn_id,
            activity: "compacting".to_string(),
            output: "done".to_string(),
        },
        ActorEvent::ParticipantJoined {
            participant: user,
            name: "user".to_string(),
            into_channel: false,
        },
        ActorEvent::ParticipantLeft {
            participant: user,
            name: "user".to_string(),
            until: Position::new(3),
            out_of_channel: false,
        },
        ActorEvent::MessageModified(heard.clone()),
        ActorEvent::MessageRevoked { message: heard.id, at: Utc::now() },
        ActorEvent::MessageReclassified {
            message: heard.id,
            classification: Classification::PUBLIC,
        },
        ActorEvent::CommandExecuted {
            command: "mark".to_string(),
            args: String::new(),
            output: "yours".to_string(),
            to: Some(user),
            turn_id: Some(turn_id),
        },
        ActorEvent::CommandExecuted {
            command: "agent wakeup".to_string(),
            args: String::new(),
            output: "woke".to_string(),
            to: None,
            turn_id: None,
        },
        ActorEvent::CommandFailed {
            command: "mark".to_string(),
            reason: "no".to_string(),
            to: user,
            turn_id: None,
        },
        ActorEvent::RetryAccepted { target: RetryTarget::Turn(turn_id) },
        ActorEvent::RetryRefused {
            target: RetryTarget::Turn(turn_id),
            reason: RetryRefused::NotLast,
        },
        ActorEvent::ChainCutOff { message: heard.id, max_agent_hops: 3, not_asked: vec![agent] },
        ActorEvent::ResponderUndecided { message: heard.id },
        ActorEvent::NotDrawnIn { message: heard.id, mentioned: vec![agent] },
        ActorEvent::EventRejected {
            rejected: "MessageModified".to_string(),
            message: Some(heard.id),
            reason: Rejection::Invalid,
        },
        ActorEvent::ResponseRequested { reason: RequestReason::Mentioned },
        ActorEvent::HistoryShared {
            participant: user,
            from: Position::new(3),
            by: agent,
            by_name: "agent".to_string(),
        },
        ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None },
        ActorEvent::InquiryWithdrawn { id: approval.id },
        questions(false),
        questions(true),
        ActorEvent::InquiryClosed { id: InquiryId::new(), shown_to: None },
        ActorEvent::InquiryClosed { id: InquiryId::new(), shown_to: Some(vec![user]) },
    ];
    let mut events: Vec<(ActorId, ActorEvent)> =
        by_agent.into_iter().map(|event| (agent, event)).collect();
    events.extend([
        (
            user,
            ActorEvent::CommandRequested {
                command: "mark".to_string(),
                args: "it".to_string(),
                agent,
            },
        ),
        (user, ActorEvent::RetryRequested { target: RetryTarget::Turn(turn_id), author: agent }),
        (
            user,
            ActorEvent::InquiryAnswered {
                id: approval.id,
                answer: Answer::Approval {
                    approved: true,
                    decision: ApprovalDecision {
                        by: user,
                        name: "user".to_string(),
                        by_rule: None,
                        at: Default::default(),
                    },
                },
            },
        ),
        (
            approver,
            ActorEvent::EventRefused {
                to: user,
                refused: "InquiryAnswered".to_string(),
                message: None,
                reason: Rejection::Forbidden,
            },
        ),
        (
            approver,
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None },
        ),
        (approver, ActorEvent::InquiryClosed { id: approval.id, shown_to: None }),
        (
            approver,
            ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: Some(user) },
        ),
        (
            ActorId::Delegate(ThreadId::new()),
            ActorEvent::GivenToRead { recipient: agent, message: heard.clone() },
        ),
        (approver, decided(ApprovalStatus::Approved)),
        (approver, decided(ApprovalStatus::Denied)),
        (approver, decided(ApprovalStatus::Timeout)),
        (approver, decided(ApprovalStatus::Unapprovable)),
        (ActorId::System, ActorEvent::ChannelFitted { channel: Classification::PUBLIC }),
    ]);
    events
}

/// `entry` as every channel delivers it, sent by whom it names (`named_sender`), where `context`
/// says and in its chain: what a test records by hand. Its head names the entry's sender, not the
/// context's - as the sender and the initiator, without a name -, so that it is delivered again
/// from the history as from its sender.
fn delivered(entry: HistoryEntry, context: &EventContext) -> Recorded {
    let sender = named_sender(&entry);
    let head = EventContext {
        sender_id: sender,
        initiator_id: sender,
        sender_name: String::new(),
        ..context.clone()
    };
    Recorded::new(entry, sender, Audience::Everybody, &head)
}

/// Whom `entry` names as having done what it records: the sender of a message said or modified,
/// the actor of a turn's mark, whoever added or removed a participant; nobody known for a
/// revocation, a withdrawal or a reclassification; the system for a fitting, the channel's word.
fn named_sender(entry: &HistoryEntry) -> ActorId {
    match entry {
        HistoryEntry::Said { message }
        | HistoryEntry::Given { message }
        | HistoryEntry::Modified { message } => message.sender_id,
        HistoryEntry::TurnFinished { actor, .. }
        | HistoryEntry::TurnGivenUp { actor, .. }
        | HistoryEntry::PlanStepStarted { actor, .. }
        | HistoryEntry::CommandExecuted { actor, .. }
        | HistoryEntry::Compacted { actor, .. }
        | HistoryEntry::ActivityFinished { actor, .. }
        | HistoryEntry::CommandFailed { actor, .. }
        | HistoryEntry::RetryAccepted { actor, .. }
        | HistoryEntry::RetryRefused { actor, .. } => *actor,
        HistoryEntry::ParticipantJoined { by, .. }
        | HistoryEntry::ParticipantLeft { by, .. }
        | HistoryEntry::HistoryShared { by, .. }
        | HistoryEntry::ThreadOpened { by, .. }
        | HistoryEntry::ThreadClosed { by, .. }
        | HistoryEntry::ThreadDelegated { by, .. }
        | HistoryEntry::GivenToRead { by, .. }
        | HistoryEntry::CommandRequested { by, .. }
        | HistoryEntry::RetryRequested { by, .. }
        | HistoryEntry::InquiryPut { by, .. }
        | HistoryEntry::InquiryAnswered { by, .. }
        | HistoryEntry::InquiryDecided { by, .. }
        | HistoryEntry::EventRefused { by, .. }
        | HistoryEntry::InquiryWithdrawn { by, .. }
        | HistoryEntry::InquiryClosed { by, .. } => *by,
        HistoryEntry::ChainCutOff { .. }
        | HistoryEntry::ResponderUndecided { .. }
        | HistoryEntry::NotDrawnIn { .. }
        | HistoryEntry::EventRejected { .. }
        | HistoryEntry::ResponseRequested { .. }
        | HistoryEntry::Fitted { .. } => ActorId::System,
        HistoryEntry::Revoked { .. }
        | HistoryEntry::Withdrawn { .. }
        | HistoryEntry::Reclassified { .. } => ActorId::None,
    }
}
