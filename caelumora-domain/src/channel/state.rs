//! What a channel holds while it runs (`ChannelState`): its history and from where it holds it, who
//! took part in it when and where, its threads, and what of it changed since it was stored
//! (`ChannelStateChange`, issue 193).

use super::{Channel, ChannelId, Circle, Delegation, Opening, ThreadId, ThreadState};
use crate::actor::{ActorEvent, ActorId, Envelope};
use crate::chain::{HeldFrom, Position};
use crate::history::{Attendance, History, HistoryFold, Recorded, WINDOW};
use crate::store::state::{AddedNodes, ChainPart, ChainReader, Fold, Part, State, StateKind};
use crate::store::{Journaled, StoreResult};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::iter;

/// What a channel holds while it runs: its history, from where it holds it, who took part in it
/// when and where, and its threads. Its document, what `Journaled` writes, is the small part alone;
/// the history is a chain a store keeps apart (issue 379), written with the state and read on its
/// own (`HistoryStore`), and its attendance is what the store folds of it, loaded with it and
/// folded on in memory as entries are entered (`enter`, issue 659).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelState {
    pub channel_id: ChannelId,
    /// The channel's history, from `history_from` on: as a store loads it; entered by `enter`
    /// alone, so that its attendance follows it.
    #[serde(skip)]
    history: History,
    /// Who took part in the channel when and where (`Attendance`), of the whole history: as a
    /// store loads it - the fold of the history it keeps -, and folded on by `enter`.
    #[serde(skip)]
    attendance: Attendance,
    /// The position from which on the channel keeps its history in memory;
    /// a store loads the history from there.
    pub history_from: Position,
    /// The threads of the channel, its line among them, those closed too (issue 557): what it
    /// builds the open ones from as it starts, and what tells a thread closed from one it never
    /// had. Written by the channel as it records their opening and closing.
    pub threads: BTreeMap<ThreadId, ThreadState>,
}

impl ChannelState {
    /// The name of its history among its parts, as a store keeps it (issue 657).
    pub const HISTORY: &'static str = "history";

    /// The state of a channel that has said nothing yet: its line the one thread open.
    pub fn new(channel_id: ChannelId) -> Self {
        Self {
            channel_id,
            history: History::default(),
            attendance: Attendance::default(),
            history_from: Position::START,
            threads: BTreeMap::from([(ThreadId::line(channel_id), ThreadState::LINE)]),
        }
    }

    /// The channel's history, from `history_from` on.
    pub fn history(&self) -> &History {
        &self.history
    }

    /// Who took part in the channel when and where, of its whole history.
    pub fn attendance(&self) -> &Attendance {
        &self.attendance
    }

    /// Enters `recorded` at the end of the history (`History::enter`) and folds what the history
    /// took into the attendance (`entering`). Whether the history took it.
    pub fn enter(&mut self, recorded: Recorded) -> bool {
        self.entering(|history| history.enter(recorded))
    }

    /// What `enter` enters into the history by, its entries then folded into the attendance, so
    /// that the two never part: the history is entered by nothing else.
    pub(super) fn entering<R>(&mut self, enter: impl FnOnce(&mut History) -> R) -> R {
        let end = self.history.end();
        let entered = enter(&mut self.history);
        for node in self.history.from(end) {
            self.attendance.take(node);
        }
        entered
    }

    /// Who `channel`, its document, keeps as a former participant with a membership still open
    /// here (issue 659): a leave its history missed - of one whose actor was removed and whose task
    /// had not ended as its session stopped, or one let go while its history could not be stored.
    pub fn missed_leaves(&self, channel: &Channel) -> Vec<ActorId> {
        let former = channel.former.iter().map(|former| former.participant.actor_id());
        former.filter(|actor| !self.attendance.memberships(*actor).is_empty()).collect()
    }

    /// Whether the channel holds `thread` open: its line, or a thread opened and not closed.
    pub fn is_open(&self, thread: ThreadId) -> bool {
        self.circle(thread).is_some()
    }

    /// Whether who takes part in `thread` may grow (issue 602), as it was opened - the line's is
    /// open -, if the channel holds it open; `None` if it does not.
    pub fn circle(&self, thread: ThreadId) -> Option<Circle> {
        let held = self.held(thread)?;
        Some(held.opening.as_ref().map_or(Circle::Open, |opening| opening.circle))
    }

