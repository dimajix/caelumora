//! An event on its way through a channel (`Envelope`): when it was sent, where and in which chain
//! (`EventContext`, by the ids `EventId` and `SpanId`), whom it goes to, what is kept of it and
//! how the pieces of a partial message become one (`absorb`) - and what an actor does with one it
//! looks at in its inbox (`Pick`).

use super::{ActorEvent, ActorId, Rejection};
use crate::chain::Position;
use crate::channel::{ChannelId, ThreadId};
use crate::history::{HistoryEntry, Recipients};
use crate::inquiry::{Answer, Inquiry};
use crate::message::Message;
use crate::session::SessionId;
use crate::user::UserId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

define_id!(EventId);
define_id!(SpanId);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventContext {
    pub session_id: SessionId,
    pub channel_id: ChannelId,
    /// The thread of its channel it happens in (issue 557): the channel's line (`ThreadId::line`)
    /// unless it was made for another. `next` keeps it.
    pub thread_id: ThreadId,
    pub sender_id: ActorId,
    pub sender_name: String,
    /// Its own id, new for every envelope (issue 352).
    pub event_id: EventId,
    /// The event it answers - the `event_id` of what it follows in its chain -, nil for what
    /// answers none.
    pub correlation_id: EventId,
    /// What one initial event caused: new where a chain begins (`new`) - a user's action above
    /// all -, kept by `next` for every envelope that follows from it.
    pub span_id: SpanId,
    pub span_depth: i32,
    /// The position in its channel's history of the entry it was delivered
    /// as (issue 417), stamped by the channel as it delivers it: what a
    /// client tells the live event from the item it reads later by. `None`
    /// for what the history does not record, and for what was not
    /// delivered by a channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<Position>,
    /// How many times since the last message of a user an agent's message
    /// made another agent respond (issue 45). A user's message starts at 0;
    /// `next` keeps it, and the moderator counts a hop when it asks an agent
    /// to respond to an agent. Absent in what was stored before it existed.
    #[serde(default)]
    pub agent_hops: u32,
    /// Who caused it - the root of its chain: whoever asked, or whoever
    /// asked whoever asked, and its sender itself when nobody did (issue
    /// 432). `next` keeps it. What the chain is read by - whose authority a
    /// turn hears in (issue 431), who asked for a command carried out -;
    /// the `SecurityContext` names it as well, for the checks made in it.
    pub initiator_id: ActorId,
}

impl EventContext {
    pub fn new(
        session_id: SessionId,
        channel_id: ChannelId,
        sender_id: ActorId,
        sender_name: impl Into<String>,
    ) -> Self {
        Self {
            session_id,
            channel_id,
            thread_id: ThreadId::line(channel_id),
            sender_id,
            sender_name: sender_name.into(),
            event_id: EventId::new(),
            correlation_id: EventId::default(),
            span_id: SpanId::new(),
            span_depth: 0,
            position: None,
            agent_hops: 0,
            initiator_id: sender_id,
        }
    }

    pub fn next(&self, sender_id: ActorId, sender_name: impl Into<String>) -> Self {
        Self {
            session_id: self.session_id,
            channel_id: self.channel_id,
            thread_id: self.thread_id,
            sender_id,
            sender_name: sender_name.into(),
            event_id: EventId::new(),
            correlation_id: self.event_id,
            span_id: self.span_id,
            span_depth: self.span_depth + 1,
            position: None,
            agent_hops: self.agent_hops,
            initiator_id: self.initiator_id,
        }
    }
}

/// What is done with an envelope an actor looks at in its inbox, looking for the next it takes
/// without waiting (`EventReceiver::try_recv_if` of the kernel, issue 435).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// It is taken - ahead of what was passed over before it, if anything was.
    Take,
    /// It stays where it is, to be taken later, and what follows it is looked at.
    PassOver,
    /// It stays where it is, and so does everything behind it: nothing past it is taken.
    Stop,
}

/// What some readers are given of an envelope apart from everybody, in place of what is published
/// (`Envelope::apart`), and who they are.
#[derive(Debug, Clone)]
pub enum Apart {
    /// The person whose call it carries, their call whole (issue 645).
    Invoker(UserId, Envelope),
    /// Whoever may read its sender's context - whom the channel asks -, its reasoning that is the
    /// owner's (issues 628, 630).
    ContextReaders(Envelope),
}

/// An event in a channel, with when it was sent and where it happens and in which chain
/// (`EventContext`). It carries no security context: in whose name it is checked the channel
/// builds itself, as it admits it, from the sender it names (issue 516).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub timestamp: DateTime<Utc>,
    pub context: EventContext,
    pub event: ActorEvent,
}

impl Envelope {
    pub fn new(context: EventContext, event: ActorEvent) -> Self {
        Self { timestamp: Utc::now(), context, event }
    }

    /// The same envelope - sender, context - with `event` instead, e.g. a
    /// moderator passing an answer on.
    pub fn forward(&self, event: ActorEvent) -> Self {
        Self { timestamp: Utc::now(), context: self.context.clone(), event }
    }

    /// Takes `next` in if it is the next piece of the same partial message (issue 626), and
    /// returns whether it did: both a `PartialMessageGenerated`, in the same context but for its
    /// id, and of the same message (`Message::append`: a step of a plan only into a step). It keeps
    /// its id and the time it was sent: a partial is neither recorded nor referred to.
    pub fn absorb(&mut self, next: &Envelope) -> bool {
        let context = EventContext { event_id: self.context.event_id, ..next.context.clone() };
        context == self.context
            && match (&mut self.event, &next.event) {
                (
                    ActorEvent::PartialMessageGenerated(message),
                    ActorEvent::PartialMessageGenerated(piece),
                ) => message.append(piece),
                _ => false,
            }
    }

    /// The thread it happens in (issue 557), the one its context names - `None` if it happens in
    /// the whole channel (`ActorEvent::is_of_thread`), as `Recorded::thread` says of what is
    /// recorded of it.
    pub fn thread(&self) -> Option<ThreadId> {
        self.event.is_of_thread().then_some(self.context.thread_id)
    }

    /// Whether a frontend shows it to `viewer` in the view of its channel's line (issue 557): what
    /// happens in the line or in the whole channel (`thread`), and of every other thread its
    /// approvals and its questions, which its calls wait for (`ActorEvent::is_waited_for`), and a
    /// message heard that addresses the viewer - as a page of the line holds them
    /// (`Filter::shown_in_line`).
    pub fn is_shown_in_line(&self, viewer: ActorId) -> bool {
        let line = ThreadId::line(self.context.channel_id);
        self.event.is_waited_for() || self.addresses(viewer) || self.is_shown_in_thread(line)
    }

    /// Whether it is a message heard that addresses `viewer` (issues 557, 595, 602), by name or as
    /// one of everyone (`Message::addressees`): what a view shows them of a thread it is not of.
    pub fn addresses(&self, viewer: ActorId) -> bool {
        matches!(
            &self.event,
            ActorEvent::CompleteMessageGenerated(message)
                if message.is_heard() && message.addressees.contains(&viewer)
        )
    }

    /// Whether it concerns `viewer` wherever they look (issue 594): an inquiry that asks them
    /// (`Inquiry::is_asked`) - an approval names nobody who may approve it, so it asks everyone -,
    /// and its end: an approval's decision, and the closing of an inquiry where it was shown to
    /// them - to every user unless sensitive -, which does not name whom it asked; but not a
    /// person's answer, which goes to who decides, nor an agent's withdrawal, which goes to the
    /// approvers; a message heard that addresses them (`addresses`) - by its mention, not by the
    /// request to respond that asks them about it (issue 649), so that it agrees with the unread
    /// mark (`Unread::addressed`), which goes by messages: why, CHANNELS.md *Its threads* says.
    pub fn concerns(&self, viewer: ActorId) -> bool {
        match &self.event {
            ActorEvent::InquiryPut { inquiry, .. } => inquiry.is_asked(viewer),
            ActorEvent::InquiryDecided { .. } => true,
            ActorEvent::InquiryClosed { shown_to, .. } => {
                shown_to.as_ref().is_none_or(|shown_to| shown_to.contains(&viewer))
            }
            _ => self.addresses(viewer),
        }
    }

    /// Whether a frontend shows it in the view of the thread `thread` (issue 595): what happens in
    /// that thread or in the whole channel (`thread`) - as a page of one thread holds them
    /// (`Filter::in_thread`).
    pub fn is_shown_in_thread(&self, thread: ThreadId) -> bool {
        self.thread().is_none_or(|happened| happened == thread)
    }

