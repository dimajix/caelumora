//! What a history folds as it is written (issues 379, 417, 657): its items as they stand - every
//! message with every change since folded into it (`StandingItems`) - and who took part when and
//! where (`Attendance`), both taken from the chain node by node and made anew from it at any time;
//! what a store keeps of them is told by `HistoryFold`, the history's `Fold`.

use super::{Attended, HistoryEntry, KeptItem, Reader, Recorded};
use crate::actor::ActorId;
use crate::chain::{Node, Position};
use crate::channel::ThreadId;
use crate::message::MessageId;
use crate::store::state::{Fold, Folded, FoldedItem};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

/// What a history folds as it is written, as a store keeps it: each item as it stands, as it is
/// kept to be judged (`KeptItem`), about the message it said, and its attendance as the chain's
/// document.
#[derive(Debug)]
pub struct HistoryFold;

impl Fold for HistoryFold {
    /// Every item for a fitting (`HistoryEntry::Fitted`), else those of the messages the nodes
    /// change.
    fn changes(&self, added: &[Node<Value>]) -> Result<Option<Vec<MessageId>>, String> {
        let added: Vec<Node<Recorded>> = typed(added)?;
        if added.iter().any(|node| matches!(node.entry.entry, HistoryEntry::Fitted { .. })) {
            return Ok(None);
        }
        Ok(Some(added.iter().filter_map(|node| node.entry.entry.changed()).collect()))
    }

    fn take(
        &self,
        items: Vec<(Position, Value)>,
        document: Option<Value>,
        added: &[Node<Value>],
    ) -> Result<Folded, String> {
        let items = items
            .into_iter()
            .map(|(at, item)| Ok((at, read::<KeptItem>(item)?.item)))
            .collect::<Result<Vec<_>, String>>()?;
        let mut items = StandingItems::from(items);
        let mut attendance: Attendance = document.map(read).transpose()?.unwrap_or_default();
        for node in typed::<Recorded>(added)? {
            items.take(&node);
            attendance.take(&node);
        }
        kept(items, &attendance)
    }

    fn of(&self, nodes: &[Node<Value>]) -> Result<Folded, String> {
        let nodes: Vec<Node<Recorded>> = typed(nodes)?;
        kept(StandingItems::of(&nodes), &Attendance::of(&nodes))
    }
}

/// `value` as a `T`, an error naming what failed.
fn read<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}

/// `nodes`, each with its entry as an `E`.
fn typed<E: DeserializeOwned>(nodes: &[Node<Value>]) -> Result<Vec<Node<E>>, String> {
    nodes.iter().cloned().map(Node::read).collect()
}

/// `items` and `attendance` as a store keeps them.
fn kept(items: StandingItems, attendance: &Attendance) -> Result<Folded, String> {
    let items = Vec::<(Position, Recorded)>::from(items)
        .into_iter()
        .map(|(at, item)| {
            let about = item.entry.said().map(|message| message.id);
            let item = serde_json::to_value(KeptItem::of(at, item)).map_err(|e| e.to_string())?;
            Ok(FoldedItem { at, about, item })
        })
        .collect::<Result<_, String>>()?;
    let document = serde_json::to_value(attendance).map_err(|e| e.to_string())?;
    Ok(Folded { items, document })
}

/// Who took part in a channel when and where (issues 417, 557, 602): each participant's ranges of
/// positions in which it was given what went to every participant, oldest first, each in the thread
/// the context of its `ParticipantJoined` names, from the `from` of the `HistoryShared` before that
/// join, or else from the join, up to the `until` of its `ParticipantLeft` in that thread
/// (`Attended`): each range a membership, which a join begins and a leave ends (issue 659). At most
/// one range of a participant is open in a thread, and several in several threads: a join is
/// recorded only where a membership begins, and one recorded in a thread where its range is open
/// begins none. Each range keeps its membership's identity: the position of the join that began it.
/// Folded of the chain beside the items, by `take`, and folded anew with them; kept whole beside
/// the chain - also by a database (issue 04), which would otherwise rebuild in SQL what a share
/// before a join gives.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Attendance {
    /// Each participant's ranges, each with the position of the join that began it.
    attended: Vec<(ActorId, Attended, Position)>,
    /// What the `HistoryShared` before a join shared, from where.
    shared: Vec<(ActorId, Position)>,
    /// The position after the last entry taken in.
    end: Position,
}

