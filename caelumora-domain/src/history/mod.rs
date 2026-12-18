//! The history of a channel (issues 06, 417): the chain of what happened in it - messages said,
//! each of an agent's own with what it was produced from, reclassifications (issue 133), changes to
//! what was said (issue 234), where the steps of a plan began (issue 263), how turns ended (issue
//! 258) and who joined or left (issue 408) - read into the messages as they stand (issue 197).
//! Every entry is the envelope it came in, as the history records its event (issue 650), with
//! whose word it is and whom it went to (`Recorded`, issue 417), so that it can be delivered again
//! from here (`Recorded::delivered_at`, issue 223); and read only for a reader, who is given what
//! of it they may see (`Recorded::as_seen_by`), and who stands somewhere in it (`Heard`).
//!
//! Its parts: what is recorded and whom it went to (`recorded`), who reads it and where they stand
//! (`reader`), what a page of it is filtered by (`filter`), and what it folds as it is written
//! (`standing`); here the history itself, what is read from it and how it is changed (`History`,
//! `HistoryPage`).

mod filter;
mod reader;
mod recorded;
mod standing;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use filter::{HistoryField, KeptItem};
pub use reader::{Attended, Heard, Reader, Takes, EVERY_POSITION};
pub use recorded::{Audience, Recipients, Recorded};
pub use standing::{Attendance, HistoryFold, StandingItems};

use crate::actor::{ActorEvent, ActorId, Envelope};
use crate::chain::{Chain, Position};
use crate::channel::ThreadId;
use crate::digest;
use crate::digest::Digest;
use crate::message::{Message, MessageId};
use crate::turn::GivenUpReason;
use crate::work::TurnId;

/// The conversation as it happened - a `Chain` of the same `Node` type as a
/// `Transcript`'s tree. What it records is read from start to end into the messages as
/// they stand: a reclassification, a modification or a revocation applies to
/// a message said before it, so it is folded in the order things happened
/// (`fold`). A message taken back stays, without what it said
/// (`Message::revoked`), so that whatever names it by id finds it.
pub type History = Chain<Recorded>;

/// How many entries of a history its holder keeps in memory at least (issue
/// 379): the rest is read from the store.
pub const WINDOW: u64 = 200;

/// A page of a history's items (issues 218, 379): the last ones before a
/// position, as `items` gives them, where the page before it ends, and which
/// history it was read from. Each item is what happened as its reader sees it: the envelope it
/// came in, as the history delivers it again (`Recorded::delivered_at`) - its event, who sent it,
/// when, where it stands (`EventContext::position`, what a client tells it by, issue 417) and
/// where it happened (`Envelope::thread`, issue 595).
#[derive(Debug, Clone, Default)]
pub struct HistoryPage {
    /// The items, oldest first.
    pub items: Vec<Envelope>,
    /// The position of the oldest of `items`: what the page before this one
    /// is read before (`HistoryStore::page`); `None` if there is no older
    /// item to be had.
    pub earlier: Option<Position>,
    /// The digest of the history when the page was read: up to where it was
    /// read.
    pub digest: Option<Digest>,
}

impl HistoryPage {
    /// The events of its items alone, oldest first.
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &ActorEvent> {
        self.items.iter().map(|item| &item.event)
    }
}

impl Chain<Recorded> {
    /// The turn of `author` given up in `thread`, and why, if its end is the last thing of that
    /// thread's conversation (issues 259, 602, `ActorEvent::is_conversation`): what may be asked
    /// for anew as long as nothing followed it there - a notice or a request does not count, nor
    /// what happens in another thread.
    pub fn turn_given_up_last(
        &self,
        author: ActorId,
        thread: ThreadId,
    ) -> Option<(TurnId, GivenUpReason)> {
        let of_thread = |recorded: &&Recorded| recorded.thread() == Some(thread);
        let mut conversation = self.entries().rev().map(|node| &node.entry).filter(of_thread);
        let last = conversation.find(|recorded| recorded.event().is_conversation())?;
        match last.event() {
            ActorEvent::TurnGivenUp { turn_id, reason } if last.ends_turn_of(author) => {
                Some((*turn_id, reason.clone()))
            }
            _ => None,
        }
    }