    /// What a channel's history records of this envelope (issue 417): a message said, a step of it
    /// included (issue 258); how a turn ended; where a step of its plan began (issue 263); a
    /// command carried out, with its answer, or not (issue 269) - who asked is the initiator; what
    /// came of what an agent did of its own accord (issue 284); who joined or left, by its sender
    /// (issue 408); a change of a message (issue 234), and the channel's classification its
    /// messages are fitted into (issue 650); what an agent was given, where it stopped reading a
    /// part given (issue 537), and a compaction of its context; the answer to a request to answer
    /// again, a chain cut off, a rejection, a refusal and a request to respond (issue 417); what an
    /// actor's state depends on receiving, to be delivered again from the history (issue 223) - a
    /// command and a request to answer again asked of an agent, approvals, questions asked and
    /// closed. Every mark in the name of its sender, when it was sent. `None` for what the history
    /// does not record: what streams, a beginning whose end is recorded, where an actor stands, a
    /// nudge - recorded as the request it becomes -, and the answers to questions, which go to the
    /// tool alone (issue 165).
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    pub fn entry(&self) -> Option<HistoryEntry> {
        let actor = self.context.sender_id;
        let at = self.timestamp;
        Some(match &self.event {
            ActorEvent::CompleteMessageGenerated(message) => {
                HistoryEntry::Said { message: message.clone() }
            }
            ActorEvent::MessageGiven { message } => {
                HistoryEntry::Given { message: message.clone() }
            }
            ActorEvent::GivenToRead { recipient, message } => HistoryEntry::GivenToRead {
                recipient: *recipient,
                message: message.clone(),
                by: actor,
                at,
            },
            ActorEvent::ContextCompacted { turn_id, from, to } => {
                HistoryEntry::Compacted { turn_id: *turn_id, actor, from: *from, to: *to, at }
            }
            ActorEvent::TurnFinished { turn_id, deferred, .. } => {
                HistoryEntry::TurnFinished { turn_id: *turn_id, actor, at, deferred: *deferred }
            }
            ActorEvent::TurnGivenUp { turn_id, reason } => {
                HistoryEntry::TurnGivenUp { turn_id: *turn_id, actor, reason: reason.clone(), at }
            }
            ActorEvent::PlanStepStarted { turn_id, step_index, total_steps, description } => {
                HistoryEntry::PlanStepStarted {
                    turn_id: *turn_id,
                    actor,
                    step_index: *step_index,
                    total_steps: *total_steps,
                    description: description.clone(),
                    at,
                }
            }
            ActorEvent::CommandExecuted { command, args, output, to, turn_id } => {
                HistoryEntry::CommandExecuted {
                    turn_id: *turn_id,
                    actor,
                    issuer: self.context.initiator_id,
                    command: command.clone(),
                    args: args.clone(),
                    output: output.clone(),
                    to: *to,
                    at,
                }
            }
            ActorEvent::CommandFailed { command, reason, to, turn_id } => {
                HistoryEntry::CommandFailed {
                    turn_id: *turn_id,
                    actor,
                    command: command.clone(),
                    reason: reason.clone(),
                    to: *to,
                    at,
                }
            }
            ActorEvent::RetryAccepted { target } => {
                HistoryEntry::RetryAccepted { target: *target, actor, at }
            }
            ActorEvent::RetryRefused { target, reason } => {
                HistoryEntry::RetryRefused { target: *target, reason: *reason, actor, at }
            }
            ActorEvent::ChainCutOff { message, max_agent_hops, not_asked } => {
                HistoryEntry::ChainCutOff {
                    message: *message,
                    max_agent_hops: *max_agent_hops,
                    not_asked: not_asked.clone(),
                    at,
                }
            }
            ActorEvent::ResponderUndecided { message } => {
                HistoryEntry::ResponderUndecided { message: *message, at }
            }
            ActorEvent::NotDrawnIn { message, mentioned } => {
                HistoryEntry::NotDrawnIn { message: *message, mentioned: mentioned.clone(), at }
            }
            ActorEvent::EventRejected { rejected, message, reason } => {
                HistoryEntry::EventRejected {
                    rejected: rejected.clone(),
                    message: *message,
                    reason: *reason,
                    at,
                }
            }
            ActorEvent::EventRefused { to, refused, message, reason } => {
                HistoryEntry::EventRefused {
                    by: actor,
                    to: *to,
                    refused: refused.clone(),
                    message: *message,
                    reason: *reason,
                    at,
                }
            }
            ActorEvent::ResponseRequested { reason } => {
                HistoryEntry::ResponseRequested { by: actor, reason: *reason, at }
            }
            ActorEvent::ActivityFinished { turn_id, activity, output } => {
                HistoryEntry::ActivityFinished {
                    turn_id: *turn_id,
                    actor,
                    activity: activity.clone(),
                    output: output.clone(),
                    at,
                }
            }
            ActorEvent::ParticipantJoined { participant, name, into_channel } => {
                HistoryEntry::ParticipantJoined {
                    participant: *participant,
                    name: name.clone(),
                    by: actor,
                    by_name: self.context.sender_name.clone(),
                    at,
                    into_channel: *into_channel,
                }
            }
            ActorEvent::ParticipantLeft { participant, name, until, out_of_channel } => {
                HistoryEntry::ParticipantLeft {
                    participant: *participant,
                    name: name.clone(),
                    by: actor,
                    by_name: self.context.sender_name.clone(),
                    until: *until,
                    at,
                    out_of_channel: *out_of_channel,
                }
            }
            ActorEvent::HistoryShared { participant, from, by, by_name } => {
                HistoryEntry::HistoryShared {
                    participant: *participant,
                    from: *from,
                    by: *by,
                    by_name: by_name.clone(),
                    at,
                }
            }
            ActorEvent::ThreadOpened { thread, origin } => HistoryEntry::ThreadOpened {
                thread: *thread,
                origin: *origin,
                by: actor,
                by_name: self.context.sender_name.clone(),
                at,
            },
            ActorEvent::ThreadClosed { thread } => HistoryEntry::ThreadClosed {
                thread: *thread,
                by: actor,
                by_name: self.context.sender_name.clone(),
                at,
            },
            ActorEvent::ThreadDelegated { thread, recipient, recipient_name } => {
                HistoryEntry::ThreadDelegated {
                    thread: *thread,
                    recipient: *recipient,
                    recipient_name: recipient_name.clone(),
                    by: actor,
                    by_name: self.context.sender_name.clone(),
                    at,
                }
            }
            ActorEvent::ChannelFitted { channel } => {
                HistoryEntry::Fitted { channel: channel.clone() }
            }
            ActorEvent::MessageModified(modified) => {
                HistoryEntry::Modified { message: modified.clone() }
            }
            ActorEvent::MessageRevoked { message, at } => {
                HistoryEntry::Revoked { message: *message, at: *at }
            }
            ActorEvent::MessageWithdrawn { message, at } => {
                HistoryEntry::Withdrawn { message: *message, at: *at }
            }
            ActorEvent::MessageReclassified { message, classification } => {
                HistoryEntry::Reclassified {
                    message: *message,
                    classification: classification.clone(),
                }
            }
            ActorEvent::CommandRequested { command, args, agent } => {
                HistoryEntry::CommandRequested {
                    agent: *agent,
                    command: command.clone(),
                    args: args.clone(),
                    by: actor,
                    at,
                }
            }
            ActorEvent::RetryRequested { target, author } => {
                HistoryEntry::RetryRequested { target: *target, author: *author, by: actor, at }
            }
            ActorEvent::InquiryPut { inquiry, to } => {
                HistoryEntry::InquiryPut { inquiry: inquiry.clone(), by: actor, at, to: *to }
            }
            ActorEvent::InquiryAnswered { id, answer: Answer::Approval { approved, decision } } => {
                HistoryEntry::InquiryAnswered {
                    id: *id,
                    approved: *approved,
                    decision: decision.clone(),
                    by: actor,
                    at,
                }
            }
            ActorEvent::InquiryDecided { verdict, status } => HistoryEntry::InquiryDecided {
                verdict: verdict.clone(),
                status: *status,
                by: actor,
                at,
            },
            ActorEvent::InquiryWithdrawn { id } => {
                HistoryEntry::InquiryWithdrawn { id: *id, by: actor, at }
            }
            ActorEvent::InquiryClosed { id, shown_to } => {
                HistoryEntry::InquiryClosed { id: *id, shown_to: shown_to.clone(), by: actor, at }
            }
            // The answers to questions go to the tool alone, never into a
            // history (issue 165).
            ActorEvent::InquiryAnswered {
                answer: Answer::Responses { .. } | Answer::Declined { .. },
                ..
            }
            | ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::WakeupRequested
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::NudgeRequested { .. }
            | ActorEvent::ActivityStarted { .. } => return None,
        })
    }

    /// The envelope as everybody but its sender may see it (issues 54, 133,
    /// 417): its messages without what only their owner sees
    /// (`ActorEvent::published`); `None` if it carried a single message of
    /// which nothing is left to show. What a channel gives its moderator and
    /// delivers.
    pub fn published(&self) -> Option<Envelope> {
        self.event.clone().published().map(|event| Envelope { event, ..self.clone() })
    }