impl Attendance {
    /// The attendance that `nodes` - a chain from its start, in the order its
    /// entries were added - record.
    pub fn of<'a>(nodes: impl IntoIterator<Item = &'a Node<Recorded>>) -> Self {
        let mut attendance = Self::default();
        for node in nodes {
            attendance.take(node);
        }
        attendance
    }

    /// Takes `node`, the next of the chain, in - once: a node before the end of what was taken in
    /// is not taken in again. A share is kept for the join that follows it, a join opens a range in
    /// its thread and begins a membership there - nothing while one of its participant is open
    /// there, the share with it -, and a leave closes the one open in its thread and ends its
    /// membership.
    pub fn take(&mut self, node: &Node<Recorded>) {
        if node.seq < self.end {
            return;
        }
        self.end = node.seq.next();
        match &node.entry.entry {
            HistoryEntry::HistoryShared { participant, from, .. } => {
                self.shared.retain(|(of, _)| of != participant);
                self.shared.push((*participant, *from));
            }
            HistoryEntry::ParticipantJoined { participant, .. } => {
                let from = self
                    .shared
                    .iter()
                    .position(|(of, _)| of == participant)
                    .map_or(node.seq, |at| self.shared.remove(at).1);
                let thread = node.entry.context.thread_id;
                if self.open_range(*participant, thread).is_none() {
                    let range = from..Position::MAX;
                    self.attended.push((*participant, Attended { thread, range }, node.seq));
                }
            }
            HistoryEntry::ParticipantLeft { participant, until, .. } => {
                let thread = node.entry.context.thread_id;
                if let Some(open) = self.open_range(*participant, thread) {
                    open.end = (*until).max(open.start);
                }
            }
            _ => {}
        }
    }

    /// The open range of `participant` in `thread`, if it takes part there.
    fn open_range(
        &mut self,
        participant: ActorId,
        thread: ThreadId,
    ) -> Option<&mut Range<Position>> {
        self.attended
            .iter_mut()
            .rev()
            .find(|(of, at, _)| {
                *of == participant && at.thread == thread && at.range.end == Position::MAX
            })
            .map(|(_, at, _)| &mut at.range)
    }

    /// The open ranges, each with its participant and the position of the join that began it.
    fn open(&self) -> impl Iterator<Item = &(ActorId, Attended, Position)> {
        self.attended.iter().filter(|(_, at, _)| at.range.end == Position::MAX)
    }

    /// Where `participant` takes part now (issue 659): each thread with the identity of its
    /// membership there, the position of the `ParticipantJoined` that began it.
    pub fn memberships(&self, participant: ActorId) -> BTreeMap<ThreadId, Position> {
        let of_participant = self.open().filter(|(of, ..)| *of == participant);
        of_participant.map(|(_, at, joined)| (at.thread, *joined)).collect()
    }

    /// Where `participant` took part, oldest first.
    pub fn of_participant(&self, participant: ActorId) -> Vec<Attended> {
        self.attended
            .iter()
            .filter(|(of, ..)| *of == participant)
            .map(|(_, at, _)| at.clone())
            .collect()
    }

    /// Who takes part now, each with the threads of its open ranges (`HistoryStore::attending`).
    pub fn attending(&self) -> HashMap<ActorId, BTreeSet<ThreadId>> {
        let mut attending: HashMap<ActorId, BTreeSet<ThreadId>> = HashMap::new();
        for (actor, at, _) in self.open() {
            attending.entry(*actor).or_default().insert(at.thread);
        }
        attending
    }

    /// Where `reader` took part, which it reads by (`Recorded::seen_by`): a participant's own;
    /// nowhere for anyone else.
    pub fn of_reader(&self, reader: &Reader) -> Vec<Attended> {
        match reader {
            Reader::Participant { actor, .. } => self.of_participant(*actor),
            Reader::Outsider | Reader::Channel => Vec::new(),
        }
    }
}

