//! Who reads a channel's record and where they stand in it (issues 223, 417, 651): the reader,
//! who is given what of an envelope they may see, from the history or live (`Reader`), how a
//! participant takes in its channel (`Takes`), the positions delivered to them (`Heard`), and where
//! they took part (`Attended`, issue 557).

use crate::actor::{ActorId, Envelope};
use crate::agent::AgentId;
use crate::chain::Position;
use crate::channel::ThreadId;
use crate::confidentiality::Visibility;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ops::Range;

/// Every position of a history: the range of a participant from its start on.
pub const EVERY_POSITION: Range<Position> = Position::START..Position::MAX;

/// How a participant takes in its channel (issue 643): what of what goes to every participant
/// reaches it (`Recipients`), told by its actor (`Actor::takes`) and carried by its reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    /// The whole channel, which it sorts by thread itself - a person's frontend.
    Channel,
    /// The threads it takes part in - an agent.
    Threads,
}

/// Where a participant took part in a channel (issues 417, 557): a range of positions of its
/// history, in the thread it took part in - the one the context of its join names. What went to
/// every participant that takes it in as it does while it took part reached it: for one that takes
/// in its threads, what happened in that thread or in the whole channel (`holds`); for one that
/// takes in the whole channel, anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attended {
    pub thread: ThreadId,
    pub range: Range<Position>,
}

impl Attended {
    /// Whether what happened at `seq`, in the thread `happened_in` - `None`: in the whole
    /// channel -, happened while and where the participant took part.
    pub fn holds(&self, seq: Position, happened_in: Option<ThreadId>) -> bool {
        self.range.contains(&seq) && happened_in.is_none_or(|thread| thread == self.thread)
    }
}

/// Where a reader of a history stands in it (issue 223): `next`, the first
/// position not yet delivered to it in order, and `taken`, the positions
/// after it delivered ahead of their turn - an approval taken while a turn
/// waits, the rest kept for later (`EventReceiver::recv_matching`). What a
/// reader that falls behind reads on from, and what an agent stores with
/// what it took in, so that a restart delivers what the stored state lacks,
/// nothing twice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    next: Position,
    /// Each after `next`, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    taken: Vec<Position>,
}

impl Heard {
    /// Nothing delivered from `next` on.
    pub fn at(next: Position) -> Self {
        Self { next, taken: Vec::new() }
    }

    /// The first position not delivered in order.
    pub fn next(&self) -> Position {
        self.next
    }

    /// Whether what is at `seq` was delivered.
    pub fn has(&self, seq: Position) -> bool {
        seq < self.next || self.taken.binary_search(&seq).is_ok()
    }

    /// What is at `seq` was delivered in order: everything before it was
    /// delivered, or is not for the reader - and so was what was taken
    /// ahead right after it.
    pub fn took(&mut self, seq: Position) {
        self.next = self.next.max(seq.next());
        let next = self.next;
        self.taken.retain(|taken| *taken >= next);
        while self.taken.first() == Some(&self.next) {
            self.taken.remove(0);
            self.next = self.next.next();
        }
    }

    /// What is at `seq` was delivered ahead of its turn - in order, if it
    /// is the next.
    pub fn took_ahead(&mut self, seq: Position) {
        if seq == self.next {
            return self.took(seq);
        }
        if let Err(at) = self.taken.binary_search(&seq) {
            if seq > self.next {
                self.taken.insert(at, seq);
            }
        }
    }
}

/// Who reads a history, and so what of an entry they are given (`Recorded::as_seen_by`, issue
/// 417) - and what of an envelope a recipient is given live, by the same rule (`given`, issue
/// 651). There is no read of a history without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reader {
    /// A participant, now or formerly - or whom may read what an agent saw, reading as that agent:
    /// what went to them and what they sent, the latter in full. `contexts` are the agents whose
    /// context it may read (`ReadContextAgent`, issue 630); `takes` how it takes in the channel,
    /// told by whoever reads for it.
    Participant { actor: ActorId, contexts: BTreeSet<AgentId>, takes: Takes },
    /// Someone who may read the channel but takes no part in it - its
    /// session's owner, a reader from another channel: what went to
    /// everybody, as everybody was given it.
    Outsider,
    /// The channel itself, for its own checks - whether a message can be
    /// changed: everything, as it was recorded.
    Channel,
}

impl Reader {
    /// `actor`, reading as itself, of no agent's context, taking in the channel as `takes` says.
    pub fn participant(actor: ActorId, takes: Takes) -> Self {
        Self::Participant { actor, contexts: BTreeSet::new(), takes }
    }

    /// How far the reader sees into what `sender` sent (issue 651): as far as the owner where it
    /// is a participant that may read the context of `sender`, an agent (issues 628, 630); as far
    /// as the channel where it is any other participant or an outsider; `None` where it is
    /// `sender` or the channel, which are given what was recorded.
    pub(crate) fn visibility_of(&self, sender: ActorId) -> Option<Visibility> {
        let reads_context_of_sender = |contexts: &BTreeSet<AgentId>| match sender {
            ActorId::Agent(agent) => contexts.contains(&agent),
            _ => false,
        };
        match self {
            Reader::Channel => None,
            Reader::Participant { actor, .. } if *actor == sender => None,
            Reader::Participant { contexts, .. } if reads_context_of_sender(contexts) => {
                Some(Visibility::Owner)
            }
            Reader::Participant { .. } | Reader::Outsider => Some(Visibility::Channel),
        }
    }