    /// What some readers are given of the envelope apart from everybody, in place of what is
    /// published: the person whose call it carries their call whole (`ActorEvent::for_invoker`,
    /// issue 645), else whoever may read its sender's context its reasoning that is the owner's
    /// (`ActorEvent::for_context_readers`, issues 628, 630); `None` where nobody is given anything
    /// apart.
    pub fn apart(&self) -> Option<Apart> {
        let piece = |event| Envelope { event, ..self.clone() };
        let invoker = self.event.messages().into_iter().find_map(Message::invoked_by);
        let theirs = invoker.and_then(|invoker| Some((invoker, self.event.for_invoker(invoker)?)));
        match theirs {
            Some((invoker, event)) => Some(Apart::Invoker(invoker, piece(event))),
            None => {
                let readers = self.event.for_context_readers();
                readers.map(|event| Apart::ContextReaders(piece(event)))
            }
        }
    }

    /// Whether it was sent in the authority of `initiator` - of the chain they began
    /// (`EventContext::initiator_id`, issues 255, 435): what a turn in their authority hears and
    /// answers.
    pub fn in_authority_of(&self, initiator: ActorId) -> bool {
        self.context.initiator_id == initiator
    }

    /// Whether it gives a brief (issues 557, 619): a `GivenToRead` its thread's own delegate sends,
    /// as against what that delegate gives back where the thread was opened. What it claims to be;
    /// whether it gives the open brief the channel checks (`Delegation::gives_brief`).
    pub fn is_brief(&self) -> bool {
        matches!(
            (&self.event, self.context.sender_id),
            (ActorEvent::GivenToRead { .. }, ActorId::Delegate(delegated))
                if delegated == self.context.thread_id
        )
    }

    /// What the channel tells its sender where it does not let it in, for `reason` (issue 304): an
    /// `EventRejected`, naming its kind and the message it was or was about.
    pub fn rejection(&self, reason: Rejection) -> ActorEvent {
        ActorEvent::EventRejected {
            rejected: self.event.kind().to_string(),
            message: self.event.subject_message(),
            reason,
        }
    }

    /// What its receiver sends back where it does not take it, for `reason` (issue 567): an
    /// `EventRefused` to its sender, naming its kind and the message it was or was about.
    pub fn refusal(&self, reason: Rejection) -> ActorEvent {
        ActorEvent::EventRefused {
            to: self.context.sender_id,
            refused: self.event.kind().to_string(),
            message: self.event.subject_message(),
            reason,
        }
    }

    /// Whom the envelope goes to by the rule every channel delivers by (issues 417, 418), unless a
    /// moderator decides otherwise - one rule for what is delivered and what is read later from the
    /// history (issue 223), naming the participants by how they take in the channel (`Takes`): a
    /// message to every watcher, and to every hearer too if there is something to hear in it; a
    /// change of a message, a fitting of the channel's and who joined or left to every watcher and
    /// hearer, who left to them as well (issue 602), and who joined or left to the approvers too
    /// (issue 603); how an answer comes about, how a turn went, what it carried out, what an agent
    /// does of its own accord, where it stands and the threads to the watchers (issues 220, 243,
    /// 284); what answers a command to the person it answers; the part of the history shared with a
    /// newcomer to the newcomer alone; what a delegate gives to read to its recipient and to every
    /// watcher (issue 557); what an agent was given, what it no longer has to read, a compaction
    /// and the channel's notices and requests, which it records to whom they went, to nobody; a
    /// command and a request to answer again to the agent they name (issues 234, 269); an approval
    /// through the approvers - an agent's request to them, theirs to the watchers, or to the one
    /// person it names (issue 603), a person's answer to them, their decision to the watchers and
    /// the agent that asked (issues 81, 148); an agent's questions and their closing to the
    /// watchers, to the persons asked alone if they are sensitive, and a person's answers to the
    /// agent that asked (issue 165). Nothing that only asks - a nudge, a wakeup -, nor what is sent
    /// in a name it may not be.
    ///
    /// Whether it goes back to its sender is the channel's to decide: only what it announces in
    /// someone's name does.
    pub fn recipients(&self) -> Recipients {
        let sender = self.context.sender_id;
        match &self.event {
            ActorEvent::HistoryShared { participant, .. } => Recipients::only(vec![*participant]),
            ActorEvent::GivenToRead { recipient, .. } => {
                Recipients { named: vec![*recipient], ..Recipients::participants(false) }
            }
            ActorEvent::CommandExecuted { to: Some(to), .. }
            | ActorEvent::CommandFailed { to, .. } => Recipients::persons_among([*to]),
            ActorEvent::CompleteMessageGenerated(message) => {
                Recipients::participants(message.is_heard())
            }
            ActorEvent::MessageModified(_)
            | ActorEvent::MessageRevoked { .. }
            | ActorEvent::MessageReclassified { .. }
            | ActorEvent::ChannelFitted { .. } => Recipients::participants(true),
            // To the approvers as well (issue 603), which follow the participants by them: a user
            // who joins is asked what still waits, an agent that leaves takes its approvals along.
            ActorEvent::ParticipantJoined { .. } => {
                Recipients { approvers: true, ..Recipients::participants(true) }
            }
            // To whoever left as well (issue 602): one let go from a thread goes on in its others,
            // and takes its leave in, as it took its join; to the approvers, as a join.
            ActorEvent::ParticipantLeft { participant, .. } => Recipients {
                named: vec![*participant],
                approvers: true,
                ..Recipients::participants(true)
            },
            ActorEvent::ResponseStarted { .. }
            | ActorEvent::StateChanged(_)
            | ActorEvent::PartialMessageGenerated(_)
            | ActorEvent::PlanStepStarted { .. }
            | ActorEvent::PlanStepFinished { .. }
            | ActorEvent::ActivityStarted { .. }
            | ActorEvent::ActivityFinished { .. }
            | ActorEvent::TurnFinished { .. }
            | ActorEvent::TurnGivenUp { .. }
            | ActorEvent::CommandExecuted { to: None, .. }
            | ActorEvent::RetryAccepted { .. }
            | ActorEvent::RetryRefused { .. }
            | ActorEvent::ThreadOpened { .. }
            | ActorEvent::ThreadClosed { .. }
            | ActorEvent::ThreadDelegated { .. } => Recipients::participants(false),
            ActorEvent::ContextCompacted { .. }
            | ActorEvent::MessageGiven { .. }
            | ActorEvent::MessageWithdrawn { .. }
            | ActorEvent::ChainCutOff { .. }
            | ActorEvent::ResponderUndecided { .. }
            | ActorEvent::NotDrawnIn { .. }
            | ActorEvent::EventRejected { .. }
            | ActorEvent::ResponseRequested { .. }
            | ActorEvent::WakeupRequested
            | ActorEvent::NudgeRequested { .. } => Recipients::NOBODY,
            ActorEvent::EventRefused { to, .. } => Recipients::only(vec![*to]),
            ActorEvent::CommandRequested { agent: named, .. }
            | ActorEvent::RetryRequested { author: named, .. } => {
                Recipients::agents_among([*named])
            }
            ActorEvent::InquiryPut { to: Some(to), .. }
                if matches!(sender, ActorId::Approver(_)) =>
            {
                Recipients::persons_among([*to])
            }
            ActorEvent::InquiryPut { .. } if matches!(sender, ActorId::Approver(_)) => {
                Recipients::participants(false)
            }
            ActorEvent::InquiryPut { inquiry, .. } if matches!(sender, ActorId::Agent(_)) => {
                match inquiry {
                    Inquiry::Approval(_) => Recipients::APPROVERS,
                    Inquiry::Questions(asked) => asked
                        .asks
                        .shown_to()
                        .map_or(Recipients::participants(false), Recipients::persons_among),
                }
            }
            ActorEvent::InquiryWithdrawn { .. } if matches!(sender, ActorId::Agent(_)) => {
                Recipients::APPROVERS
            }
            ActorEvent::InquiryAnswered { answer: Answer::Approval { .. }, .. }
                if matches!(sender, ActorId::User(_)) =>
            {
                Recipients::APPROVERS
            }
            ActorEvent::InquiryAnswered { answer, .. } if matches!(sender, ActorId::User(_)) => {
                Recipients::only(answer.asker().map(ActorId::Agent).into_iter().collect())
            }
            ActorEvent::InquiryDecided { verdict, .. }
                if matches!(sender, ActorId::Approver(_)) =>
            {
                Recipients {
                    named: vec![ActorId::Agent(verdict.agent_id)],
                    ..Recipients::participants(false)
                }
            }
            ActorEvent::InquiryClosed { shown_to, .. }
                if matches!(sender, ActorId::Agent(_) | ActorId::Approver(_)) =>
            {
                shown_to.clone().map_or(Recipients::participants(false), Recipients::persons_among)
            }
            // An inquiry sent in a name it may not be.
            ActorEvent::InquiryPut { .. }
            | ActorEvent::InquiryWithdrawn { .. }
            | ActorEvent::InquiryAnswered { .. }
            | ActorEvent::InquiryDecided { .. }
            | ActorEvent::InquiryClosed { .. } => Recipients::NOBODY,
        }
    }