    /// The message `id` as it stands, or `None` if it was never said here:
    /// as it was said, with every entry recorded after it folded into it
    /// (`ActorEvent::fold_into`), which only changes it if it names it or
    /// fits the channel. Read from where it was said on, not from the start,
    /// and nothing but it is cloned.
    pub fn message(&self, id: MessageId) -> Option<Message> {
        let said = self
            .entries()
            .rev()
            .find(|node| node.entry.event().said().is_some_and(|m| m.id == id))?;
        let mut message = said.entry.event().said()?.clone();
        for node in self.from(said.seq.next()) {
            node.entry.event().fold_into(&mut message);
        }
        Some(message)
    }

    /// Whether what `change` does to the message `id` is a change to
    /// record: whether it changes the message as it stands, if it holds
    /// it. Held from a position on (issue 379), it may not hold a message
    /// said before: the change is recorded then, and the store applies it to
    /// the message if it holds it - a change of a message it never held
    /// changes nothing there either.
    fn is_changed(&self, id: MessageId, change: impl FnOnce(&mut Message) -> bool) -> bool {
        match self.message(id) {
            Some(mut standing) => change(&mut standing),
            None => self.base() > Position::START,
        }
    }

    /// Records `recorded`, as the channel records what enters it (issue 417): an item after the
    /// last; a change - a modification, a revocation, a reclassification - only if it applies to
    /// the message as it stands (`Message::modify`, `Message::revoke`, `Message::reclassify`), or
    /// the message may have been said before what the history holds (`is_changed`); a fitting
    /// always. Returns whether it recorded it.
    pub fn enter(&mut self, recorded: Recorded) -> bool {
        let applies = match recorded.event() {
            ActorEvent::MessageModified(modified) => {
                self.is_changed(modified.id, |m| m.modify(modified))
            }
            ActorEvent::MessageRevoked { message, at } => {
                self.is_changed(*message, |m| m.revoke(*at))
            }
            ActorEvent::MessageReclassified { message, classification } => {
                self.is_changed(*message, |m| m.reclassify(classification))
            }
            _ => true,
        };
        if applies {
            self.push_with(recorded, digest::history_chain);
        }
        applies
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{fold, items_of, messages_of};
    use super::*;
    use crate::actor::testing::context_in;
    use crate::actor::{EventContext, RequestReason, RetryRefused, RetryTarget};
    use crate::agent::AgentId;
    use crate::channel::{ChannelId, ThreadId};
    use crate::confidentiality::{Classification, Confidentiality};
    use crate::message::testing::{id, make_message};
    use crate::session::SessionId;
    use crate::user::UserId;
    use chrono::Utc;

    /// Issue 599: what a history records by hand happens where its context says - its session,
    /// its channel, its thread and its chain -, and comes from the entry's sender, not the
    /// context's, so that it is delivered again from the history as from its sender.
    #[test]
    fn what_is_recorded_by_hand_happens_where_its_context_says_and_comes_from_its_sender() {
        let bob = ActorId::User(UserId::new());
        let context = EventContext {
            thread_id: ThreadId::new(),
            span_depth: 2,
            ..EventContext::new(SessionId::new(), ChannelId::new(), ActorId::System, "system")
        };
        let mut history = History::default();
        history.push(&context, Message { sender_id: bob, ..make_message(id(1)) });
        let recorded = &history.entries().last().expect("recorded").entry;
        assert_eq!(recorded.sender, bob);
        assert_eq!(
            recorded.envelope.context,
            EventContext {
                sender_id: bob,
                initiator_id: bob,
                sender_name: String::new(),
                ..context
            }
        );
    }

    #[test]
    fn a_turn_given_up_is_found_while_its_end_is_the_last_thing() {
        let context = context_in(ChannelId::new());
        let (agent, other) = (ActorId::Agent(AgentId::new()), ActorId::Agent(AgentId::new()));
        let turn = TurnId::new();
        let mut history = History::default();
        history.push(&context, make_message(id(1)));
        assert_eq!(history.turn_given_up_last(agent, context.thread_id), None, "no turn ended");
        let by = |sender_id| EventContext { sender_id, ..context.clone() };
        history.record(
            &by(agent),
            ActorEvent::TurnGivenUp { turn_id: turn, reason: GivenUpReason::Left },
        );
        assert_eq!(
            history.turn_given_up_last(agent, context.thread_id),
            Some((turn, GivenUpReason::Left))
        );
        assert_eq!(history.turn_given_up_last(other, context.thread_id), None, "another agent's");
        // What was only told or asked of it is no part of the conversation
        // (issue 417).
        history.record(
            &by(other),
            ActorEvent::RetryRefused {
                target: RetryTarget::Turn(turn),
                reason: RetryRefused::NotLast,
            },
        );
        history.record(
            &by(ActorId::System),
            ActorEvent::ResponseRequested { reason: RequestReason::Chosen },
        );
        assert_eq!(
            history.turn_given_up_last(agent, context.thread_id),
            Some((turn, GivenUpReason::Left)),
            "a notice and a request do not count"
        );
        history.push(&context, make_message(id(2)));
        assert_eq!(
            history.turn_given_up_last(agent, context.thread_id),
            None,
            "something followed it"
        );
    }

    /// Issue 602: a turn given up is found by the thread it ran in, whatever happens in another.
    #[test]
    fn a_turn_given_up_is_found_in_its_thread_whatever_happens_in_another() {
        let context = context_in(ChannelId::new());
        let elsewhere = EventContext { thread_id: ThreadId::new(), ..context.clone() };
        let agent = ActorId::Agent(AgentId::new());
        let turn = TurnId::new();
        let mut history = History::default();
        let given_up = ActorEvent::TurnGivenUp { turn_id: turn, reason: GivenUpReason::Left };
        history.record(&EventContext { sender_id: agent, ..context.clone() }, given_up);
        history.push(&elsewhere, make_message(id(1)));
        let found = history.turn_given_up_last(agent, context.thread_id);
        assert_eq!(found, Some((turn, GivenUpReason::Left)), "in its thread");
        assert_eq!(history.turn_given_up_last(agent, elsewhere.thread_id), None, "not elsewhere");
    }

    #[test]
    fn its_items_are_the_messages_as_they_stand_and_how_turns_ended() {
        let context = context_in(ChannelId::new());
        let (finished, given_up) = (TurnId::new(), TurnId::new());
        let mut history = History::default();
        history.push(&context, make_message(id(1)));
        history.record(
            &context,
            ActorEvent::PlanStepStarted {
                turn_id: finished,
                step_index: 0,
                total_steps: 1,
                description: "first".to_string(),
            },
        );
        history.push(&context, Message { turn_id: Some(finished), ..make_message(id(2)) });
        history.record(
            &context,
            ActorEvent::TurnFinished { turn_id: finished, messages: Vec::new(), deferred: false },
        );
        history.modify(
            &context,
            Message { content: Some("changed".to_string()), ..make_message(id(1)) },
        );
        history.push(&context, Message { turn_id: Some(given_up), ..make_message(id(3)) });
        history.record(
            &context,
            ActorEvent::TurnGivenUp { turn_id: given_up, reason: GivenUpReason::Left },
        );
        history.fit_into(&context, &Classification::CHANNEL_DEFAULT);

        let items = items_of(&history);
        let kinds: Vec<String> = items
            .iter()
            .map(|item| match item {
                ActorEvent::CompleteMessageGenerated(message) => {
                    format!("said {}", message.content.clone().unwrap_or_default())
                }
                ActorEvent::TurnFinished { turn_id, .. } => {
                    format!("finished {}", *turn_id == finished)
                }
                ActorEvent::TurnGivenUp { turn_id, .. } => {
                    format!("given up {}", *turn_id == given_up)
                }
                ActorEvent::PlanStepStarted { turn_id, description, .. } => {
                    format!("step {description} {}", *turn_id == finished)
                }
                other => format!("{other:?}"),
            })
            .collect();
        let text = |n: u128| format!("said {}", make_message(id(n)).content.unwrap_or_default());
        assert_eq!(
            kinds,
            [
                "said changed".to_string(),
                "step first true".to_string(),
                text(2),
                "finished true".to_string(),
                text(3),
                "given up true".to_string(),
            ],
            "in the order they happened, the change folded into its message, the fitting in every one"
        );
        assert_eq!(messages_of(&history).len(), 3, "the messages alone, as before");
    }

    #[test]
    fn a_change_of_a_message_before_what_is_held_is_recorded_for_the_store() {
        let context = context_in(ChannelId::new());
        let mut history = History::default();
        history
            .extend(&context, vec![make_message(id(1)), make_message(id(2)), make_message(id(3))]);
        assert!(!history.revoke(&context, id(9), Utc::now()), "a message it never held, whole");
        history.mark_stored();
        history.keep_from(Position::new(2));
        assert!(
            history.revoke(&context, id(1), Utc::now()),
            "before what it holds: recorded, the store applies it"
        );
        assert!(
            history.modify(
                &context,
                Message { content: Some("changed".to_string()), ..make_message(id(3)) }
            ),
            "one it holds as before"
        );
        assert!(
            history.revoke(&context, id(3), Utc::now())
                && !history.revoke(&context, id(3), Utc::now()),
            "and taken back once"
        );
        assert_eq!(history.end().get(), 6);
    }

    #[test]
    fn a_range_folded_gives_its_messages_as_the_whole_history_does() {
        let context = context_in(ChannelId::new());
        let public = Classification::general(Confidentiality::Public);
        let mut history = History::default();
        history.extend(&context, vec![make_message(id(1)), make_message(id(2))]);
        let from = history.end();
        history.extend(&context, vec![make_message(id(3)), make_message(id(4))]);
        history.modify(
            &context,
            Message { content: Some("changed".to_string()), ..make_message(id(3)) },
        );
        history.revoke(&context, id(1), Utc::now());
        history.fit_into(&context, &public);
        history.reclassify(&context, id(4), Classification::general(Confidentiality::Internal));

        let whole: Vec<Message> = fold(history.entries()).into_iter().map(|(_, m)| m).collect();
        let range: Vec<(Position, Message)> =
            fold(history.from(from)).into_iter().map(|(node, m)| (node.seq, m)).collect();
        assert_eq!(
            range.iter().map(|(seq, _)| seq.get()).collect::<Vec<_>>(),
            [2, 3],
            "the messages of the range, where they were said"
        );
        assert_eq!(
            serde_json::to_value(range.into_iter().map(|(_, m)| m).collect::<Vec<_>>()).unwrap(),
            serde_json::to_value(&whole[2..]).unwrap(),
            "as they stand"
        );
        assert_eq!(history.message(id(3)).and_then(|m| m.content).as_deref(), Some("changed"));
        assert_eq!(
            history.message(id(3)).map(|m| m.classification),
            Some(public),
            "fitted after it"
        );
        assert!(history.message(id(1)).is_some_and(|m| m.revoked.is_some()));
    }

    #[test]
    fn a_reclassification_is_recorded_and_read_into_the_messages_as_they_stand() {
        let context = context_in(ChannelId::new());
        let public = Classification::general(Confidentiality::Public);
        let internal = Classification::general(Confidentiality::Internal);
        let said = |n, classification: &Classification| Message {
            classification: classification.clone(),
            ..make_message(id(n))
        };
        let mut history = History::default();
        history.extend(&context, vec![said(1, &internal), said(2, &internal), said(3, &internal)]);
        let before = history.digest();

        assert!(history.reclassify(&context, id(2), public.clone()), "said before the last");
        assert!(!history.reclassify(&context, id(9), public.clone()), "never said here");
        let mut revoked = history.clone();
        revoked.revoke(&context, id(1), Utc::now());
        assert!(
            !revoked.reclassify(&context, id(1), public.clone()),
            "taken back: nothing left to release"
        );
        assert_ne!(history.digest(), before, "recorded: the digest covers it");
        assert_eq!(history.entries().len(), 4, "one entry");
        assert_eq!(
            history.message(id(2)).map(|m| m.classification),
            Some(public.clone()),
            "read as it stands"
        );
        assert_eq!(
            messages_of(&history).iter().map(|m| m.classification.clone()).collect::<Vec<_>>(),
            [internal.clone(), public.clone(), internal],
            "and among what was said"
        );

        let entries = history.entries().len();
        history.fit_into(&context, &public);
        history.fit_into(&context, &public);
        assert_eq!(
            history.entries().len(),
            entries + 2,
            "recorded, also when nothing is left to fit"
        );
        assert!(messages_of(&history).iter().all(|m| m.classification == public));

        let loaded: History =
            serde_json::from_value(serde_json::to_value(&history).unwrap()).unwrap();
        assert_eq!(
            messages_of(&loaded).iter().map(|m| &m.classification).collect::<Vec<_>>(),
            [&public, &public, &public]
        );
    }

    #[test]
    fn what_was_recorded_since_the_history_was_stored_replays_onto_it() {
        let context = context_in(ChannelId::new());
        let public = Classification::general(Confidentiality::Public);
        let mut history = History::default();
        history.extend(&context, vec![make_message(id(1)), make_message(id(2))]);
        let mut stored: History =
            serde_json::from_value(serde_json::to_value(&history).unwrap()).unwrap();
        history.mark_stored();

        history.reclassify(&context, id(2), public.clone());
        history.fit_into(&context, &public);
        let changes = history.changes().expect("changed");
        assert_eq!(changes.entries.len(), 2, "one entry each: {changes:?}");
        stored.apply(changes).unwrap();
        assert_eq!(stored.digest(), history.digest());
        assert!(messages_of(&stored).iter().all(|m| m.classification == public));
    }

    #[test]
    fn a_change_is_recorded_and_read_into_the_messages_as_they_stand() {
        let context = context_in(ChannelId::new());
        let at = Utc::now();
        let modified = |n, content: &str| Message {
            content: Some(content.to_string()),
            timestamp: at,
            ..make_message(id(n))
        };
        let mut history = History::default();
        history
            .extend(&context, vec![make_message(id(1)), make_message(id(2)), make_message(id(3))]);
        let before = history.digest();

        assert!(history.modify(&context, modified(1, "corrected")), "said before the last");
        assert!(history.revoke(&context, id(2), at));
        assert!(!history.modify(&context, modified(9, "never said")), "never said here");
        assert!(!history.modify(&context, modified(2, "too late")), "taken back already");
        assert!(
            !history
                .modify(&context, Message { sender_id: ActorId::System, ..make_message(id(3)) }),
            "by another sender"
        );
        assert_ne!(history.digest(), before, "recorded: the digest covers it");
        assert_eq!(history.entries().len(), 5, "one entry each, nothing rewritten");

        let messages = messages_of(&history);
        assert_eq!(
            messages.iter().map(|m| m.id).collect::<Vec<_>>(),
            [id(1), id(2), id(3)],
            "in their places, the one taken back too"
        );
        assert_eq!(
            (messages[0].content.as_deref(), messages[0].modified),
            (Some("corrected"), Some(at))
        );
        let revoked = history.message(id(2)).expect("a message taken back is still found");
        assert!(revoked.content.is_none() && revoked.revoked == Some(at));

        let loaded: History =
            serde_json::from_value(serde_json::to_value(&history).unwrap()).unwrap();
        assert_eq!(messages_of(&loaded)[0].content.as_deref(), Some("corrected"));
        assert_eq!(loaded.digest(), history.digest());
    }

    #[test]
    fn a_change_since_the_history_was_stored_replays_onto_it() {
        let context = context_in(ChannelId::new());
        let mut history = History::default();
        history.extend(&context, vec![make_message(id(1)), make_message(id(2))]);
        let mut stored: History =
            serde_json::from_value(serde_json::to_value(&history).unwrap()).unwrap();
        history.mark_stored();

        history.revoke(&context, id(2), Utc::now());
        stored.apply(history.changes().expect("changed")).unwrap();
        assert_eq!(stored.digest(), history.digest());
        assert!(stored.message(id(2)).is_some_and(|m| m.revoked.is_some()));
    }
}