    /// What the reader is given of `envelope`, which `sender` sent (issues 417, 651): what was
    /// recorded where it is `sender` or the channel, otherwise the envelope as far as it sees into
    /// what `sender` sent (`visibility_of`), with the calls it invoked whole
    /// (`Envelope::as_seen_by`); `None` where nothing of it is left to show. What it is given of an
    /// entry of the history (`Recorded::as_seen_by`), and what the channel delivers it live.
    pub fn given(&self, envelope: &Envelope, sender: ActorId) -> Option<Envelope> {
        match self.visibility_of(sender) {
            None => Some(envelope.clone()),
            Some(visibility) => envelope.as_seen_by(self.actor(), visibility),
        }
    }

    /// Who reads, as whom a reader is given what they invoked (`Message::as_seen_by`): the
    /// participant; nobody in particular for an outsider and the channel.
    pub(super) fn actor(&self) -> ActorId {
        match self {
            Reader::Participant { actor, .. } => *actor,
            Reader::Outsider | Reader::Channel => ActorId::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::{ActorEvent, EventContext};
    use crate::channel::ChannelId;
    use crate::message::testing::make_message;
    use crate::message::{Message, MessageId};
    use crate::operation::{CallVisibility, Invoker};
    use crate::session::SessionId;
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolCall;
    use crate::user::UserId;
    use crate::work::TurnId;

    /// Issues 628, 630, 645, 651: of what an agent sends - a piece streaming, a complete message,
    /// the answer of a turn that finished, each message as they are given it -, a reader of its
    /// context is given what only its owner sees - the reasoning and a hidden call -, the person
    /// who invoked a call of it that call whole, anybody else what is published; the agent itself
    /// and the channel what was recorded.
    #[test]
    fn a_reader_is_given_what_it_sees_of_what_an_agent_sent() {
        let agent_id = AgentId::new();
        let helper = ActorId::Agent(agent_id);
        let alice = UserId::new();
        let context = EventContext::new(SessionId::new(), ChannelId::new(), helper, "helper");
        let message = Message {
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![ToolCall {
                visibility: CallVisibility::HIDDEN,
                invoker: Invoker::Person(alice),
                ..make_tool_call("recall")
            }],
            ..make_message(MessageId::new())
        };
        let words = make_message(MessageId::new());
        let reading =
            |actor, contexts| Reader::Participant { actor, contexts, takes: Takes::Channel };
        let of_helper = BTreeSet::from([agent_id]);
        let readers = [
            (reading(ActorId::User(alice), of_helper.clone()), (true, 1)),
            (reading(ActorId::User(alice), BTreeSet::new()), (false, 1)),
            (reading(ActorId::User(UserId::new()), of_helper), (true, 1)),
            (reading(ActorId::User(UserId::new()), BTreeSet::new()), (false, 0)),
            (Reader::Outsider, (false, 0)),
            (Reader::participant(helper, Takes::Threads), (true, 1)),
            (Reader::Channel, (true, 1)),
        ];
        let events = [
            ActorEvent::PartialMessageGenerated(message.clone()),
            ActorEvent::CompleteMessageGenerated(message.clone()),
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![words, message],
                deferred: false,
            },
        ];
        for event in events {
            let envelope = Envelope::new(context.clone(), event);
            for (reader, expected) in &readers {
                let given = reader.given(&envelope, helper).expect("its words for everybody");
                assert_eq!(given.context, envelope.context, "{reader:?}: in its context");
                let seen: Vec<_> = given
                    .event
                    .messages()
                    .iter()
                    .map(|m| (m.reasoning.is_some(), m.tool_calls.len()))
                    .collect();
                assert_eq!(seen.last(), Some(expected), "{reader:?} of {}", envelope.describe());
                assert!(seen.len() == 1 || seen[0] == (false, 0), "each message as given");
            }
        }
    }

    /// Issue 223: where a reader stands - what was delivered in order, and
    /// what ahead of it, forgotten once passed.
    #[test]
    fn a_reader_stands_after_what_was_delivered_in_order_and_ahead() {
        let at = Position::new;
        let mut heard = Heard::at(at(3));
        assert!(heard.has(at(2)) && !heard.has(at(3)), "before where it begins");
        heard.took_ahead(at(6));
        heard.took_ahead(at(2));
        assert!(heard.has(at(6)) && !heard.has(at(5)), "taken ahead");
        heard.took(at(4));
        assert_eq!(
            heard.next(),
            at(5),
            "past what was delivered in order, what lies between not for it"
        );
        assert!(heard.has(at(6)), "still taken ahead");
        heard.took(at(5));
        assert_eq!(heard, Heard::at(at(7)), "and what was taken ahead right after it");
        heard.took_ahead(at(9));
        heard.took(at(10));
        assert_eq!(heard, Heard::at(at(11)), "what was taken ahead is forgotten once passed");
        heard.took(at(1));
        assert_eq!(heard.next(), at(11), "never back");
        let stored: Heard = serde_json::from_value(serde_json::to_value(&heard).unwrap()).unwrap();
        assert_eq!(stored, heard);
    }
}