    /// Short, human-readable summary of this envelope's event, used for logging.
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    pub fn describe(&self) -> String {
        let ctx = &self.context;
        match &self.event {
            ActorEvent::PartialMessageGenerated(m) => {
                format!(
                    "Partial(sender_id={}, sender_name={}, role={:?}, mid={})",
                    ctx.sender_id, ctx.sender_name, m.role, m.id
                )
            }
            ActorEvent::CompleteMessageGenerated(m) => {
                format!(
                    "Complete(sender_id={}, sender_name={}, role={:?}, mid={})",
                    ctx.sender_id, ctx.sender_name, m.role, m.id
                )
            }
            ActorEvent::TurnFinished { messages: v, .. } => match v.last() {
                Some(m) => format!(
                    "TurnFinished(sender_id={}, sender_name={}, role={:?}, mid={})",
                    ctx.sender_id, ctx.sender_name, m.role, m.id
                ),
                None => format!(
                    "TurnFinished(sender_id={}, sender_name={}, no message)",
                    ctx.sender_id, ctx.sender_name
                ),
            },
            ActorEvent::ResponseRequested { reason } => {
                format!(
                    "ResponseRequested(sender_id={}, sender_name={}, reason={:?})",
                    ctx.sender_id, ctx.sender_name, reason
                )
            }
            ActorEvent::PlanStepStarted { step_index, total_steps, .. } => {
                format!(
                    "PlanStepStarted(sender_id={}, sender_name={}, step={}/{})",
                    ctx.sender_id,
                    ctx.sender_name,
                    step_index + 1,
                    total_steps
                )
            }
            ActorEvent::PlanStepFinished { step_index, total_steps, .. } => {
                format!(
                    "PlanStepFinished(sender_id={}, sender_name={}, step={}/{})",
                    ctx.sender_id,
                    ctx.sender_name,
                    step_index + 1,
                    total_steps
                )
            }
            ActorEvent::TurnGivenUp { turn_id, reason } => {
                format!(
                    "TurnGivenUp(sender_id={}, sender_name={}, turn_id={}, reason={})",
                    ctx.sender_id,
                    ctx.sender_name,
                    turn_id,
                    reason.cause()
                )
            }
            ActorEvent::CommandRequested { command, agent, .. } => {
                format!(
                    "CommandRequested(sender_id={}, sender_name={}, command={}, agent={})",
                    ctx.sender_id, ctx.sender_name, command, agent
                )
            }
            ActorEvent::NudgeRequested { participant } => {
                format!(
                    "NudgeRequested(sender_id={}, sender_name={}, participant={})",
                    ctx.sender_id, ctx.sender_name, participant
                )
            }
            ActorEvent::CommandExecuted { command, to, .. } => {
                format!(
                    "CommandExecuted(sender_id={}, sender_name={}, command={}, to={})",
                    ctx.sender_id,
                    ctx.sender_name,
                    command,
                    to.map_or("everybody".to_string(), |to| to.to_string())
                )
            }
            ActorEvent::ActivityStarted { activity, .. } => {
                format!(
                    "ActivityStarted(sender_id={}, sender_name={}, activity={})",
                    ctx.sender_id, ctx.sender_name, activity
                )
            }
            ActorEvent::ActivityFinished { activity, .. } => {
                format!(
                    "ActivityFinished(sender_id={}, sender_name={}, activity={})",
                    ctx.sender_id, ctx.sender_name, activity
                )
            }
            ActorEvent::CommandFailed { command, to, .. } => {
                format!(
                    "CommandFailed(sender_id={}, sender_name={}, command={}, to={})",
                    ctx.sender_id, ctx.sender_name, command, to
                )
            }
            ActorEvent::ParticipantJoined { participant, .. } => {
                format!(
                    "ParticipantJoined(sender_id={}, sender_name={}, participant={})",
                    ctx.sender_id, ctx.sender_name, participant
                )
            }
            ActorEvent::ParticipantLeft { participant, .. } => {
                format!(
                    "ParticipantLeft(sender_id={}, sender_name={}, participant={})",
                    ctx.sender_id, ctx.sender_name, participant
                )
            }
            ActorEvent::HistoryShared { participant, from, by, .. } => {
                format!(
                    "HistoryShared(sender_id={}, participant={}, from={}, by={})",
                    ctx.sender_id, participant, from, by
                )
            }
            ActorEvent::ThreadOpened { thread, origin } => {
                format!(
                    "ThreadOpened(sender_id={}, sender_name={}, thread={}, origin={}/{})",
                    ctx.sender_id, ctx.sender_name, thread, origin.thread, origin.message
                )
            }
            ActorEvent::ThreadClosed { thread } => {
                format!(
                    "ThreadClosed(sender_id={}, sender_name={}, thread={})",
                    ctx.sender_id, ctx.sender_name, thread
                )
            }
            ActorEvent::ThreadDelegated { thread, recipient, .. } => {
                format!(
                    "ThreadDelegated(sender_id={}, sender_name={}, thread={}, recipient={})",
                    ctx.sender_id, ctx.sender_name, thread, recipient
                )
            }
            ActorEvent::ChannelFitted { channel } => {
                format!("ChannelFitted(sender_id={}, channel={:?})", ctx.sender_id, channel)
            }
            ActorEvent::GivenToRead { recipient, message } => {
                format!(
                    "GivenToRead(sender_id={}, recipient={}, giver={}, mid={})",
                    ctx.sender_id, recipient, message.sender_id, message.id
                )
            }
            ActorEvent::ChainCutOff { message, max_agent_hops, not_asked } => {
                format!(
                    "ChainCutOff(sender_id={}, message={}, max_agent_hops={}, not_asked={})",
                    ctx.sender_id,
                    message,
                    max_agent_hops,
                    not_asked.len()
                )
            }
            ActorEvent::ResponderUndecided { message } => {
                format!("ResponderUndecided(sender_id={}, message={})", ctx.sender_id, message)
            }
            ActorEvent::NotDrawnIn { message, mentioned } => format!(
                "NotDrawnIn(sender_id={}, message={}, mentioned={})",
                ctx.sender_id,
                message,
                mentioned.len()
            ),
            ActorEvent::MessageModified(m) => {
                format!(
                    "MessageModified(sender_id={}, sender_name={}, mid={})",
                    ctx.sender_id, ctx.sender_name, m.id
                )
            }
            ActorEvent::MessageRevoked { message, .. } => {
                format!(
                    "MessageRevoked(sender_id={}, sender_name={}, mid={})",
                    ctx.sender_id, ctx.sender_name, message
                )
            }
            ActorEvent::MessageReclassified { message, classification } => {
                format!(
                    "MessageReclassified(sender_id={}, sender_name={}, mid={}, classification={})",
                    ctx.sender_id, ctx.sender_name, message, classification
                )
            }
            ActorEvent::RetryRequested { target, author } => {
                format!(
                    "RetryRequested(sender_id={}, {}, author={})",
                    ctx.sender_id, target, author
                )
            }
            ActorEvent::RetryAccepted { target } => {
                format!("RetryAccepted(sender_id={}, {})", ctx.sender_id, target)
            }
            ActorEvent::RetryRefused { target, reason } => {
                format!(
                    "RetryRefused(sender_id={}, {}, reason={:?})",
                    ctx.sender_id, target, reason
                )
            }
            ActorEvent::EventRejected { rejected, message, .. } => {
                format!(
                    "EventRejected(sender_id={}, rejected={}, mid={:?})",
                    ctx.sender_id, rejected, message
                )
            }
            ActorEvent::EventRefused { to, refused, message, .. } => {
                format!(
                    "EventRefused(sender_id={}, to={}, refused={}, mid={:?})",
                    ctx.sender_id, to, refused, message
                )
            }
            _ => {
                format!("{:?}", self.event)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::{ActorState, Rejection, RequestReason, RetryTarget};
    use crate::agent::{AgentId, RetryRefused};
    use crate::approval::ApproverId;
    use crate::channel::ThreadOrigin;
    use crate::confidentiality::{Classification, Visibility};
    use crate::history::{Audience, KeptItem, Recorded, Takes};
    use crate::inquiry::testing::make_asked_approval;
    use crate::inquiry::{Inquiry, InquiryId};
    use crate::message::testing::{id, make_message};
    use crate::message::{Message, MessageId, MessageRole};
    use crate::operation::{CallVisibility, Invoker};
    use crate::query::Filter;
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolCall;
    use crate::turn::GivenUpReason;
    use crate::user::UserId;
    use crate::work::TurnId;
    use std::collections::{BTreeSet, HashSet};
    use std::slice;

    /// Issues 628, 630: of a message whose reasoning is the owner's - a piece streaming, a complete
    /// message, the answer of a turn that finished -, whoever may read its sender's context is
    /// given it with that reasoning; of anything else, of a message whose reasoning is published,
    /// nothing apart from everybody.
    #[test]
    fn whoever_may_read_the_senders_context_is_given_a_message_with_its_reasoning() {
        let helper = ActorId::Agent(AgentId::new());
        let context = EventContext::new(SessionId::new(), ChannelId::new(), helper, "helper");
        let for_context_readers = |envelope: Envelope| match envelope.apart() {
            Some(Apart::ContextReaders(theirs)) => Some(theirs),
            _ => None,
        };
        let piece = |reasoning_visibility| Message {
            content: None,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility,
            ..make_message(MessageId::new())
        };
        let streaming =
            |message| Envelope::new(context.clone(), ActorEvent::PartialMessageGenerated(message));
        let owners = streaming(piece(Visibility::Owner));
        assert!(owners.published().is_none(), "nothing for everybody");
        let theirs = for_context_readers(owners.clone()).expect("its reasoning for them");
        let ActorEvent::PartialMessageGenerated(given) = theirs.event else {
            panic!("a piece: {theirs:?}")
        };
        assert_eq!(given.reasoning.as_deref(), Some("weighing"));
        assert_eq!(theirs.context, context, "in the context it was sent in");

        assert!(for_context_readers(streaming(piece(Visibility::Channel))).is_none());
        let complete =
            |message| Envelope::new(context.clone(), ActorEvent::CompleteMessageGenerated(message));
        let theirs = for_context_readers(complete(piece(Visibility::Owner)));
        assert!(
            matches!(
                theirs.map(|theirs| theirs.event),
                Some(ActorEvent::CompleteMessageGenerated(given))
                    if given.reasoning.as_deref() == Some("weighing")
            ),
            "a complete message"
        );
        assert!(for_context_readers(complete(piece(Visibility::Channel))).is_none());
        let finished = |messages| {
            let event =
                ActorEvent::TurnFinished { turn_id: TurnId::new(), messages, deferred: false };
            Envelope::new(context.clone(), event)
        };
        let words = make_message(MessageId::new());
        let theirs = for_context_readers(finished(vec![piece(Visibility::Owner), words.clone()]));
        let Some(ActorEvent::TurnFinished { messages, .. }) = theirs.map(|theirs| theirs.event)
        else {
            panic!("the answer of a turn that finished, for them")
        };
        let given: Vec<_> = messages.iter().map(|m| m.reasoning.as_deref()).collect();
        assert_eq!(given, [Some("weighing"), None], "each message as they are given it");
        assert!(for_context_readers(finished(vec![words])).is_none(), "nothing of the owner's");
    }

    /// Issue 645: of an event saying a message that carries a person's call - complete, or among
    /// the answer of a turn that finished -, the person is given it apart, their call whole and no
    /// more: not the reasoning that is the owner's, which goes to whoever may read the sender's
    /// context, who are not given this message apart.
    #[test]
    fn the_person_whose_call_a_message_carries_is_given_it_whole_and_no_more() {
        let alice = UserId::new();
        let helper = ActorId::Agent(AgentId::new());
        let context = EventContext::new(SessionId::new(), ChannelId::new(), helper, "helper");
        let hidden = CallVisibility::HIDDEN;
        let hers = ToolCall {
            invoker: Invoker::Person(alice),
            visibility: hidden,
            ..make_tool_call("memory")
        };
        let message = Message {
            content: None,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![hers.clone()],
            ..make_message(MessageId::new())
        };
        let apart = |event| Envelope::new(context.clone(), event).apart();
        let given = |event| match apart(event) {
            Some(Apart::Invoker(invoker, piece)) => (invoker, piece.event),
            other => panic!("given her apart: {other:?}"),
        };
        let (invoker, event) = given(ActorEvent::CompleteMessageGenerated(message.clone()));
        let ActorEvent::CompleteMessageGenerated(theirs) = event else { panic!("{event:?}") };
        assert_eq!(invoker, alice);
        assert_eq!(theirs.tool_calls, slice::from_ref(&hers), "her call whole");
        assert_eq!(theirs.reasoning, None, "not the owner's reasoning");
        let (invoker, event) = given(ActorEvent::PartialMessageGenerated(message.clone()));
        let ActorEvent::PartialMessageGenerated(streaming) = event else { panic!("{event:?}") };
        assert_eq!(invoker, alice, "while it streams too");
        assert_eq!(streaming.tool_calls, slice::from_ref(&hers), "her call whole as it streams");
        assert_eq!(streaming.reasoning, None, "not the owner's reasoning as it streams");

        let words = make_message(MessageId::new());
        let turn_id = TurnId::new();
        let messages = vec![words.clone(), message];
        let (invoker, event) =
            given(ActorEvent::TurnFinished { turn_id, messages, deferred: false });
        let ActorEvent::TurnFinished { messages, .. } = event else { panic!("{event:?}") };
        assert_eq!(invoker, alice);
        let calls: Vec<_> = messages.iter().map(|m| m.tool_calls.clone()).collect();
        assert_eq!(calls, [Vec::new(), vec![hers]], "each message as she is given it");
        let finished = ActorEvent::TurnFinished { turn_id, messages: vec![words], deferred: false };
        assert!(apart(finished).is_none(), "nothing apart of a turn of no person's call");
    }

    /// Issue 557: an event made for a channel happens in its line, and what follows it in the
    /// thread it happened in.
    #[test]
    fn an_event_happens_in_its_channels_line_and_what_follows_it_in_its_thread() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let alice = ActorId::User(UserId::new());
        let said = EventContext::new(session, channel, alice, "alice");
        assert_eq!(said.thread_id, ThreadId::line(channel), "made for the channel: its line");

        let other = ThreadId::new();
        let in_other = EventContext { thread_id: other, ..said };
        let answer = in_other.next(ActorId::Agent(AgentId::new()), "bob");
        assert_eq!(answer.thread_id, other, "what follows stays in the thread");
    }

    /// Issue 592: what follows an event answers it, in its span, and its ids are stored and
    /// answered as the UUIDs they wrap, and read back from them.
    #[test]
    fn what_follows_an_event_answers_it_in_its_span_by_ids_written_as_uuids() {
        let alice = ActorId::User(UserId::new());
        let said = EventContext::new(SessionId::new(), ChannelId::new(), alice, "alice");
        let answer = said.next(ActorId::Agent(AgentId::new()), "bob");
        assert_eq!(answer.correlation_id, said.event_id, "it answers the event");
        assert_eq!(answer.span_id, said.span_id, "in its span");
        assert_ne!(answer.event_id, said.event_id, "an event of its own");

        let written = serde_json::to_value(&answer).unwrap();
        assert_eq!(written["event_id"], answer.event_id.to_string(), "a bare UUID");
        assert_eq!(written["correlation_id"], said.event_id.to_string(), "a bare UUID");
        assert_eq!(written["span_id"], said.span_id.to_string(), "a bare UUID");
        let read: EventContext = serde_json::from_value(written).unwrap();
        assert_eq!(read, answer, "read back as it was written");
    }

    /// Issue 626: a partial takes in the next piece of its message - of the same kind, in the same
    /// context but for its id -, and keeps its own ids and time; what is of another kind, or sent
    /// in another context, it does not.
    #[test]
    fn a_partial_takes_in_the_next_piece_of_its_message_alone() {
        let talker = ActorId::Agent(AgentId::new());
        let context = EventContext::new(SessionId::new(), ChannelId::new(), talker, "talker");
        let piece = |text: &str| Message {
            sender_id: talker,
            role: MessageRole::Assistant,
            content: Some(text.to_string()),
            ..make_message(MessageId::new())
        };
        let sent = |event| {
            Envelope::new(EventContext { event_id: EventId::new(), ..context.clone() }, event)
        };
        let partial = |text| sent(ActorEvent::PartialMessageGenerated(piece(text)));
        let content = |envelope: &Envelope| match &envelope.event {
            ActorEvent::PartialMessageGenerated(message) => (message.id, message.content.clone()),
            other => panic!("a partial, got {}", other.kind()),
        };

        let mut first = partial("Hel");
        let own = (first.context.event_id, first.timestamp);
        let (id, _) = content(&first);
        assert!(first.absorb(&partial("lo")), "the next piece");
        assert_eq!(content(&first), (id, Some("Hello".to_string())), "its own message goes on");
        assert_eq!((first.context.event_id, first.timestamp), own, "its own id and time");

        let step_piece = |text| Message { internal: true, ..piece(text) };
        let mut step = sent(ActorEvent::PartialMessageGenerated(step_piece("one")));
        let next_step = sent(ActorEvent::PartialMessageGenerated(step_piece(", two")));
        assert!(step.absorb(&next_step), "a step of a plan streams in as the answer does");
        assert_eq!(content(&step).1.as_deref(), Some("one, two"));

        let elsewhere = |context: EventContext| Envelope { context, ..partial("!") };
        let stranger = ActorId::User(UserId::new());
        for (other, what) in [
            (next_step, "a step of a plan"),
            (sent(ActorEvent::CompleteMessageGenerated(piece("!"))), "a message said"),
            (elsewhere(EventContext { sender_id: stranger, ..context.clone() }), "of another"),
            (
                elsewhere(EventContext { thread_id: ThreadId::new(), ..context.clone() }),
                "elsewhere",
            ),
            (elsewhere(EventContext { initiator_id: stranger, ..context.clone() }), "for another"),
            (
                elsewhere(EventContext { correlation_id: EventId::new(), ..context.clone() }),
                "later",
            ),
            (
                elsewhere(EventContext { span_id: SpanId::new(), ..context.clone() }),
                "in another span",
            ),
            (elsewhere(EventContext { span_depth: 3, ..context.clone() }), "deeper in its span"),
        ] {
            assert!(!first.absorb(&other), "not {what}");
        }
        assert_eq!(
            content(&first).1.as_deref(),
            Some("Hello"),
            "unchanged by what it did not take"
        );
        let mut said = sent(ActorEvent::CompleteMessageGenerated(piece("Hello")));
        assert!(!said.absorb(&partial("!")), "a message said takes nothing in");
    }

    /// Issue 557: the line's view shows what happens in the line and in the whole channel, and of
    /// another thread its approvals and questions and what addresses the viewer alone.
    #[test]
    fn the_lines_view_shows_of_another_thread_what_waits_or_addresses_the_viewer() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let agent = AgentId::new();
        let in_line = EventContext::new(session, channel, ActorId::Agent(agent), "bob");
        let other = ThreadId::new();
        let in_other = EventContext { thread_id: other, ..in_line.clone() };
        let viewer = ActorId::User(UserId::new());
        let shown = |context: &EventContext, event: ActorEvent| {
            let envelope = Envelope { timestamp: Utc::now(), context: context.clone(), event };
            envelope.is_shown_in_line(viewer)
        };
        let said = || ActorEvent::CompleteMessageGenerated(make_message(MessageId::new()));
        assert!(shown(&in_line, said()));
        assert!(!shown(&in_other, said()), "said in another thread");
        let mentioning = Message { addressees: vec![viewer], ..make_message(MessageId::new()) };
        let mentioning = ActorEvent::CompleteMessageGenerated(mentioning);
        assert!(shown(&in_other, mentioning), "addressing the viewer");
        let step =
            Message { internal: true, addressees: vec![viewer], ..make_message(MessageId::new()) };
        let step = ActorEvent::CompleteMessageGenerated(step);
        assert!(!shown(&in_other, step), "a step of a plan is not heard");
        let origin = ThreadOrigin { thread: ThreadId::line(channel), message: MessageId::new() };
        let opened = ActorEvent::ThreadOpened { thread: other, origin };
        assert!(shown(&in_other, opened), "of the whole channel");
        let inquiry = Inquiry::Approval(make_asked_approval(session, channel, agent));
        assert!(shown(&in_other, ActorEvent::InquiryPut { inquiry, to: None }), "its call waits");
    }

    /// Issue 619: a brief is what a thread's delegate gives to read in that thread, not what it
    /// gives back elsewhere, nor what another gives or the delegate says.
    #[test]
    fn a_brief_is_given_by_the_delegate_of_the_thread_it_is_given_in() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let thread = ThreadId::new();
        let delegate = ActorId::Delegate(thread);
        let recipient = ActorId::Agent(AgentId::new());
        let in_thread = EventContext {
            thread_id: thread,
            ..EventContext::new(session, channel, delegate, "delegate")
        };
        let back = EventContext { thread_id: ThreadId::line(channel), ..in_thread.clone() };
        let by_another = EventContext { sender_id: recipient, ..in_thread.clone() };
        let given =
            || ActorEvent::GivenToRead { recipient, message: make_message(MessageId::new()) };
        let envelope = |context: &EventContext, event| Envelope::new(context.clone(), event);

        assert!(envelope(&in_thread, given()).is_brief());
        assert!(!envelope(&back, given()).is_brief(), "given back where the thread was opened");
        assert!(!envelope(&by_another, given()).is_brief(), "given by another");
        let said = ActorEvent::CompleteMessageGenerated(make_message(MessageId::new()));
        assert!(!envelope(&in_thread, said).is_brief(), "said, not given");
    }

