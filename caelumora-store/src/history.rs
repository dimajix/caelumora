//! A history as a store keeps it (issue 379): its chain, which is the truth and only appended to,
//! and beside it what it folds as it is written (`HistoryFold`: the items as they stand and who
//! took part when and where), folded anew from the chain at any time. The chain is written by the
//! put of the state that holds it (`StateStore`); the `HistoryStore` is the read side - over the
//! core of a `StateStore`, `Histories` (issue 657) -, for whoever reads a history without holding
//! it - always as a reader, who is given what of each entry they may see (`Recorded::as_seen_by`,
//! issue 417): a predicate over what the store keeps of an entry and where the reader took part,
//! which the domain gives as data too (`Filter::seen_by`, issue 451), so that a database answers it
//! as a `WHERE`. What else a page keeps - the messages of one sender, those heard, those of a
//! classification the reader may copy - is a condition as data as well (`Filter<HistoryField>`,
//! issue 421). Both are judged on an item as it is kept (`KeptItem`).

use crate::StateStore;
use async_trait::async_trait;
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope};
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::channel::{ChannelId, ChannelState, ThreadId};
use caelumora_domain::digest::Digest;
use caelumora_domain::history::{
    Attendance, Attended, HistoryField, HistoryFold, HistoryPage, KeptItem, Reader, Recorded,
};
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::query::{meeting, Filter};
use caelumora_domain::store::state::{ChainReader, PartKey, State};
use caelumora_domain::store::{StoreError, StoreResult};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Debug;
use std::ops::Range;
use std::sync::Arc;

/// The read side of the histories a store keeps (issue 379), one per channel (issue 417). A history
/// is written with the state that holds it (`StateStore::put`); what is read here is as fresh as
/// what was put. Positions are those of the chain (`Node::seq`); a history no store holds reads as
/// empty.
#[async_trait]
pub trait HistoryStore: Debug + Send + Sync {
    /// The last `limit` items - at least one - before the position `before`,
    /// the last ones without it, none before the position `from`, of those
    /// `reader` may see as they may see them and that meet `filter`, judged
    /// on the item as it is recorded: a page of the
    /// history as it stands (issue 218), oldest first, with `earlier` set if
    /// an older item from `from` on is kept, and the digest of the history
    /// as it was read. The page counts what its reader sees; where the history
    /// they may read begins is the store's to know (`attendance`), `from` only
    /// bounds a query - what is new since a reader last read. Read backwards
    /// in the cost of the page and of what it passes over.
    async fn page(
        &self,
        channel: ChannelId,
        reader: &Reader,
        from: Position,
        before: Option<Position>,
        limit: usize,
        filter: Option<&Filter<HistoryField>>,
    ) -> StoreResult<HistoryPage>;

    /// The item that said the message `id` - `CompleteMessageGenerated`, its message as it stands,
    /// with what it was produced from - and its position, as `reader` may see it, with what else
    /// was recorded of it: its context names the thread it was said in (issue 602). `None` if it
    /// was never said in the history, or not to them.
    async fn said(
        &self,
        channel: ChannelId,
        reader: &Reader,
        id: MessageId,
    ) -> StoreResult<Option<(Position, Recorded)>>;

    /// The entries of the chain at the positions `range` holds that `reader` may see, as they may
    /// see them, in the order they were added: what was added since an entry before the range was,
    /// up to its end. Each keeps its node's position and digest, the chain's: the envelope it came
    /// in (issue 223), as it is delivered again (`Recorded::delivered_at`).
    async fn entries(
        &self,
        channel: ChannelId,
        reader: &Reader,
        range: Range<Position>,
    ) -> StoreResult<Vec<Node<Recorded>>>;

    /// The answer of the turn whose end is at the position `end` (issue
    /// 223): its messages said that are not internal, as they were said,
    /// as `reader` may see them, oldest first - what its end carried as it
    /// was delivered (`ActorEvent::TurnFinished`), and what the history
    /// holds as the messages said before it (`answer_of`). Empty if nothing
    /// at `end` ends a turn.
    async fn answer(
        &self,
        channel: ChannelId,
        reader: &Reader,
        end: Position,
    ) -> StoreResult<Vec<Message>>;

    /// Where `actor` was given what went to every participant of the channel (`Attendance`):
    /// its ranges of positions, each in the thread it took part in (issue 557), oldest first;
    /// none if it never was one, the last open - to `Position::MAX` - while it is.
    async fn attendance(&self, channel: ChannelId, actor: ActorId) -> StoreResult<Vec<Attended>>;

    /// Who takes part in the channel's history now, and where: each actor with a range of
    /// attendance still open, with the threads of those ranges (issues 590, 602).
    async fn attending(
        &self,
        channel: ChannelId,
    ) -> StoreResult<HashMap<ActorId, BTreeSet<ThreadId>>>;

    /// Folds the items and the attendance anew from the chain: what
    /// repairs them, and what shows that they are folded of it.
    async fn rebuild(&self, channel: ChannelId) -> StoreResult<()>;
}