    /// What the channel keeps of `thread`, if it holds it open: its line, or a thread opened and
    /// not closed.
    pub fn held(&self, thread: ThreadId) -> Option<&ThreadState> {
        self.threads.get(&thread).filter(|held| !held.closed)
    }

    /// How `thread` was opened (issue 557), if the channel holds it open; `None` for the line,
    /// which nobody opened, and for a thread not open.
    pub fn opening(&self, thread: ThreadId) -> Option<&Opening> {
        self.held(thread)?.opening.as_ref()
    }

    /// Follows what a thread's delegate gave, as `given` records it at `at` (issue 557,
    /// `Delegation::follow`); the thread whose delegation it moved on, if it moved one on.
    pub fn follow_given(&mut self, given: &Envelope, at: Position) -> Option<ThreadId> {
        let (ActorEvent::GivenToRead { recipient, message, back }, ActorId::Delegate(thread)) =
            (&given.event, given.context.sender_id)
        else {
            return None;
        };
        let delegation = self.delegation(thread)?;
        delegation.follow(*recipient, message, back.as_ref(), at).then_some(thread)
    }

    /// Follows a turn ending with its answer deferred, as `ended` records it in its thread (issue
    /// 591, `Delegation::follow_deferred`): the open brief of that thread's delegation deferred, if
    /// the turn was its recipient's; the thread, if it moved its delegation on.
    pub fn follow_deferred(&mut self, ended: &Envelope) -> Option<ThreadId> {
        let ActorEvent::TurnFinished { deferred: true, .. } = ended.event else {
            return None;
        };
        let thread = ended.context.thread_id;
        self.delegation(thread)?.follow_deferred(ended.context.sender_id).then_some(thread)
    }

    /// Follows the channel refusing what a thread's delegate gave in `given` (issue 557,
    /// `Delegation::refused`); the thread whose delegation it moved on, if it moved one on.
    pub fn follow_refused(&mut self, given: &Envelope) -> Option<ThreadId> {
        let (ActorEvent::GivenToRead { recipient, message, back }, ActorId::Delegate(thread)) =
            (&given.event, given.context.sender_id)
        else {
            return None;
        };
        self.delegation(thread)?.refused(*recipient, message, back.as_ref()).then_some(thread)
    }

    /// Follows its sender reading what came of a brief of theirs, as `read` records it (issue 598,
    /// `Delegation::follow_read`); the thread whose delegation it moved on.
    pub fn follow_read(&mut self, read: &Envelope) -> Option<ThreadId> {
        let ActorEvent::MessageGiven { message } = &read.event else {
            return None;
        };
        let reader = read.context.sender_id;
        self.threads.iter_mut().find_map(|(thread, held)| {
            let delegation = held.delegation.as_mut()?;
            delegation.follow_read(reader, message.id).then_some(*thread)
        })
    }

    /// Follows what lets a giver's delegations go, as `happened` records it in its thread, after
    /// what was recorded before (issue 598), in the thread they were opened at: its turn ending
    /// there after it read what came of the last brief, with no brief given since
    /// (`Delegation::follow_turn_end`); its leave of that thread, alone or with the channel - where
    /// nothing comes back to it any more (`Delegation::follow_leave`). A delegation into a thread
    /// that does not own its recipient is never let go: nothing would end it. The threads let go.
    pub fn follow_giver(&mut self, happened: &Envelope) -> Vec<ThreadId> {
        let thread = happened.context.thread_id;
        let owning = self.threads.iter_mut().filter(|(_, held)| held.owns_its_recipient());
        let mut let_go = Vec::new();
        for (id, held) in owning {
            let opened_at = held.opening.as_ref().map(|opening| opening.origin.thread);
            let Some(delegation) = held.delegation.as_mut().filter(|held| !held.is_let_go()) else {
                continue;
            };
            let goes = match &happened.event {
                ActorEvent::TurnFinished { .. } if opened_at == Some(thread) => {
                    delegation.follow_turn_end(happened.context.sender_id)
                }
                ActorEvent::ParticipantLeft { participant, .. } if opened_at == Some(thread) => {
                    delegation.follow_leave(*participant)
                }
                _ => false,
            };
            if goes {
                let_go.push(*id);
            }
        }
        let_go
    }