    /// Issue 594: what concerns a viewer wherever they look - an approval from its request to its
    /// end, questions put to them and their closing where shown to them, a message heard that
    /// addresses them -, not another's answer, questions put to another, nor what is said
    /// without addressing them, or is not heard.
    #[test]
    fn what_concerns_a_viewer_is_an_approval_questions_put_to_them_and_what_addresses_them() {
        use crate::approval::{ApprovalDecision, ApprovalStatus, ApprovalVerdict};
        use crate::inquiry::testing::make_asked_questions;
        use crate::inquiry::Answer;
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let agent = AgentId::new();
        let context = EventContext::new(session, channel, ActorId::Agent(agent), "bob");
        let (viewer, other) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let concerns = |event: ActorEvent| Envelope::new(context.clone(), event).concerns(viewer);
        let approval = make_asked_approval(session, channel, agent);
        let decided = |status| ActorEvent::InquiryDecided {
            verdict: ApprovalVerdict::new(approval.id, agent),
            status,
        };
        let put = ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to: None };
        assert!(concerns(put), "every approval");
        assert!(concerns(decided(ApprovalStatus::Approved)), "until its end");
        assert!(concerns(decided(ApprovalStatus::Denied)));
        assert!(concerns(decided(ApprovalStatus::Timeout)));
        assert!(concerns(decided(ApprovalStatus::Unapprovable)));
        assert!(
            !concerns(ActorEvent::InquiryWithdrawn { id: approval.id }),
            "the agent's, to the approvers"
        );
        let decision = ApprovalDecision {
            by: other,
            name: "other".to_string(),
            by_rule: None,
            at: Utc::now(),
        };
        let answered = ActorEvent::InquiryAnswered {
            id: approval.id,
            answer: Answer::Approval { approved: true, decision },
        };
        assert!(!concerns(answered), "another's answer, which goes to the approver");