/// The item at the position `seq` as `reader`, with `attended` as where it took part
/// (`Attendance::of_reader`), may see it, with the thread it happened in, if it meets `filter`:
/// what the read side returns of an item it read.
///
/// # Errors
/// `StoreError::Validation` if the item cannot be judged by `filter`.
fn seen(
    reader: &Reader,
    attended: &[Attended],
    filter: Option<&Filter<HistoryField>>,
    (seq, item): &(Position, Recorded),
) -> StoreResult<Option<Envelope>> {
    if !item.seen_by(*seq, reader, attended) {
        return Ok(None);
    }
    if let Some(filter) = filter {
        if meeting(KeptItem::of(*seq, item.clone()), Some(filter))?.is_none() {
            return Ok(None);
        }
    }
    let seen = item.as_seen_by(*seq, reader, attended);
    Ok(seen.map(|seen| seen.delivered_at(*seq)))
}

/// The entries of `nodes` that `reader`, with `attended` as where it took part, may see, as they
/// may see them, each in its node with what else was recorded of it: what the read side returns of
/// the chain it read.
fn seen_nodes<'a>(
    reader: &Reader,
    attended: &[Attended],
    nodes: impl IntoIterator<Item = &'a Node<Recorded>>,
) -> Vec<Node<Recorded>> {
    nodes
        .into_iter()
        .filter_map(|node| {
            let seen = node.entry.as_seen_by(node.seq, reader, attended)?;
            Some(node.with_entry(seen))
        })
        .collect()
}

/// The answer of the turn whose end is `ended` (`HistoryStore::answer`): its messages said that are
/// not internal, as `reader`, with `attended` as where it took part, may see them, oldest first,
/// gathered from `older` - the entries before its end, newest first - back to the end of the turn
/// before of the same actor: an agent's turns do not overlap, so none of the turn's messages lies
/// before it. Empty if `ended` is no turn's end.
fn answer_of<'a>(
    ended: &Recorded,
    older: impl IntoIterator<Item = &'a Node<Recorded>>,
    reader: &Reader,
    attended: &[Attended],
) -> Vec<Message> {
    let ActorEvent::TurnFinished { turn_id, .. } = ended.event() else { return Vec::new() };
    let actor = ended.envelope.context.sender_id;
    let mut answer: Vec<Message> = older
        .into_iter()
        .take_while(|node| !node.entry.ends_turn_of(actor))
        .filter(|node| {
            node.entry
                .event()
                .said()
                .is_some_and(|message| message.turn_id == Some(*turn_id) && !message.internal)
        })
        .filter_map(|node| {
            node.entry
                .as_seen_by(node.seq, reader, attended)
                .and_then(|seen| seen.event().said().cloned())
        })
        .collect();
    answer.reverse();
    answer
}

/// The page that `newest` - items newest first, as `reader` may see them and
/// as they meet a filter (`seen`), as the read side reads them backwards from a
/// position - gives: the first `limit` of them - at least one - from the
/// position `from` on, oldest first, and `earlier` if one more is there;
/// read from the history `digest` names. Reads no further than that.
///
/// # Errors
/// The first error among the items it reads.
fn page_of(
    newest: impl IntoIterator<Item = StoreResult<Option<Envelope>>>,
    from: Position,
    limit: usize,
    digest: Option<Digest>,
) -> StoreResult<HistoryPage> {
    let limit = limit.max(1);
    let mut read: Vec<Envelope> = Vec::new();
    for item in newest {
        if read.len() > limit {
            break;
        }
        let Some(item) = item? else { continue };
        if item.context.position.is_some_and(|seq| seq < from) {
            break;
        }
        read.push(item);
    }
    let earlier = (read.len() > limit)
        .then(|| {
            read.truncate(limit);
            read.last().and_then(|item| item.context.position)
        })
        .flatten();
    read.reverse();
    Ok(HistoryPage { items: read, earlier, digest })
}

/// How many items or nodes a history is read back by at once.
const BATCH: usize = 256;

/// The read side of the histories over the core of a `StateStore` (issue 657), the same for every
/// backend: the chain of a channel's state (`ChannelState::HISTORY`), and what is folded of it as
/// it is written (`HistoryFold`).
#[derive(Debug)]
pub struct Histories {
    states: Arc<dyn StateStore>,
}

impl Histories {
    /// The histories `states` keeps.
    pub fn over(states: Arc<dyn StateStore>) -> Self {
        Self { states }
    }

    /// What is kept of the history of `channel`.
    fn chain(&self, channel: ChannelId) -> Box<dyn ChainReader + '_> {
        self.states.chain(history_of(channel))
    }

    /// Who took part in the history of `channel` when; nobody if nothing is kept.
    async fn attendance_of(&self, channel: ChannelId) -> StoreResult<Attendance> {
        let kept = self.states.folded(history_of(channel));
        kept.await?.map_or(Ok(Attendance::default()), |kept| read(channel, kept.document))
    }

    /// The nodes of the history of `channel` at the positions `range` holds, in the order `order`,
    /// at most `limit`.
    async fn nodes(
        &self,
        channel: ChannelId,
        range: Range<Position>,
        order: Order,
        limit: Option<usize>,
    ) -> StoreResult<Vec<Node<Recorded>>> {
        let nodes = self.chain(channel).nodes(range, order, limit).await?;
        nodes.into_iter().map(|node| node.read().map_err(|e| unread(channel, &e))).collect()
    }
}