    /// The threads not closed whose delegation was let go (issue 598): what is still to be ended.
    pub fn delegations_let_go(&self) -> Vec<ThreadId> {
        let let_go =
            |held: &ThreadState| held.delegation.as_ref().is_some_and(Delegation::is_let_go);
        let open = self.threads.iter().filter(|(_, held)| !held.closed && let_go(held));
        open.map(|(thread, _)| *thread).collect()
    }

    /// How many open threads that own an agent (issue 598, `Opening::owned`) lie above `actor`
    /// (issue 597): the one that owns it, the one that owns its opener, and so on - 0 for an actor
    /// no open thread owns.
    pub fn ownership_depth(&self, actor: ActorId) -> usize {
        let owners = iter::successors(self.owner_of(actor), |opening| self.owner_of(opening.by));
        // No chain is longer than the threads: bounded against a cycle, which the kernel never
        // makes - it refuses to own an agent taking part already -, but a corrupt state would.
        owners.take(self.threads.len()).count()
    }

    /// How many agents are owned by open threads whose delegation was not let go (issue 597), in
    /// the tree `actor` belongs to: those whose chain of owning threads leads up to the same first
    /// opener as `actor`'s - the first opener, or `actor` itself where no open thread owns it.
    pub fn owned_in_tree(&self, actor: ActorId) -> usize {
        let root = self.first_opener(actor);
        let let_go =
            |held: &ThreadState| held.delegation.as_ref().is_some_and(Delegation::is_let_go);
        let open = self.threads.values().filter(|held| !held.closed && !let_go(held));
        let openings = open.filter_map(|held| held.opening.as_ref());
        let in_tree = openings.filter(|opening| self.first_opener(opening.by) == root);
        in_tree.map(|opening| opening.owned.len()).sum()
    }

    /// The open thread that owns `actor` (issue 598, `Opening::owned`), if one does: a sub-agent's,
    /// by which it is found (issue 690).
    pub fn owning_thread(&self, actor: ActorId) -> Option<ThreadId> {
        self.owning(actor).map(|(thread, _)| thread)
    }

    /// How the open thread that owns `actor` was opened, if one does.
    fn owner_of(&self, actor: ActorId) -> Option<&Opening> {
        self.owning(actor).map(|(_, opening)| opening)
    }

    /// The open thread that owns `actor`, if one does, and how it was opened.
    fn owning(&self, actor: ActorId) -> Option<(ThreadId, &Opening)> {
        let agent = actor.as_agent_id()?;
        let open = self.threads.iter().filter(|(_, held)| !held.closed);
        let mut openings = open.filter_map(|(id, held)| Some((*id, held.opening.as_ref()?)));
        openings.find(|(_, opening)| opening.owned.contains(&agent))
    }

    /// Whom the chain of open threads owning `actor` begins with: the opener of the topmost, or
    /// `actor` itself where none owns it.
    fn first_opener(&self, actor: ActorId) -> ActorId {
        let chain = iter::successors(Some(actor), |actor| Some(self.owner_of(*actor)?.by));
        // Bounded as in `ownership_depth`.
        chain.take(self.threads.len() + 1).last().unwrap_or(actor)
    }

    /// The delegation of `thread`, if it has one.
    pub fn delegation(&mut self, thread: ThreadId) -> Option<&mut Delegation> {
        self.threads.get_mut(&thread).and_then(|held| held.delegation.as_mut())
    }

    /// Lets go of what its history holds before its window - the last
    /// `WINDOW` entries - once it is stored, and records where the window
    /// begins, to be stored with the next put (issue 379). The channel reads
    /// no further back than that in memory; everything else is the store's.
    pub fn keep_window(&mut self) {
        self.history.keep_from(self.history.end().before(WINDOW));
        self.history_from = self.history.base();
    }
}

/// A change to a [`ChannelState`] since it was last stored (issue 193). The
/// channel's id is what the state is stored under, not a part that changes;
/// its history is a chain a store keeps apart (issue 379).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelStateChange {
    /// From where the history is held, whole.
    HistoryFrom(Position),
    /// The threads, whole (issue 557).
    Threads(BTreeMap<ThreadId, ThreadState>),
}

impl Journaled for ChannelState {
    type Change = ChannelStateChange;

    fn changes(&self) -> Vec<Self::Change> {
        vec![
            ChannelStateChange::HistoryFrom(self.history_from),
            ChannelStateChange::Threads(self.threads.clone()),
        ]
    }