        let put = |to| ActorEvent::InquiryPut {
            inquiry: Inquiry::Questions(make_asked_questions(session, channel, agent, to)),
            to: None,
        };
        assert!(concerns(put(viewer)), "put to them");
        assert!(!concerns(put(other)), "put to another");
        let closed = |shown_to| ActorEvent::InquiryClosed { id: InquiryId::new(), shown_to };
        assert!(concerns(closed(None)), "closed where shown to every user");
        assert!(concerns(closed(Some(vec![viewer]))), "closed where shown to them");
        assert!(!concerns(closed(Some(vec![other]))), "closed where shown to another alone");

        let said = |internal, addressees| Message {
            internal,
            addressees,
            ..make_message(MessageId::new())
        };
        let complete = |message| ActorEvent::CompleteMessageGenerated(message);
        assert!(concerns(complete(said(false, vec![viewer]))), "addressing them");
        assert!(!concerns(complete(said(false, vec![other]))), "addressing another");
        assert!(!concerns(complete(said(true, vec![viewer]))), "not heard");
    }

    /// Issue 595: a thread's view shows what happens in it and in the whole channel, nothing of
    /// the line.
    #[test]
    fn a_threads_view_shows_what_happens_in_it_and_in_the_whole_channel() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let in_line = EventContext::new(session, channel, ActorId::Agent(AgentId::new()), "bob");
        let thread = ThreadId::new();
        let in_thread = EventContext { thread_id: thread, ..in_line.clone() };
        let shown = |context: &EventContext, event: ActorEvent| {
            let envelope = Envelope { timestamp: Utc::now(), context: context.clone(), event };
            envelope.is_shown_in_thread(thread)
        };
        let said = || ActorEvent::CompleteMessageGenerated(make_message(MessageId::new()));
        assert!(shown(&in_thread, said()), "said in it");
        assert!(!shown(&in_line, said()), "said in the line");
        let revoked = ActorEvent::MessageRevoked { message: MessageId::new(), at: Utc::now() };
        assert!(shown(&in_line, revoked), "of the whole channel");
    }

    /// Issue 557: what the line's view shows live of a message is what a page of the line holds of
    /// it (`Filter::shown_in_line`) - said in the line or in another thread, mentioning the viewer
    /// or not, heard or a step of a plan.
    #[test]
    fn the_lines_view_shows_live_what_a_page_of_it_holds() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let sender = ActorId::Agent(AgentId::new());
        let viewer = ActorId::User(UserId::new());
        let line = ThreadId::line(channel);
        let page = Filter::shown_in_line(line, viewer);
        for thread_id in [line, ThreadId::new()] {
            for (internal, mentions) in
                [(false, vec![]), (false, vec![viewer]), (true, vec![viewer])]
            {
                let message = Message {
                    sender_id: sender,
                    internal,
                    mentions,
                    ..make_message(MessageId::new())
                };
                let event = ActorEvent::CompleteMessageGenerated(message);
                let context = EventContext {
                    thread_id,
                    ..EventContext::new(session, channel, sender, "bob")
                };
                let envelope = Envelope::new(context, event);
                let recorded = Recorded::of(&envelope, sender, Audience::Everybody).unwrap();
                let kept = serde_json::to_value(KeptItem::of(Position::START, recorded)).unwrap();
                assert_eq!(
                    envelope.is_shown_in_line(viewer),
                    page.matches(&kept),
                    "{:?}",
                    envelope.event
                );
            }
        }
    }

    /// Issue 595: a thread's view shows live what a page of it holds (`Filter::in_thread`).
    #[test]
    fn a_threads_view_shows_live_what_a_page_of_it_holds() {
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let sender = ActorId::Agent(AgentId::new());
        let thread = ThreadId::new();
        let page = Filter::in_thread(thread);
        let said = || ActorEvent::CompleteMessageGenerated(make_message(MessageId::new()));
        let revoked = || ActorEvent::MessageRevoked { message: MessageId::new(), at: Utc::now() };
        for thread_id in [ThreadId::line(channel), thread] {
            for event in [said(), revoked()] {
                let context = EventContext {
                    thread_id,
                    ..EventContext::new(session, channel, sender, "bob")
                };
                let envelope = Envelope::new(context, event);
                let recorded = Recorded::of(&envelope, sender, Audience::Everybody).unwrap();
                let kept = serde_json::to_value(KeptItem::of(Position::START, recorded)).unwrap();
                assert_eq!(
                    envelope.is_shown_in_thread(thread),
                    page.matches(&kept),
                    "{:?}",
                    envelope.event
                );
            }
        }
    }

    /// A channel's participants to deliver to: two agents, two users, an
    /// approver.
    struct Present {
        agents: [ActorId; 2],
        users: [ActorId; 2],
        approver: ActorId,
    }

    impl Present {
        fn new() -> Self {
            let agent = || ActorId::Agent(AgentId::new());
            let user = || ActorId::User(UserId::new());
            Self {
                agents: [agent(), agent()],
                users: [user(), user()],
                approver: ActorId::Approver(ApproverId::new()),
            }
        }

        /// Whom of them `event` of `sender` goes to (`Envelope::recipients`).
        fn reached(&self, sender: ActorId, event: ActorEvent) -> HashSet<ActorId> {
            let envelope =
                Envelope::new(EventContext { sender_id: sender, ..EventContext::default() }, event);
            let recipients = envelope.recipients();
            let taking_part = BTreeSet::from([envelope.context.thread_id]);
            self.agents
                .iter()
                .chain(&self.users)
                .chain([&self.approver])
                .copied()
                .filter(|id| {
                    recipients.goes_to(*id, self.takes(*id), &taking_part, envelope.thread())
                })
                .collect()
        }

        /// How `id` takes in the channel: its users the whole channel, as a frontend does, the
        /// others their threads.
        fn takes(&self, id: ActorId) -> Takes {
            match self.users.contains(&id) {
                true => Takes::Channel,
                false => Takes::Threads,
            }
        }

        fn users_and_agents(&self) -> HashSet<ActorId> {
            self.users.iter().chain(&self.agents).copied().collect()
        }

        fn users(&self) -> HashSet<ActorId> {
            self.users.iter().copied().collect()
        }
    }

    /// Issues 224, 258, 418: what is said goes to every user, and to every
    /// agent if there is something to hear in it; a change of it, and who
    /// joined or left, to every user and agent - never to the approver.
    #[test]
    fn a_message_concerns_the_users_and_the_agents_that_hear_something_in_it() {
        use crate::tool::{ToolCall, ToolCallResult};
        let present = Present::new();
        let sender = present.agents[0];
        let said = |content: Option<&str>, role: MessageRole| Message {
            sender_id: sender,
            role,
            content: content.map(str::to_string),
            ..make_message(MessageId::new())
        };
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("noop")
        };
        let tool = Message {
            tool_results: vec![ToolCallResult::of(
                &call,
                Default::default(),
                "done".to_string(),
                Classification::CHANNEL_DEFAULT,
            )],
            ..said(Some("done"), MessageRole::Tool)
        };

        assert_eq!(
            present.reached(
                sender,
                ActorEvent::CompleteMessageGenerated(said(Some("hello"), MessageRole::Assistant))
            ),
            present.users_and_agents(),
            "words, to everyone"
        );
        for unheard in [
            tool,
            said(None, MessageRole::Assistant),
            Message { internal: true, ..said(Some("thinking"), MessageRole::Assistant) },
        ] {
            assert_eq!(
                present.reached(sender, ActorEvent::CompleteMessageGenerated(unheard)),
                present.users(),
                "nothing to hear, the users alone"
            );
        }
        let id = MessageId::new();
        for changed in [
            ActorEvent::MessageModified(said(Some("changed"), MessageRole::Assistant)),
            ActorEvent::MessageRevoked { message: id, at: Utc::now() },
            ActorEvent::MessageReclassified { message: id, classification: Classification::PUBLIC },
        ] {
            let kind = changed.kind();
            assert_eq!(present.reached(sender, changed), present.users_and_agents(), "{kind}");
        }
        // Issue 603: a join or a leave to the approver as well, which follows the participants by
        // them.
        let joined = ActorEvent::ParticipantJoined {
            participant: present.users[1],
            name: "bob".to_string(),
            into_channel: false,
        };
        let left = ActorEvent::ParticipantLeft {
            participant: present.agents[1],
            name: "helper".to_string(),
            until: Position::new(0),
            out_of_channel: false,
        };
        let mut with_approver = present.users_and_agents();
        with_approver.insert(present.approver);
        assert_eq!(present.reached(sender, joined), with_approver, "a join");
        assert_eq!(present.reached(sender, left), with_approver, "a leave");
    }

    /// Issues 220, 243, 258, 284: how an answer comes about, how a turn
    /// ended, where an agent stands and what it does of its own accord are
    /// the users'.
    #[test]
    fn how_an_answer_comes_about_concerns_the_users_alone() {
        let present = Present::new();
        let turn_id = TurnId::new();
        let message = Message::new(Classification::CHANNEL_DEFAULT);
        let step = |index| (index, 2, "first".to_string());
        let target = RetryTarget::Turn(turn_id);
        for event in [
            ActorEvent::ResponseStarted { turn_id },
            ActorEvent::StateChanged(ActorState::Planning),
            ActorEvent::PartialMessageGenerated(message.clone()),
            ActorEvent::PartialMessageGenerated(Message { internal: true, ..message.clone() }),
            ActorEvent::CompleteMessageGenerated(Message { internal: true, ..message.clone() }),
            ActorEvent::PlanStepStarted {
                turn_id,
                step_index: step(0).0,
                total_steps: step(0).1,
                description: step(0).2,
            },
            ActorEvent::PlanStepFinished {
                turn_id,
                step_index: step(0).0,
                total_steps: step(0).1,
                description: step(0).2,
            },
            ActorEvent::TurnFinished { turn_id, messages: vec![message.clone()], deferred: false },
            ActorEvent::TurnGivenUp {
                turn_id,
                reason: GivenUpReason::Failed { message: "boom".to_string() },
            },
            ActorEvent::ActivityStarted { turn_id, activity: "compacting".to_string() },
            ActorEvent::ActivityFinished {
                turn_id,
                activity: "compacting".to_string(),
                output: "done".to_string(),
            },
            ActorEvent::RetryAccepted { target },
            ActorEvent::RetryRefused { target, reason: RetryRefused::NotLast },
        ] {
            let kind = event.kind();
            assert_eq!(
                present.reached(present.agents[0], event),
                present.users(),
                "{kind} goes to the users, not to the agents"
            );
        }
    }

    /// Issues 234, 269, 299: a command and a request to answer again go to
    /// the agent they name; what a command answers to its issuer, or to
    /// every user - never to an agent.
    #[test]
    fn a_command_concerns_whom_it_names() {
        let present = Present::new();
        let (agent, issuer) = (present.agents[1], present.users[0]);
        let turn_id = Some(TurnId::new());
        let command = |to| ActorEvent::CommandExecuted {
            command: "agent wakeup".to_string(),
            args: String::new(),
            output: "Woke b.".to_string(),
            to,
            turn_id,
        };

        assert_eq!(
            present.reached(
                issuer,
                ActorEvent::CommandRequested {
                    command: "compact".to_string(),
                    args: String::new(),
                    agent
                }
            ),
            HashSet::from([agent])
        );
        assert_eq!(
            present.reached(
                issuer,
                ActorEvent::RetryRequested {
                    target: RetryTarget::Message(MessageId::new()),
                    author: agent
                }
            ),
            HashSet::from([agent])
        );
        assert_eq!(
            present.reached(
                issuer,
                ActorEvent::CommandRequested {
                    command: "compact".to_string(),
                    args: String::new(),
                    agent: issuer
                }
            ),
            HashSet::new(),
            "only an agent carries one out"
        );
        assert_eq!(
            present.reached(agent, command(None)),
            present.users(),
            "everybody's answer, to the users"
        );
        assert_eq!(
            present.reached(agent, command(Some(issuer))),
            HashSet::from([issuer]),
            "a private one, to its issuer"
        );
        assert_eq!(
            present.reached(
                agent,
                ActorEvent::CommandFailed {
                    command: "compact".to_string(),
                    reason: "no".to_string(),
                    to: issuer,
                    turn_id
                }
            ),
            HashSet::from([issuer])
        );
    }

    /// Issue 567: what an actor did not take goes back to whom it was of, alone - whoever refused.
    #[test]
    fn a_refusal_concerns_whom_it_refuses_alone() {
        let present = Present::new();
        let (user, approver) = (present.users[0], present.approver);
        let refused = |to| ActorEvent::EventRefused {
            to,
            refused: "InquiryAnswered".to_string(),
            message: None,
            reason: Rejection::Forbidden,
        };
        assert_eq!(present.reached(approver, refused(user)), HashSet::from([user]));
        assert_eq!(present.reached(present.agents[0], refused(user)), HashSet::from([user]));
    }

    /// Issues 81, 148: an approval goes through the approvers - the agent's ask to them, theirs to
    /// the users, or to the one user it names (issue 603), a user's answer to them, their decision
    /// to the users and the agent that asked; the agent's withdrawal to them, and their closing of
    /// it to the users.
    #[test]
    fn an_approval_concerns_the_approvers_and_through_them_the_users() {
        use crate::approval::{ApprovalDecision, ApprovalStatus, ApprovalVerdict};
        use crate::inquiry::testing::make_asked_approval;
        use crate::inquiry::{Answer, Inquiry};
        let present = Present::new();
        let (agent, user, approver) = (present.agents[0], present.users[0], present.approver);
        let ActorId::Agent(agent_id) = agent else { unreachable!() };
        let approval = make_asked_approval(SessionId::new(), ChannelId::new(), agent_id);
        let put = |to| ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval.clone()), to };
        let withdrawn = || ActorEvent::InquiryWithdrawn { id: approval.id };
        let closed = || ActorEvent::InquiryClosed { id: approval.id, shown_to: None };
        let decided = |status| ActorEvent::InquiryDecided {
            verdict: ApprovalVerdict::new(approval.id, agent_id),
            status,
        };

        for asked in [put(None), withdrawn()] {
            let kind = asked.kind();
            assert_eq!(
                present.reached(agent, asked),
                HashSet::from([approver]),
                "{kind}: internal, not shown to the users yet"
            );
        }
        for asked in [put(None), closed()] {
            assert_eq!(
                present.reached(approver, asked),
                present.users(),
                "what the users act on, or no longer"
            );
        }
        assert_eq!(present.reached(approver, put(Some(user))), HashSet::from([user]), "a newcomer");
        assert_eq!(
            present.reached(agent, put(Some(user))),
            HashSet::from([approver]),
            "agent's: no"
        );
        assert!(
            present.reached(user, withdrawn()).is_empty(),
            "only the agent that asked withdraws"
        );
        let decision = ApprovalDecision {
            by: user,
            name: "user".to_string(),
            by_rule: None,
            at: Default::default(),
        };
        let answered = ActorEvent::InquiryAnswered {
            id: approval.id,
            answer: Answer::Approval { approved: true, decision },
        };
        assert_eq!(
            present.reached(user, answered),
            HashSet::from([approver]),
            "a user's answer, to the approver alone"
        );
        for status in [ApprovalStatus::Approved, ApprovalStatus::Timeout] {
            assert!(
                present.reached(user, decided(status)).is_empty(),
                "{status:?}: the approver's"
            );
        }
        let all = present.users().into_iter().chain([agent]).collect::<HashSet<_>>();
        let statuses = [
            ApprovalStatus::Approved,
            ApprovalStatus::Denied,
            ApprovalStatus::Timeout,
            ApprovalStatus::Unapprovable,
        ];
        for status in statuses {
            assert_eq!(
                present.reached(approver, decided(status)),
                all,
                "{status:?} ends the approval for the users, and goes to the agent that asked"
            );
        }
    }

    /// Issue 165: an agent's questions, and their closing, go to the users,
    /// to those asked alone if sensitive; a user's answer to the agent that
    /// asked alone.
    #[test]
    fn questions_concern_the_users_asked_and_the_answers_the_agent_asking() {
        use crate::inquiry::testing::make_asked_questions;
        use crate::inquiry::{Answer, Inquiry};
        let present = Present::new();
        let (agent, alice) = (present.agents[0], present.users[0]);
        let ActorId::Agent(agent_id) = agent else { unreachable!() };
        let put = |sensitive| {
            let mut asked =
                make_asked_questions(SessionId::new(), ChannelId::new(), agent_id, alice);
            asked.asks.sensitive = sensitive;
            ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked), to: None }
        };
        let closed = |shown_to| ActorEvent::InquiryClosed { id: InquiryId::new(), shown_to };

        assert_eq!(
            present.reached(agent, put(false)),
            present.users(),
            "every user sees what the agent waits for"
        );
        assert_eq!(
            present.reached(agent, put(true)),
            HashSet::from([alice]),
            "sensitive: those asked alone"
        );
        assert!(present.reached(alice, put(false)).is_empty(), "only an agent asks");
        assert_eq!(present.reached(agent, closed(None)), present.users());
        assert_eq!(present.reached(agent, closed(Some(vec![alice]))), HashSet::from([alice]));
        let answered = |answer| ActorEvent::InquiryAnswered { id: InquiryId::new(), answer };
        let responses = Answer::Responses { agent_id, responses: Vec::new() };
        assert_eq!(
            present.reached(alice, answered(responses)),
            HashSet::from([agent]),
            "neither the other agent, the other users nor the approver"
        );
        let declined = || answered(Answer::Declined { agent_id });
        assert_eq!(present.reached(alice, declined()), HashSet::from([agent]), "declined");
        assert!(present.reached(present.agents[1], declined()).is_empty(), "only a user answers");
    }

    /// Issues 200, 278, 304, 418: what only asks, and what the channel or
    /// the moderator say of their own, goes to nobody by the rule - the
    /// moderator and the channel name whom.
    #[test]
    fn what_only_asks_concerns_nobody() {
        let present = Present::new();
        let user = present.users[0];
        for event in [
            ActorEvent::ResponseRequested { reason: RequestReason::Chosen },
            ActorEvent::WakeupRequested,
            ActorEvent::NudgeRequested { participant: present.agents[0] },
            ActorEvent::ChainCutOff {
                message: MessageId::new(),
                max_agent_hops: 3,
                not_asked: Vec::new(),
            },
            ActorEvent::ResponderUndecided { message: MessageId::new() },
            ActorEvent::NotDrawnIn { message: MessageId::new(), mentioned: Vec::new() },
            ActorEvent::EventRejected {
                rejected: "CompleteMessageGenerated".to_string(),
                message: None,
                reason: Rejection::Forbidden,
            },
        ] {
            let kind = event.kind();
            assert!(present.reached(user, event).is_empty(), "{kind}");
        }
    }

    /// Issue 223: of what the history does not record, the answers to
    /// questions are not lost on the way; the rest is transient.
    #[test]
    fn of_what_is_not_recorded_only_the_answers_are_kept() {
        let turn_id = TurnId::new();
        let message = make_message(id(1));
        for (event, transient) in [
            (
                ActorEvent::InquiryAnswered {
                    id: InquiryId::new(),
                    answer: Answer::Responses { agent_id: AgentId::new(), responses: Vec::new() },
                },
                false,
            ),
            (
                ActorEvent::InquiryAnswered {
                    id: InquiryId::new(),
                    answer: Answer::Declined { agent_id: AgentId::new() },
                },
                false,
            ),
            (ActorEvent::PartialMessageGenerated(message.clone()), true),
            (ActorEvent::PartialMessageGenerated(Message { internal: true, ..message }), true),
            (ActorEvent::StateChanged(ActorState::Idle), true),
            (ActorEvent::ResponseStarted { turn_id }, true),
            (ActorEvent::ActivityStarted { turn_id, activity: "compacting".to_string() }, true),
            (
                ActorEvent::PlanStepFinished {
                    turn_id,
                    step_index: 0,
                    total_steps: 1,
                    description: "first".to_string(),
                },
                true,
            ),
            (ActorEvent::WakeupRequested, true),
            (ActorEvent::NudgeRequested { participant: ActorId::None }, true),
        ] {
            let kind = event.kind();
            assert!(
                Envelope::new(EventContext::default(), event.clone()).entry().is_none(),
                "{kind} is not recorded"
            );
            assert_eq!(event.is_transient(), transient, "{kind}");
        }
    }
}