/// Where the history of `channel` lies: the chain of the channel's state.
fn history_of(channel: ChannelId) -> PartKey {
    PartKey::new(ChannelState::KIND, channel.into(), ChannelState::HISTORY)
}

/// `value`, kept of the history of `channel`, as a `T`.
fn read<T: DeserializeOwned>(channel: ChannelId, value: Value) -> StoreResult<T> {
    serde_json::from_value(value).map_err(|e| unread(channel, &e.to_string()))
}

/// That what is kept of the history of `channel` cannot be read, as `why` tells.
fn unread(channel: ChannelId, why: &str) -> StoreError {
    StoreError::Unreadable { what: format!("{}: {why}", history_of(channel)) }
}

#[async_trait]
impl HistoryStore for Histories {
    /// Reads the items backwards in batches of those the reader is given and the filter may meet,
    /// until the page is filled.
    async fn page(
        &self,
        channel: ChannelId,
        reader: &Reader,
        from: Position,
        before: Option<Position>,
        limit: usize,
        filter: Option<&Filter<HistoryField>>,
    ) -> StoreResult<HistoryPage> {
        let head: Option<Digest> = read(channel, self.chain(channel).head().await?)?;
        let attended = self.attendance_of(channel).await?.of_reader(reader);
        let asked = Filter::all_given([Filter::seen_by(reader, &attended), filter.cloned()]);
        let asked = asked.map(|asked| asked.by_path());
        let mut before = before.unwrap_or(Position::MAX);
        let mut newest = Vec::new();
        loop {
            let batch = self
                .states
                .items_before(history_of(channel), from..before, asked.as_ref(), BATCH)
                .await?;
            let whole = batch.len() == BATCH;
            for (at, kept) in batch {
                before = at;
                let item = (at, read::<KeptItem>(channel, kept)?.item);
                newest.extend(seen(reader, &attended, filter, &item)?);
            }
            if newest.len() > limit || !whole {
                break;
            }
        }
        page_of(newest.into_iter().map(|item| Ok(Some(item))), from, limit, head)
    }

    async fn said(
        &self,
        channel: ChannelId,
        reader: &Reader,
        id: MessageId,
    ) -> StoreResult<Option<(Position, Recorded)>> {
        let kept = self.states.items(history_of(channel), Some(&[id])).await?;
        let Some((at, kept)) = kept.into_iter().next() else { return Ok(None) };
        let found = read::<KeptItem>(channel, kept)?.item;
        let attended = self.attendance_of(channel).await?.of_reader(reader);
        Ok(found.as_seen_by(at, reader, &attended).map(|seen| (at, seen)))
    }

    async fn entries(
        &self,
        channel: ChannelId,
        reader: &Reader,
        range: Range<Position>,
    ) -> StoreResult<Vec<Node<Recorded>>> {
        let nodes = self.nodes(channel, range, Order::OldestFirst, None).await?;
        let attended = self.attendance_of(channel).await?.of_reader(reader);
        Ok(seen_nodes(reader, &attended, &nodes))
    }

    /// Reads the chain backwards in batches, until one holds the end of the turn before.
    async fn answer(
        &self,
        channel: ChannelId,
        reader: &Reader,
        end: Position,
    ) -> StoreResult<Vec<Message>> {
        let Some(ended) =
            self.nodes(channel, end..end.next(), Order::OldestFirst, None).await?.pop()
        else {
            return Ok(Vec::new());
        };
        let ActorEvent::TurnFinished { .. } = ended.entry.event() else {
            return Ok(Vec::new());
        };
        let actor = ended.entry.envelope.context.sender_id;
        let mut older: Vec<Node<Recorded>> = Vec::new();
        let mut before = end;
        loop {
            let read = self
                .nodes(channel, Position::START..before, Order::NewestFirst, Some(BATCH))
                .await?;
            let Some(oldest) = read.last() else { break };
            before = oldest.seq;
            let reached = read.iter().any(|node| node.entry.ends_turn_of(actor));
            older.extend(read);
            if reached {
                break;
            }
        }
        let attended = self.attendance_of(channel).await?.of_reader(reader);
        Ok(answer_of(&ended.entry, &older, reader, &attended))
    }

    async fn attendance(&self, channel: ChannelId, actor: ActorId) -> StoreResult<Vec<Attended>> {
        Ok(self.attendance_of(channel).await?.of_participant(actor))
    }

    async fn attending(
        &self,
        channel: ChannelId,
    ) -> StoreResult<HashMap<ActorId, BTreeSet<ThreadId>>> {
        Ok(self.attendance_of(channel).await?.attending())
    }

    async fn rebuild(&self, channel: ChannelId) -> StoreResult<()> {
        self.states.refold(history_of(channel), &HistoryFold).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::testing::context_in;
    use caelumora_domain::actor::{ActorEvent, EventContext, RequestReason};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::{
        Classification, Clearance, Clearances, Compartment, Compartments, Confidentiality, Reading,
        Visibility,
    };
    use caelumora_domain::content::testing::make_content_ref;
    use caelumora_domain::history::testing::{items_of, joined};
    use caelumora_domain::history::{
        Attendance, Attended, Audience, History, StandingItems, Takes,
    };
    use caelumora_domain::message::testing::{id, make_generated, make_message};
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::role::{RoleId, Roles};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCall, ToolCallResult, ToolResultStatus};
    use caelumora_domain::user::UserId;
    use chrono::Utc;