    /// The history is marked stored by the store that wrote it.
    fn mark_stored(&mut self) {}

    fn apply(&mut self, change: Self::Change) -> Result<(), String> {
        match change {
            ChannelStateChange::HistoryFrom(from) => self.history_from = from,
            ChannelStateChange::Threads(threads) => self.threads = threads,
        }
        Ok(())
    }
}

/// Kept by its channel, its history apart, loaded from where the channel holds it (issue 657).
impl State for ChannelState {
    const KIND: StateKind = StateKind::new("channel_state");
    type Key = ChannelId;

    fn parts(&mut self) -> Vec<Part<'_>> {
        let from = self.history_from;
        let held = HeldFrom::new(&mut self.history, from, &HistoryFold);
        vec![Part::chain(Self::HISTORY, HeldHistory { held, attendance: &mut self.attendance })]
    }
}

/// A channel's history as a store writes and loads it (`HeldFrom`), with its attendance taken in
/// from what the store folds of the history as it loads it (issue 659).
struct HeldHistory<'a> {
    held: HeldFrom<'a, Recorded>,
    attendance: &'a mut Attendance,
}

#[async_trait]
impl ChainPart for HeldHistory<'_> {
    fn added(&self) -> Result<Option<AddedNodes>, String> {
        self.held.added()
    }

    fn mark_stored(&mut self) {
        self.held.mark_stored();
    }

    fn fold(&self) -> Option<&dyn Fold> {
        self.held.fold()
    }

    async fn load(&mut self, stored: &dyn ChainReader) -> StoreResult<()> {
        self.held.load(stored).await
    }

    fn take_folded(&mut self, document: Option<Value>) -> Result<(), String> {
        let folded = document.map(serde_json::from_value).transpose();
        *self.attendance = folded.map_err(|e| e.to_string())?.unwrap_or_default();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::testing::context_in;
    use crate::actor::EventContext;
    use crate::message::testing::{id, make_message};
    use crate::message::MessageRole;
    use crate::store::testing::{replayed, stored};

    #[test]
    fn a_channel_keeps_the_last_entries_of_its_history_once_they_are_stored() {
        let channel = ChannelId::new();
        let mut state = ChannelState::new(channel);
        state.extend(&context_in(channel), (1..=250).map(|n| make_message(id(n))).collect());
        state.keep_window();
        assert_eq!(
            (state.history.base().get(), state.history_from.get()),
            (0, 0),
            "nothing goes before it is stored"
        );
        for part in state.parts() {
            let Part::Chain { mut chain, .. } = part else { continue };
            chain.mark_stored();
        }
        state.keep_window();
        assert_eq!(
            (state.history.base().get(), state.history.end().get(), state.history_from.get()),
            (50, 250, 50),
            "the last entries"
        );
    }

    /// Issue 591: a channel follows a turn ending deferred in the thread whose delegation it
    /// answers - not one that ended with its answer, nor one in another thread.
    #[test]
    fn a_channel_follows_a_deferred_answer_in_its_threads_delegation() {
        use super::super::{Brief, BriefStage, Word};
        use crate::agent::AgentId;
        use crate::confidentiality::Classification;
        use crate::message::{Message, MessageId};
        use crate::work::TurnId;
        use std::collections::VecDeque;

        let channel = ChannelId::new();
        let mut state = ChannelState::new(channel);
        let giver = ActorId::Agent(AgentId::new());
        let recipient = ActorId::Agent(AgentId::new());
        let given = Brief {
            message: Message::new(Classification::CHANNEL_DEFAULT),
            calling_message: MessageId::new(),
            stage: BriefStage::Given { at: Position::new(3) },
        };
        let delegation = Delegation {
            giver,
            recipient,
            initiator: giver,
            briefs: VecDeque::from([given]),
            word: Word::NotDue,
            briefed_in: None,
        };
        let thread = ThreadId::new();
        let held = ThreadState { opening: None, closed: false, delegation: Some(delegation) };
        state.threads.insert(thread, held);
        let ended = |deferred, thread_id| {
            let context = EventContext { sender_id: recipient, thread_id, ..context_in(channel) };
            let finished =
                ActorEvent::TurnFinished { turn_id: TurnId::new(), messages: Vec::new(), deferred };
            Envelope::new(context, finished)
        };

        assert_eq!(state.follow_deferred(&ended(false, thread)), None, "with its answer");
        assert_eq!(state.follow_deferred(&ended(true, ThreadId::line(channel))), None, "elsewhere");
        assert_eq!(state.follow_deferred(&ended(true, thread)), Some(thread), "deferred");
        let stage = state.delegation(thread).map(|held| held.briefs[0].stage);
        assert_eq!(stage, Some(BriefStage::Deferred { at: Position::new(3), told: false }));
    }

    /// Issue 598: a channel follows a giver reading what came back, and lets go the delegations
    /// into threads that own their recipient as the giver's turn ends where they were opened, or as
    /// it leaves the thread there; one into a thread that does not own its recipient stays, and so
    /// does one whose giver's turn ends in another thread, or is given up.
    #[test]
    fn a_channel_lets_go_what_its_giver_left_without_a_word() {
        use super::super::{
            Brief, BriefStage, Circle, GivenBack, Opening, Outcome, ThreadOrigin, Word,
        };
        use crate::agent::AgentId;
        use crate::confidentiality::Classification;
        use crate::message::{Message, MessageId};
        use crate::turn::GivenUpReason;
        use crate::work::TurnId;
        use std::collections::VecDeque;

        let channel = ChannelId::new();
        let line = ThreadId::line(channel);
        let mut state = ChannelState::new(channel);
        let giver = ActorId::Agent(AgentId::new());
        let at = Position::new;
        let mut answers = Vec::new();
        let mut threads = Vec::new();
        for owns in [true, false] {
            let recipient = AgentId::new();
            let answer = Message {
                sender_id: ActorId::Agent(recipient),
                content: None,
                role: MessageRole::Assistant,
                ..make_message(MessageId::new())
            };
            let brief = Brief {
                message: Message::new(Classification::CHANNEL_DEFAULT),
                calling_message: MessageId::new(),
                stage: BriefStage::Waiting,
            };
            let back =
                GivenBack { calling_message: brief.calling_message, outcome: Outcome::Answered };
            let mut delegation = Delegation {
                giver,
                recipient: ActorId::Agent(recipient),
                initiator: giver,
                briefs: VecDeque::from([brief]),
                word: Word::NotDue,
                briefed_in: None,
            };
            delegation.follow(giver, &answer, Some(&back), at(2));
            let origin = ThreadOrigin { thread: line, message: MessageId::new() };
            let owned = if owns { vec![recipient] } else { Vec::new() };
            let opening = Opening { origin, by: giver, circle: Circle::Closed, owned };
            let thread = ThreadId::new();
            let held =
                ThreadState { opening: Some(opening), closed: false, delegation: Some(delegation) };
            state.threads.insert(thread, held);
            answers.push(answer);
            threads.push(thread);
        }
        for answer in &answers {
            let given = ActorEvent::MessageGiven { message: answer.clone() };
            let read =
                Envelope::new(EventContext { sender_id: giver, ..EventContext::default() }, given);
            assert!(state.follow_read(&read).is_some(), "read by its giver");
        }
        let by_giver = |thread_id, event| {
            let context = EventContext {
                sender_id: giver,
                sender_name: "giver".to_string(),
                thread_id,
                ..context_in(channel)
            };
            Envelope::new(context, event)
        };
        let finished = ActorEvent::TurnFinished {
            turn_id: TurnId::new(),
            messages: Vec::new(),
            deferred: false,
        };

        let ended_elsewhere = by_giver(ThreadId::new(), finished.clone());
        assert!(state.follow_giver(&ended_elsewhere).is_empty(), "elsewhere");
        let reason = GivenUpReason::Retried;
        let given_up = ActorEvent::TurnGivenUp { turn_id: TurnId::new(), reason };
        assert!(state.follow_giver(&by_giver(line, given_up)).is_empty(), "given up: its word due");
        assert_eq!(state.follow_giver(&by_giver(line, finished)), [threads[0]], "the owning one");
        assert_eq!(state.delegations_let_go(), [threads[0]], "to be ended");
        let other = state.delegation(threads[1]).expect("delegated");
        assert!(!other.is_let_go(), "one not owning its recipient stays");

        let left = |out_of_channel| ActorEvent::ParticipantLeft {
            participant: giver,
            name: "giver".to_string(),
            until: at(6),
            out_of_channel,
        };
        if let Some(held) = state.threads.get_mut(&threads[0]) {
            held.delegation.as_mut().expect("delegated").word = Word::NotDue;
        }
        let elsewhere = ThreadId::new();
        let left_elsewhere = by_giver(elsewhere, left(true));
        assert!(state.follow_giver(&left_elsewhere).is_empty(), "another thread left");
        assert_eq!(
            state.follow_giver(&by_giver(line, left(false))),
            [threads[0]],
            "where it was opened"
        );
    }

    /// Issue 597: an agent owned by an open thread lies as deep as the chain of owning threads
    /// above it, and counts in the tree of the chain's first opener - unless its thread was closed
    /// or its delegation let go; another first opener's tree is another.
    #[test]
    fn a_channel_counts_the_agents_owned_in_a_tree_and_how_deep_they_lie() {
        use super::super::{Circle, Opening, ThreadOrigin, Word};
        use crate::agent::AgentId;
        use crate::message::MessageId;
        use std::collections::VecDeque;

        let channel = ChannelId::new();
        let line = ThreadId::line(channel);
        let mut state = ChannelState::new(channel);
        let agent = || ActorId::Agent(AgentId::new());
        let mut own = |by: ActorId| {
            let owned = AgentId::new();
            let origin = ThreadOrigin { thread: line, message: MessageId::new() };
            let opening = Opening { origin, by, circle: Circle::Closed, owned: vec![owned] };
            let thread = ThreadId::new();
            let held = ThreadState { opening: Some(opening), closed: false, delegation: None };
            state.threads.insert(thread, held);
            (thread, ActorId::Agent(owned))
        };
        let (lead, other) = (agent(), agent());
        let (_, first) = own(lead);
        let (deeper_thread, deeper) = own(first);
        let (let_go_thread, _) = own(lead);
        let (_, others) = own(other);
        let delegation = Delegation {
            giver: lead,
            recipient: lead,
            initiator: lead,
            briefs: VecDeque::new(),
            word: Word::LetGo,
            briefed_in: None,
        };
        state.threads.get_mut(&let_go_thread).expect("opened").delegation = Some(delegation);

        let depths = [lead, first, deeper, others].map(|actor| state.ownership_depth(actor));
        assert_eq!(depths, [0, 1, 2, 1], "as deep as the owning threads above");
        let counts = [lead, first, deeper, other].map(|actor| state.owned_in_tree(actor));
        assert_eq!(counts, [2, 2, 2, 1], "per tree, the one let go not counted");

        state.threads.get_mut(&deeper_thread).expect("opened").closed = true;
        assert_eq!(state.owned_in_tree(lead), 1, "a closed thread owns nobody");
        assert_eq!(state.ownership_depth(deeper), 0, "nor lies anyone below it");
    }

    /// Issue 557: a channel's line is open from its start.
    #[test]
    fn a_new_channel_has_its_line_open() {
        let channel = ChannelId::new();
        let state = ChannelState::new(channel);
        let line = ThreadId::line(channel);
        assert_eq!(state.threads.keys().collect::<Vec<_>>(), [&line], "its line, alone");
        assert!(
            matches!(
                state.threads[&line],
                ThreadState { opening: None, closed: false, delegation: None }
            ),
            "open, hanging nowhere"
        );
    }

    #[test]
    fn a_channels_state_journals_its_small_part_and_leaves_its_history_to_the_store() {
        let channel = ChannelId::new();
        let mut state = ChannelState::new(channel);
        state.extend(&context_in(channel), vec![make_message(id(1))]);
        let mut copy = stored(&mut state);
        assert!(copy.history().is_empty(), "the history is not in the document");
        assert!(
            state.history().changes().is_some(),
            "and is marked stored by the store that writes it"
        );

        state.history_from = Position::new(1);
        state.threads.insert(ThreadId::new(), ThreadState::LINE);
        assert_eq!(state.changes().len(), 2, "the small part, whole");
        replayed(&state, &mut copy);
        assert_eq!((copy.channel_id, copy.history_from.get()), (state.channel_id, 1));
        let held = |state: &ChannelState| {
            let threads = state.threads.iter();
            threads.map(|(id, held)| (*id, held.opening.clone(), held.closed)).collect::<Vec<_>>()
        };
        assert_eq!(held(&copy), held(&state), "its threads with it");
    }
}