/// Items of a history as they stand, each at the position of the entry that
/// added it, in the order of their positions: all of a history's items, or
/// a run of them, as a store keeps them (issue 379). Folded of the chain
/// by `take`, by the one rule of folding (`HistoryEntry::fold_into`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(from = "Vec<(Position, Recorded)>", into = "Vec<(Position, Recorded)>")]
pub struct StandingItems {
    items: Vec<(Position, Recorded)>,
    /// Where the item of each message is in `items`.
    by_message: HashMap<MessageId, usize>,
}

impl StandingItems {
    /// The items of `nodes` - a chain from its start, in the order its
    /// entries were added - as they stand.
    pub fn of<'a>(nodes: impl IntoIterator<Item = &'a Node<Recorded>>) -> Self {
        let mut items = Self::default();
        for node in nodes {
            items.take(node);
        }
        items
    }

    /// Takes `node`, the next of the chain, in: an item after the last, a
    /// change into the item it changes - a fitting into every item.
    pub fn take(&mut self, node: &Node<Recorded>) {
        if node.entry.entry.is_item() {
            self.push(node);
        } else {
            self.amend(&node.entry.entry);
        }
    }

    /// Adds `node`, an item, after the last - once: an item at a position
    /// it holds already, or before it, is not added again.
    pub fn push(&mut self, node: &Node<Recorded>) {
        if self.items.last().is_some_and(|(last, _)| *last >= node.seq) {
            return;
        }
        if let Some(message) = node.entry.entry.said() {
            self.by_message.insert(message.id, self.items.len());
        }
        self.items.push((node.seq, node.entry.clone()));
    }

    /// Applies `change` to the item it changes, if it holds it - a fitting
    /// to every item -, and says whether it held any.
    pub fn amend(&mut self, change: &HistoryEntry) -> bool {
        if matches!(change, HistoryEntry::Fitted { .. }) {
            for (_, item) in &mut self.items {
                if let HistoryEntry::Said { message, .. } = &mut item.entry {
                    change.fold_into(message);
                }
            }
            return !self.items.is_empty();
        }
        let Some(&at) = change.changed().and_then(|id| self.by_message.get(&id)) else {
            return false;
        };
        if let HistoryEntry::Said { message, .. } = &mut self.items[at].1.entry {
            change.fold_into(message);
        }
        true
    }

    /// The item that said the message `id`, as it stands, with its
    /// position, if it holds it.
    pub fn said(&self, id: MessageId) -> Option<&(Position, Recorded)> {
        self.by_message.get(&id).map(|&at| &self.items[at])
    }

    /// The items before the position `before`, newest first.
    pub fn newest_before(&self, before: Position) -> impl Iterator<Item = &(Position, Recorded)> {
        let end = self.items.partition_point(|(seq, _)| *seq < before);
        self.items[..end].iter().rev()
    }

    /// The position after the last item, `0` if it holds none.
    pub fn end(&self) -> Position {
        self.items.last().map_or(Position::START, |(seq, _)| seq.next())
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

impl From<Vec<(Position, Recorded)>> for StandingItems {
    fn from(items: Vec<(Position, Recorded)>) -> Self {
        let by_message = items
            .iter()
            .enumerate()
            .filter_map(|(at, (_, item))| item.entry.said().map(|message| (message.id, at)))
            .collect();
        Self { items, by_message }
    }
}

impl From<StandingItems> for Vec<(Position, Recorded)> {
    fn from(items: StandingItems) -> Self {
        items.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::testing::context_in;
    use crate::actor::EventContext;
    use crate::channel::ChannelId;
    use crate::confidentiality::Classification;
    use crate::history::testing::joined;
    use crate::history::{Audience, History};
    use crate::message::testing::{id, make_message};
    use crate::message::Message;
    use crate::user::UserId;
    use chrono::Utc;

    /// What a history folds as it is written is what it folds of its nodes one by one: a
    /// modification is folded into the item kept of its message, the attendance goes on from the
    /// one kept, and a fitting changes every item.
    #[test]
    fn a_history_folds_its_nodes_into_what_is_kept_of_it() {
        let context = context_in(ChannelId::new());
        let alice = ActorId::User(UserId::new());
        let mut history = History::default();
        history.enter(Recorded::new(joined(alice), alice, Audience::Everybody, &context));
        history.push(&context, make_message(id(1)));
        let written = |nodes: Vec<&Node<Recorded>>| -> Vec<Node<Value>> {
            nodes
                .iter()
                .map(|node| node.with_entry(serde_json::to_value(&node.entry).unwrap()))
                .collect()
        };
        let kept = HistoryFold.of(&written(history.entries().collect())).unwrap();
        let about: Vec<_> = kept.items.iter().map(|kept| kept.about).collect();
        assert_eq!(about, [None, Some(id(1))], "the join and the message said, about it");

        let modified = HistoryEntry::Modified {
            message: Message { content: Some("changed".to_string()), ..make_message(id(1)) },
        };
        history.enter(Recorded::new(modified, alice, Audience::Everybody, &context));
        let added = written(history.entries().skip(2).collect());
        assert_eq!(HistoryFold.changes(&added).unwrap(), Some(vec![id(1)]), "the item it changes");
        let said = kept.items.iter().filter(|kept| kept.about == Some(id(1)));
        let items = said.map(|kept| (kept.at, kept.item.clone())).collect();
        let taken = HistoryFold.take(items, Some(kept.document.clone()), &added).unwrap();
        let item: KeptItem = serde_json::from_value(taken.items[0].item.clone()).unwrap();
        assert_eq!(
            item.item.entry.said().and_then(|m| m.content.clone()).as_deref(),
            Some("changed")
        );
        let anew = HistoryFold.of(&written(history.entries().collect())).unwrap();
        assert!(anew.items.contains(&taken.items[0]), "the item as folded anew");
        assert_eq!(anew.document, taken.document, "and the attendance, gone on from the one kept");

        let fitted = written(vec![&Node {
            seq: Position::new(3),
            digest: history.digest().unwrap(),
            parent: None,
            entry: Recorded::new(
                HistoryEntry::Fitted { channel: Classification::CHANNEL_DEFAULT },
                alice,
                Audience::Everybody,
                &context,
            ),
        }]);
        assert_eq!(HistoryFold.changes(&fitted).unwrap(), None, "a fitting changes every item");
    }

    /// Issue 557: a participant takes part in the thread the context of its join names.
    #[test]
    fn a_participant_takes_part_in_the_thread_its_join_names() {
        use crate::actor::{ActorEvent, Envelope};
        let alice = ActorId::User(UserId::new());
        let thread = ThreadId::new();
        let context = EventContext { thread_id: thread, ..EventContext::default() };
        let joined = ActorEvent::ParticipantJoined {
            participant: alice,
            name: "alice".to_string(),
            into_channel: false,
        };
        let mut history = History::default();
        let recorded = Recorded::of(&Envelope::new(context, joined), alice, Audience::Everybody);
        assert!(history.enter(recorded.expect("a join is recorded")));
        assert_eq!(
            Attendance::of(history.entries()).of_participant(alice),
            [Attended { thread, range: Position::START..Position::MAX }],
            "in its join's thread, from its join on"
        );
    }

    /// Issue 590: who takes part now is whoever has a range open, with its thread - not one who
    /// left.
    #[test]
    fn who_takes_part_now_is_whoever_has_a_range_open() {
        let context = context_in(ChannelId::new());
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let mut history = History::default();
        let left = HistoryEntry::ParticipantLeft {
            participant: alice,
            name: String::new(),
            by: alice,
            by_name: String::new(),
            until: Position::new(2),
            at: Utc::now(),
            out_of_channel: false,
        };
        for (entry, sender) in [(joined(alice), alice), (left, alice)] {
            assert!(history.enter(Recorded::new(entry, sender, Audience::Everybody, &context)));
        }
        let thread = ThreadId::new();
        let elsewhere = EventContext { thread_id: thread, ..context };
        assert!(history.enter(Recorded::new(joined(bob), bob, Audience::Everybody, &elsewhere)));
        let attending = Attendance::of(history.entries()).attending();
        let only_bob = HashMap::from([(bob, BTreeSet::from([thread]))]);
        assert_eq!(attending, only_bob, "bob, in the thread he joined");
    }

    /// Issue 659: a participant's membership of a thread is the one its last join there began,
    /// while no leave there ended it - not one ended, nor a join while it takes part.
    #[test]
    fn a_membership_is_identified_by_the_join_that_began_it() {
        let context = context_in(ChannelId::new());
        let alice = ActorId::User(UserId::new());
        let left = HistoryEntry::ParticipantLeft {
            participant: alice,
            name: String::new(),
            by: alice,
            by_name: String::new(),
            until: Position::START,
            at: Utc::now(),
            out_of_channel: true,
        };
        let mut history = History::default();
        assert!(Attendance::of(history.entries()).memberships(alice).is_empty(), "never joined");
        // 0: joined, 1: let go, 2: joined again, 3: joined while she takes part.
        for entry in [joined(alice), left.clone(), joined(alice), joined(alice)] {
            assert!(history.enter(Recorded::new(entry, alice, Audience::Everybody, &context)));
        }
        let line = context.thread_id;
        let now = Attendance::of(history.entries()).memberships(alice);
        assert_eq!(
            now,
            BTreeMap::from([(line, Position::new(2))]),
            "the one her second join began"
        );
        assert!(history.enter(Recorded::new(left, alice, Audience::Everybody, &context)));
        let now = Attendance::of(history.entries()).memberships(alice);
        assert!(now.is_empty(), "none once she left");
    }

    /// Issue 659: a join recorded where its participant's range is open begins no membership - no
    /// second range, and the open one keeps its start, whatever its share gives; the leave closes
    /// the one range.
    #[test]
    fn a_join_where_its_participant_takes_part_begins_no_membership() {
        let context = context_in(ChannelId::new());
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let said = |n: u128| HistoryEntry::Said {
            message: Message { sender_id: bob, ..make_message(id(n)) },
        };
        let mut history = History::default();
        for (entry, sender) in [
            (joined(bob), bob),     // 0
            (said(1), bob),         // 1
            (joined(alice), alice), // 2
            (said(2), bob),         // 3
            (joined(alice), alice), // 4: nothing shared, the range stays
            (
                HistoryEntry::HistoryShared {
                    participant: alice,
                    from: Position::new(1),
                    by: bob,
                    by_name: String::new(),
                    at: Utc::now(),
                },
                ActorId::System,
            ), // 5
            (joined(alice), alice), // 6: what was shared reaches back to 1, the range stays
            (said(3), bob),         // 7
            (
                HistoryEntry::ParticipantLeft {
                    participant: alice,
                    name: String::new(),
                    by: alice,
                    by_name: String::new(),
                    until: Position::new(8),
                    at: Utc::now(),
                    out_of_channel: false,
                },
                alice,
            ), // 8
            (said(4), bob),         // 9: after she left
        ] {
            assert!(history.enter(Recorded::new(entry, sender, Audience::Everybody, &context)));
        }
        let ranges: Vec<_> = Attendance::of(history.entries())
            .of_participant(alice)
            .into_iter()
            .map(|at| (at.range.start.get(), at.range.end.get()))
            .collect();
        assert_eq!(ranges, [(2, 8)], "one range, from her first join to where she left");
    }

    /// Issue 602: a participant takes part in two threads at once, with a range in each, and a
    /// leave in one thread closes the range there alone.
    #[test]
    fn a_participant_takes_part_in_threads_each_with_a_range_of_its_own() {
        let context = context_in(ChannelId::new());
        let line = context.thread_id;
        let thread = ThreadId::new();
        let there = EventContext { thread_id: thread, ..context.clone() };
        let alice = ActorId::User(UserId::new());
        let left = HistoryEntry::ParticipantLeft {
            participant: alice,
            name: String::new(),
            by: alice,
            by_name: String::new(),
            until: Position::new(3),
            at: Utc::now(),
            out_of_channel: false,
        };
        let mut history = History::default();
        for (entry, context) in [
            (joined(alice), &context), // 0: in the line
            (joined(alice), &there),   // 1: in the thread as well
            (joined(alice), &there),   // 2: again there, which goes on
            (left, &there),            // 3: out of the thread alone
        ] {
            assert!(history.enter(Recorded::new(entry, alice, Audience::Everybody, context)));
        }
        let attendance = Attendance::of(history.entries());
        assert_eq!(
            attendance.of_participant(alice),
            [
                Attended { thread: line, range: Position::START..Position::MAX },
                Attended { thread, range: Position::new(1)..Position::new(3) },
            ],
            "a range in each thread, the thread's closed by its leave"
        );
        let attending = HashMap::from([(alice, BTreeSet::from([line]))]);
        assert_eq!(attendance.attending(), attending, "in the line still");
    }
}