    fn label(item: &ActorEvent) -> String {
        match item.said() {
            Some(message) if message.revoked.is_some() => {
                format!("{} revoked", message.id.0.as_u128())
            }
            Some(message) => format!(
                "{} {}",
                message.id.0.as_u128(),
                message.content.clone().unwrap_or_default()
            ),
            None => "other".to_string(),
        }
    }

    #[test]
    fn items_derived_entry_by_entry_are_the_history_folded() {
        let context = context_in(ChannelId::new());
        let mut history = History::default();
        history.push(&context, make_message(id(1)));
        history.push(&context, make_message(id(2)));
        history.modify(
            &context,
            Message { content: Some("changed".to_string()), ..make_message(id(1)) },
        );
        history.push(&context, make_message(id(3)));
        assert!(history.revoke(&context, id(2), Utc::now()));
        history.fit_into(&context, &Classification::CHANNEL_DEFAULT);
        assert!(history.reclassify(&context, id(3), Classification::CHANNEL_DEFAULT));

        let mut items = StandingItems::default();
        for node in history.entries() {
            items.take(node);
        }
        let derived: Vec<String> = items
            .newest_before(Position::MAX)
            .map(|(_, item)| label(item.event()))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        assert_eq!(derived, items_of(&history).iter().map(label).collect::<Vec<_>>());
        assert_eq!(
            items.said(id(1)).map(|(seq, item)| (
                seq.get(),
                item.event().said().and_then(|m| m.content.clone())
            )),
            Some((0, Some("changed".to_string())))
        );
        assert!(items.said(id(9)).is_none());

        let again = StandingItems::of(history.entries());
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&items).unwrap(),
            "the same, derived at once"
        );
        let read: StandingItems =
            serde_json::from_value(serde_json::to_value(&items).unwrap()).unwrap();
        assert_eq!(
            read.said(id(3)).map(|(seq, _)| seq.get()),
            Some(3),
            "the index is made anew when it is read"
        );
        let node = history.from(Position::new(0)).next().unwrap().clone();
        items.push(&node);
        assert_eq!(items.newest_before(Position::MAX).count(), 3, "an item is added once");
    }

    /// `newest` as a store gives them to `page_of`, each seen, of the whole channel.
    fn all_seen(
        newest: impl IntoIterator<Item = (Position, Envelope)>,
    ) -> impl Iterator<Item = StoreResult<Option<Envelope>>> {
        newest.into_iter().map(|(seq, envelope)| {
            Ok(Some(Envelope {
                context: EventContext { position: Some(seq), ..envelope.context },
                ..envelope
            }))
        })
    }

    #[test]
    fn a_page_is_cut_from_the_newest_items() {
        let context = context_in(ChannelId::new());
        let message = |seq: u64| Message {
            content: Some(if seq.is_multiple_of(2) { "odd" } else { "even" }.to_string()),
            ..make_message(id(seq as u128 + 1))
        };
        let said =
            |message| Envelope::new(context.clone(), ActorEvent::CompleteMessageGenerated(message));
        let newest = |n: u64| (0..n).rev().map(move |seq| (Position::new(seq), said(message(seq))));
        let page = page_of(all_seen(newest(5)), Position::START, 2, None).unwrap();
        assert_eq!(
            (page.events().map(label).collect::<Vec<_>>(), page.earlier),
            (
                vec![
                    label(&newest(5).nth(1).unwrap().1.event),
                    label(&newest(5).next().unwrap().1.event)
                ],
                Some(Position::new(3))
            )
        );
        let page = page_of(all_seen(newest(5)), Position::new(3), 5, None).unwrap();
        assert_eq!(
            (page.items.len(), page.earlier),
            (2, None),
            "none before where the history read begins"
        );
        assert_eq!(page_of(all_seen(newest(0)), Position::START, 5, None).unwrap().items.len(), 0);
        assert_eq!(
            page_of(all_seen(newest(3)), Position::START, 0, None).unwrap().items.len(),
            1,
            "at least one"
        );
        let odd = Filter::containing("odd");
        let kept: Vec<(Position, Recorded)> = newest(5)
            .map(|(seq, said)| {
                let recorded = Recorded::of(&said, ActorId::None, Audience::Everybody);
                (seq, recorded.expect("a message is recorded"))
            })
            .collect();
        let page = page_of(
            kept.iter().map(|item| seen(&Reader::Channel, &[], Some(&odd), item)),
            Position::START,
            2,
            None,
        )
        .unwrap();
        assert_eq!(
            (page.events().map(label).collect::<Vec<_>>(), page.earlier),
            (
                vec![
                    label(&newest(5).nth(2).unwrap().1.event),
                    label(&newest(5).next().unwrap().1.event)
                ],
                Some(Position::new(2))
            ),
            "a page of those kept, full, and an older one kept"
        );
        assert!(
            page.items.iter().all(|item| item.thread() == Some(context.thread_id)),
            "each in the thread it happened in"
        );
    }

    /// `event`, sent by `sender` in a channel of its own.
    fn sent(sender: ActorId, event: ActorEvent) -> Envelope {
        Envelope::new(EventContext { sender_id: sender, ..context_in(ChannelId::new()) }, event)
    }

    /// `message`, said by its sender in a channel of its own.
    fn said(message: Message) -> Envelope {
        sent(message.sender_id, ActorEvent::CompleteMessageGenerated(message))
    }

    /// Whether `filter` keeps what `envelope` carries, recorded as everybody was given it.
    fn keeps(filter: &Filter<HistoryField>, envelope: Envelope) -> bool {
        let recorded = Recorded::of(&envelope, ActorId::System, Audience::Everybody);
        let item = (Position::START, recorded.expect("recorded"));
        seen(&Reader::Channel, &[], Some(filter), &item).unwrap().is_some()
    }

    /// Issues 587, 652: a heard call is found by what its description says, as words are
    /// compared; a call that is work is not.
    #[test]
    fn a_heard_call_is_found_by_its_description() {
        let call = ToolCall { heard: true, ..make_tool_call("run_command") };
        let called =
            Message { content: None, tool_calls: vec![call.clone()], ..make_message(id(1)) };
        let described =
            ToolCall { description: Some("Run in the workspace:\nls -la".into()), ..call };
        let work = ToolCall { heard: false, ..described.clone() };
        let work = Message { tool_calls: vec![work], ..called.clone() };
        let described = Message { tool_calls: vec![described], ..called.clone() };
        let containing = Filter::with_a_heard_call_containing;
        assert!(
            keeps(&containing("LS -la"), said(described.clone()))
                && !keeps(&containing("coffee"), said(described))
        );
        assert!(!keeps(&containing("run_command"), said(called)), "none without one");
        assert!(!keeps(&containing("LS -la"), said(work)), "nor of a call that is work");
    }

    /// Issue 421: what a page keeps is a condition over the message as it
    /// is recorded.
    #[test]
    fn a_filter_reads_a_message_as_it_is_recorded() {
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let by_alice = Message {
            sender_id: alice,
            content: Some("Zoë likes tea".to_string()),
            addressees: vec![bob],
            ..make_message(id(1))
        };
        let other = sent(alice, ActorEvent::ResponseRequested { reason: RequestReason::Mentioned });

        assert!(
            keeps(&Filter::said(), said(by_alice.clone()))
                && !keeps(&Filter::said(), other.clone()),
            "a message said"
        );
        assert!(
            keeps(&Filter::said_by(alice), said(by_alice.clone()))
                && !keeps(&Filter::said_by(bob), said(by_alice.clone()))
        );
        assert!(!keeps(&Filter::said_by(alice), other), "whoever asked for it, it is no message");
        assert!(keeps(&Filter::negated(Filter::said_by(bob)), said(by_alice.clone())));
        assert!(
            keeps(&Filter::containing("ZOE LIKES"), said(by_alice.clone()))
                && !keeps(&Filter::containing("coffee"), said(by_alice.clone())),
            "words, as names are compared"
        );
        assert!(
            keeps(&Filter::addressing(bob), said(by_alice.clone()))
                && !keeps(&Filter::addressing(alice), said(by_alice.clone()))
        );

        for message in [
            Message { content: None, ..by_alice.clone() },
            Message { content: Some(String::new()), ..by_alice.clone() },
        ] {
            assert!(
                !keeps(&Filter::written(), said(message.clone()))
                    && !keeps(&Filter::heard(), said(message)),
                "without words"
            );
        }
        let attached = Message {
            content: None,
            attachments: vec![make_content_ref("screen.png", b"png")],
            ..by_alice.clone()
        };
        assert!(
            !keeps(&Filter::written(), said(attached.clone()))
                && keeps(&Filter::heard(), said(attached.clone())),
            "an attachment alone is heard, though nothing is written"
        );
        let given = make_generated(id(2), vec![make_content_ref("drawn.png", b"png")]);
        assert!(
            keeps(&Filter::with_attachments(), said(attached.clone()))
                && !keeps(&Filter::with_attachments(), said(by_alice.clone()))
                && !keeps(&Filter::with_attachments(), said(given)),
            "what a message carries as attachments, not what its tool results gave"
        );
    }

    /// Issues 587, 652: whether a message is heard, and whether it carries a call or a result that
    /// is heard, are read as the message tells them - by the calls and results it carries, a
    /// person's or an agent's alike, never by its role -, as is whether it says something.
    #[test]
    fn a_heard_call_is_read_as_the_message_carries_it() {
        let alice = ActorId::User(UserId::new());
        let by_alice = Message {
            sender_id: alice,
            content: Some("Zoë likes tea".to_string()),
            ..make_message(id(1))
        };
        let attached = Message {
            content: None,
            attachments: vec![make_content_ref("screen.png", b"png")],
            ..by_alice.clone()
        };
        let called = Message {
            content: None,
            tool_calls: vec![ToolCall { heard: true, ..make_tool_call("run_command") }],
            ..by_alice.clone()
        };
        let work = Message { tool_calls: vec![make_tool_call("recall")], ..called.clone() };
        let results = Message {
            role: MessageRole::Tool,
            tool_calls: Vec::new(),
            tool_results: vec![ToolCallResult::of(
                &called.tool_calls[0],
                ToolResultStatus::Ok,
                "done".to_string(),
                Default::default(),
            )],
            ..called.clone()
        };
        // Whether each carries a heard call (`Message::carries_heard`, which its tests hold).
        for (message, carries_heard) in [
            (by_alice.clone(), false),
            (attached, false),
            (Message { role: MessageRole::Assistant, ..by_alice.clone() }, false),
            (Message { role: MessageRole::Tool, ..by_alice.clone() }, false),
            (Message { internal: true, ..by_alice.clone() }, false),
            (Message { internal: true, ..called.clone() }, true),
            (called.clone(), true),
            (Message { role: MessageRole::Assistant, ..called }, true),
            (work.clone(), false),
            (Message { role: MessageRole::Assistant, ..work }, false),
            (results, true),
        ] {
            assert_eq!(message.carries_heard(), carries_heard, "{message:?}");
            let carrying = keeps(&Filter::carrying_heard(), said(message.clone()));
            assert_eq!(carrying, carries_heard, "carrying_heard as carries_heard: {message:?}");
            assert_eq!(
                keeps(&Filter::heard(), said(message.clone())),
                message.is_heard(),
                "heard as {:?}, internal {}, calls {}",
                message.role,
                message.internal,
                message.tool_calls.len()
            );
            assert_eq!(
                keeps(&Filter::saying(), said(message.clone())),
                message.says_something(),
                "saying as {:?}, calls {}",
                message.role,
                message.tool_calls.len()
            );
        }
    }

    /// Issues 421, 655: what may be copied of a channel, or read of it by clearance, is read as a
    /// condition over the level and compartments of a message - the same as the rule it stands
    /// for, with a bound of one classification or of several.
    #[test]
    fn what_may_be_copied_is_read_as_the_flow_rule_decides() {
        let compartments = Compartments::new([
            (Compartment::new("hr"), vec![Compartment::new("finance")]),
            (Compartment::new("finance"), vec![]),
            (Compartment::new("legal"), vec![]),
        ])
        .unwrap();
        let classified = |level, names: &[&str]| {
            Classification::new(level, names.iter().map(|name| Compartment::new(*name))).unwrap()
        };
        let mut samples = vec![Classification::PUBLIC];
        for level in [
            Confidentiality::Internal,
            Confidentiality::Confidential,
            Confidentiality::StrictlyConfidential,
        ] {
            for names in [
                &[][..],
                &["hr"],
                &["finance"],
                &["legal"],
                &["hr", "finance"],
                &["finance", "legal"],
            ] {
                samples.push(classified(level, names));
            }
        }
        let (legal, staff) = (RoleId::new(), RoleId::new());
        let clearance = |level, compartment: Option<&str>| Clearance {
            level,
            compartment: compartment.map(Compartment::new),
        };
        let roles = Roles::new([
            (
                legal,
                "legal".to_string(),
                vec![
                    clearance(Confidentiality::Confidential, Some("legal")),
                    clearance(Confidentiality::Internal, Some("hr")),
                ],
            ),
            (
                staff,
                "staff".to_string(),
                vec![
                    clearance(Confidentiality::Internal, None),
                    clearance(Confidentiality::StrictlyConfidential, Some("finance")),
                ],
            ),
        ])
        .unwrap();
        let both = roles.clearances_of(&[legal, staff]);
        let limited = both.within(&roles.clearances_of(&[staff]));
        let mut readings = vec![Reading::Nothing, Reading::Whole];
        readings.extend(samples.iter().cloned().map(Clearances::up_to).map(Reading::Released));
        readings.extend([both, limited].map(Reading::Released));
        for reading in &readings {
            let filter = Filter::readable(reading, &compartments);
            for classification in &samples {
                let message =
                    said(Message { classification: classification.clone(), ..make_message(id(1)) });
                let kept = filter.as_ref().is_none_or(|filter| keeps(filter, message));
                assert_eq!(
                    kept,
                    reading.admits(classification, &compartments),
                    "{classification} under {reading:?}"
                );
            }
        }
        let other =
            sent(ActorId::System, ActorEvent::ResponseRequested { reason: RequestReason::Chosen });
        assert!(
            !keeps(
                &Filter::readable(
                    &Reading::Released(Clearances::up_to(Classification::PUBLIC)),
                    &compartments
                )
                .unwrap(),
                other
            ),
            "messages only"
        );
    }

    /// Issue 451: the rule of what a reader is given, as a filter over an
    /// item as it is kept, decides as `Recorded::seen_by` does - for every
    /// reader, sender, audience, kind of entry and position, in a
    /// participant's ranges or out of them; a reader of an agent's context
    /// among them, a message of nothing but its owner's reasoning
    /// (issue 630), one of nothing but a call a person invoked (issue 645), one of both, read
    /// by that person as a reader of its sender's context, one of nothing but a result only the
    /// owner sees, and a change of a message and one given to read (issue 651); and a reader given
    /// an entry is given something of it.
    #[test]
    fn what_a_reader_is_given_is_the_same_as_a_filter() {
        use caelumora_domain::actor::EventContext;
        use caelumora_domain::agent::AgentId;
        use caelumora_domain::approval::ApproverId;
        use caelumora_domain::history::Recipients;
        use std::collections::BTreeSet;
        let alice = ActorId::User(UserId::new());
        let bob_id = UserId::new();
        let bob = ActorId::User(bob_id);
        let agent_id = AgentId::new();
        let agent = ActorId::Agent(agent_id);
        let approver = ActorId::Approver(ApproverId::new());
        let (here, elsewhere) = (ThreadId::new(), ThreadId::new());
        // The delegate of a thread, given what goes to the watchers there (issue 557).
        let delegate = ActorId::Delegate(here);
        let actors = [alice, bob, agent, approver, delegate, ActorId::System];
        let events = kinds_of_entry(bob_id);
        let audiences = [
            Recipients::NOBODY,
            Recipients::participants(false),
            Recipients::participants(true),
            Recipients::APPROVERS,
            Recipients::only(vec![bob]),
            Recipients::only(vec![agent]),
            Recipients { named: vec![agent], ..Recipients::participants(false) },
        ];
        // Where a reader took part: nowhere, in one thread, in two (issue 557).
        let at = |thread, range| Attended { thread, range };
        let whereabouts = [
            vec![],
            vec![at(here, Position::new(2)..Position::new(6))],
            vec![
                at(here, Position::START..Position::new(1)),
                at(elsewhere, Position::new(8)..Position::MAX),
            ],
        ];
        let mut readers = vec![Reader::Channel, Reader::Outsider];
        // Each actor reading as it takes in the channel either way (issue 643).
        for takes in [Takes::Channel, Takes::Threads] {
            readers.extend(actors.iter().map(|actor| Reader::participant(*actor, takes)));
        }
        let contexts = BTreeSet::from([agent_id]);
        readers.push(Reader::Participant { actor: alice, contexts, takes: Takes::Channel });
        // One who invoked a call and may read its sender's context (issue 651).
        let contexts = BTreeSet::from([agent_id]);
        readers.push(Reader::Participant { actor: bob, contexts, takes: Takes::Channel });
        let mut decided = [0, 0];
        for event in &events {
            for sender in actors {
                for (recipients, thread) in
                    audiences.iter().flat_map(|r| [(r, here), (r, elsewhere)])
                {
                    let item = Recorded {
                        envelope: Envelope {
                            timestamp: Utc::now(),
                            context: EventContext { thread_id: thread, ..EventContext::default() },
                            event: event.clone(),
                        },
                        sender,
                        recipients: recipients.clone(),
                    };
                    for seq in [Position::START, Position::new(5), Position::new(9)] {
                        let kept = serde_json::to_value(KeptItem::of(seq, item.clone())).unwrap();
                        for reader in &readers {
                            for attended in &whereabouts {
                                let by_filter = Filter::seen_by(reader, attended)
                                    .is_none_or(|filter| filter.matches(&kept));
                                let seen = item.seen_by(seq, reader, attended);
                                assert_eq!(by_filter, seen, "{reader:?} of {event:?} from {sender} to {recipients:?} at {seq} in {attended:?}");
                                assert_eq!(item.as_seen_by(seq, reader, attended).is_some(), seen);
                                decided[usize::from(by_filter)] += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(decided.iter().all(|count| *count > 1000), "either way, often: {decided:?}");
    }

    /// Every kind of entry `what_a_reader_is_given_is_the_same_as_a_filter` judges, `bob` the
    /// person who invoked the calls among them.
    fn kinds_of_entry(bob: UserId) -> [ActorEvent; 10] {
        use caelumora_domain::operation::{CallVisibility, Invoker};
        let bobs_call = |at| Message {
            content: None,
            tool_calls: vec![ToolCall {
                visibility: CallVisibility::HIDDEN,
                invoker: Invoker::Person(bob),
                ..make_tool_call("recall")
            }],
            ..make_message(id(at))
        };
        [
            ActorEvent::CompleteMessageGenerated(make_message(id(1))),
            ActorEvent::CompleteMessageGenerated(Message { content: None, ..make_message(id(2)) }),
            ActorEvent::CompleteMessageGenerated(Message {
                content: None,
                reasoning: Some("weighing".to_string()),
                reasoning_visibility: Visibility::Owner,
                ..make_message(id(3))
            }),
            ActorEvent::ResponseRequested { reason: RequestReason::Chosen },
            // Of the whole channel, wherever its context is (issue 557).
            ActorEvent::MessageRevoked { message: id(1), at: Utc::now() },
            // A call bob invoked, which nobody but him and the readers of its sender's context is
            // given (issues 645, 651).
            ActorEvent::CompleteMessageGenerated(bobs_call(4)),
            // A result of the model's call that only the owner sees (issue 651).
            ActorEvent::CompleteMessageGenerated(Message {
                content: None,
                tool_results: vec![ToolCallResult::of(
                    &ToolCall { visibility: CallVisibility::HIDDEN, ..make_tool_call("recall") },
                    ToolResultStatus::Ok,
                    "teal".to_string(),
                    Default::default(),
                )],
                ..make_message(id(7))
            }),
            // The owner's reasoning, and a call bob invoked (issue 651).
            ActorEvent::CompleteMessageGenerated(Message {
                reasoning: Some("weighing".to_string()),
                reasoning_visibility: Visibility::Owner,
                ..bobs_call(5)
            }),
            // A change of bob's message, as his message; a message given to read, which holds no
            // call (issue 651).
            ActorEvent::MessageModified(bobs_call(4)),
            ActorEvent::GivenToRead {
                recipient: ActorId::System,
                message: make_message(id(6)),
                back: None,
            },
        ]
    }

    /// An item is kept with its position and how far it is seen (issue 651), and read back as it
    /// was recorded; a page's filter may name both.
    #[test]
    fn an_item_is_kept_with_its_position_and_how_far_it_is_seen() {
        let context = context_in(ChannelId::new());
        let item = Recorded::new(
            ActorEvent::CompleteMessageGenerated(make_message(id(1))),
            ActorId::System,
            Audience::Everybody,
            &context,
        );
        let kept = KeptItem::of(Position::new(7), item);
        let read: KeptItem = serde_json::from_value(serde_json::to_value(&kept).unwrap()).unwrap();
        assert_eq!(
            (read.seq, read.visibility, read.item.event().said().map(|m| m.id)),
            (Position::new(7), Some(Visibility::Channel), Some(id(1)))
        );
        let at = |filter: Filter<HistoryField>| {
            seen(&Reader::Channel, &[], Some(&filter), &(kept.seq, kept.item.clone()))
                .unwrap()
                .is_some()
        };
        assert!(
            at(Filter::within(HistoryField::Position, 7..8))
                && !at(Filter::within(HistoryField::Position, 0..7)),
            "by its position"
        );
        assert!(
            at(Filter::eq(HistoryField::Visibility, Visibility::Channel)),
            "and how far it is seen"
        );
        // Issue 557: with the thread it happened in - its context's -, none for what happened in
        // the whole channel.
        assert_eq!(read.thread, Some(context.thread_id), "the thread it happened in");
        assert!(
            at(Filter::in_thread(context.thread_id)) && !at(Filter::in_thread(ThreadId::new())),
            "by its thread"
        );
        let revoked = Recorded::new(
            ActorEvent::MessageRevoked { message: id(1), at: Utc::now() },
            ActorId::System,
            Audience::Everybody,
            &context,
        );
        assert_eq!(KeptItem::of(Position::new(8), revoked).thread, None, "of the whole channel");
    }

    /// Issue 417: who took part when is read off the chain - from a
    /// share before the join, or else from the join, up to where the leave
    /// says delivery stopped -, and what went to every participant is given
    /// to whom it was one then; what went to one by name, or what one
    /// sent, regardless.
    #[test]
    fn what_went_to_every_participant_is_given_to_who_was_one_then() {
        use caelumora_domain::user::UserId;
        let context = context_in(ChannelId::new());
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let said = |n: u128, by: ActorId| {
            ActorEvent::CompleteMessageGenerated(Message { sender_id: by, ..make_message(id(n)) })
        };
        let mut history = History::default();
        for (event, sender, audience) in [
            (joined(alice), alice, Audience::Everybody),  // 0
            (said(1, alice), alice, Audience::Everybody), // 1
            (
                ActorEvent::HistoryShared {
                    participant: bob,
                    from: Position::new(1),
                    by: alice,
                    by_name: String::new(),
                },
                ActorId::System,
                Audience::Everybody,
            ), // 2
            (joined(bob), alice, Audience::Everybody),    // 3
            (said(2, bob), bob, Audience::Everybody),     // 4
            (said(3, alice), alice, Audience::Everybody), // 5: hers, after delivery to her stopped
            (
                ActorEvent::ParticipantLeft {
                    participant: alice,
                    name: String::new(),
                    until: Position::new(5),
                    out_of_channel: false,
                },
                alice,
                Audience::Everybody,
            ), // 6
            (said(4, bob), bob, Audience::Everybody),     // 7
            (said(5, bob), bob, Audience::Only(vec![alice])), // 8
        ] {
            assert!(history.enter(Recorded::new(event, sender, audience, &context)));
        }
        let attendance = Attendance::of(history.entries());
        let starts_and_ends = |participant| {
            attendance
                .of_participant(participant)
                .into_iter()
                .map(|at| (at.range.start.get(), at.range.end.get()))
                .collect::<Vec<_>>()
        };
        assert_eq!(starts_and_ends(alice), [(0, 5)], "from her join to where delivery stopped");
        assert_eq!(
            starts_and_ends(bob),
            [(1, u64::MAX)],
            "from what was shared with him, a participant still"
        );
        let seen = |reader: ActorId| -> Vec<u64> {
            let reading = Reader::participant(reader, Takes::Channel);
            let attended = attendance.of_reader(&reading);
            history
                .entries()
                .filter(|node| node.entry.seen_by(node.seq, &reading, &attended))
                .map(|node| node.seq.get())
                .collect()
        };
        assert_eq!(
            seen(alice),
            [0, 1, 3, 4, 5, 6, 8],
            "hers, what went to every participant while she was one, and what went to her by name"
        );
        assert_eq!(
            seen(bob),
            [1, 2, 3, 4, 5, 6, 7, 8],
            "what was shared with him, and since - the last his own"
        );
        assert_eq!(
            Attendance::of(history.entries().chain(history.entries())).of_participant(bob),
            attendance.of_participant(bob),
            "an entry taken in twice changes nothing"
        );
    }
}
