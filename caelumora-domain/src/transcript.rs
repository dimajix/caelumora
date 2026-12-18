//! An agent's transcript (issue 50): the tree of messages its context is
//! built from, a branch for every thread (issue 602), their modifications
//! and revocations (issue 234) and how each of its turns ended (issues 145,
//! 258), where a compaction's part of a branch ends (issue 387) and who
//! joined or left its channel (issue 408), as
//! what happened (issue 197).

use crate::actor::{ActorEvent, ActorId, Envelope};
use crate::chain::{path_to, Node, Position};
use crate::channel::{ThreadId, ThreadOrigin};
use crate::confidentiality::Classification;
use crate::context::KnowledgeSource;
use crate::digest;
use crate::digest::Digest;
use crate::message::{Message, MessageId};
use crate::store::state::{nodes_as, read_as, written, AddedNodes, ChainPart, ChainReader};
use crate::store::{StoreError, StoreResult};
use crate::turn::GivenUpReason;
use crate::work::TurnId;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// What happened in a `Transcript`; its node carries the digest of the
/// transcript up to and including it (issue 06).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranscriptEntry {
    /// A message the model was given, or produced.
    Message(Message),
    /// A message the agent was given to read (issue 16) - not said by it, not heard from another -,
    /// and what it is: knowledge - a skill loaded for it (issue 22), say -, the part of a prompt
    /// component given where it changed (issue 537), or a brief delegated to it (issue 619); the
    /// summary of a compaction is none of them (issue 389). Given to the model as what it was given
    /// to read, whoever gave it (`ModelProfile::given_to_read`, issue 539), a brief framed as one;
    /// `source` says what it was given, so that what the agent knows can be told from the
    /// transcript - a compaction gives a skill again, and keeps a part and the brief under way
    /// (issue 622). `source` is not covered by the digest, though it chooses the framing of a
    /// brief: no other entry holds a message of its id, so the message stands for the entry.
    Given { message: Message, source: Option<GivenSource> },
    /// The message `message.id`, before it on the path, is given as
    /// `message` from here on (issue 234, `Message::modify`).
    Modified { message: Message },
    /// The message `message`, before it on the path, was taken back at `at`
    /// (issue 234, `Message::revoke`), and is no longer given.
    Revoked { message: MessageId, at: DateTime<Utc> },
    /// The message `message`, before it on the path, is classified
    /// `classification` from here on (issues 133, 239,
    /// `Message::reclassify`).
    Reclassified { message: MessageId, classification: Classification },
    /// The turn `turn_id` ended at `at` and was taken over (issue 258):
    /// its messages are those before it that carry its id.
    TurnFinished { turn_id: TurnId, at: DateTime<Utc> },
    /// The turn `turn_id` was given up at `at`, for `reason` (issues 145,
    /// 258): its messages, before it, stay where they are - what it said
    /// is not unsaid.
    TurnGivenUp { turn_id: TurnId, reason: GivenUpReason, at: DateTime<Utc> },
    /// The context was compacted at `at` (issues 16, 387): what comes
    /// before it on its branch - the replacement and the entries kept - was
    /// written by the compaction, what comes after was added where it
    /// stands. A message before it carries the measure of a call made on
    /// another branch (`CallMeasures::prompt_tokens`). Gives the model nothing.
    Compacted { at: DateTime<Utc> },
    /// `participant` joined the channel, as the channel's history records
    /// it (`ActorEvent::ParticipantJoined`, issue 408), noted by the agent
    /// where it was told of it. No message: the model is told of it in the
    /// words its `ContextResolver` gives it.
    ParticipantJoined {
        participant: ActorId,
        name: String,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
    /// `participant` left the channel, as `ParticipantJoined` says.
    ParticipantLeft {
        participant: ActorId,
        name: String,
        by: ActorId,
        by_name: String,
        at: DateTime<Utc>,
    },
}

/// What a message given to an agent is (`TranscriptEntry::Given`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GivenSource {
    /// Knowledge: a skill loaded, a file read (issue 323).
    Knowledge(KnowledgeSource),
    /// The part of the prompt component `0`, by its id, given where its text
    /// changed (issue 537, `AgentChannel::give_parts`).
    Part(String),
    /// A brief delegated to the agent in its thread (issues 557, 619,
    /// `AgentChannel::given_brief`): framed as one, telling it what goes
    /// back of its work; kept as it stands by a compaction while it is under
    /// way (`brief_under_way`, issue 622).
    Brief,
}

/// An agent's transcript (issue 50): what its model is given of its
/// channel - its own messages in full, with tool calls and internal steps,
/// and what others said as it received them - and how each of its turns
/// ended - the turn under way's messages too, as they are said (issue 260).
/// The context of a model call adds the prompt parts to it; the history is
/// the channel's public record, which the transcript is not.
///
/// A tree of entries with a head for every thread the agent takes part in
/// (issues 557, 602): the branch of a thread is the path from its root up to
/// its head, what the agent's model is given in that thread. Every entry's
/// digest covers it and the digest before it, so one digest names a branch
/// up to that point by content (see `crate::chain`). Nothing is ever
/// removed from it - also not what no head reaches any more, a branch a
/// compaction left -, so every digest it had names a path, which a store
/// holds (`prefix`). Every entry has its position, given by the transcript
/// alone, the order entries were added in across every branch.
///
/// In memory it holds what its heads reach, and what it added since it was
/// last stored (`keep_window`, issue 380); its store holds all of it.
#[derive(Debug, Clone, Default)]
pub struct Transcript {
    /// Every entry it holds, by its position.
    nodes: BTreeMap<Position, Node<TranscriptEntry>>,
    /// Where each entry it holds is, by its digest.
    index: HashMap<Digest, Position>,
    /// The branch of every thread with an entry: the positions from its
    /// root up to its head.
    branches: BTreeMap<ThreadId, Vec<Position>>,
    /// The position the next entry is given.
    end: Position,
    /// The entries added since it was last stored, in the order added.
    pending: Vec<Position>,
    /// The heads as they were last stored.
    stored_heads: BTreeMap<ThreadId, Position>,
}

/// A transcript as it is stored, and what it tells a store since it was
/// last stored: the entries added, on whichever branch, and the head of
/// every thread with an entry, by its position.
#[derive(Debug, Clone)]
pub struct StoredTranscript {
    pub entries: Vec<Node<TranscriptEntry>>,
    pub heads: BTreeMap<ThreadId, Position>,
}

/// The entries of `path` - a path of a transcript from its root, as
/// `entries` or `prefix` give it - each with the message it holds as it
/// stands at the end of the path, `None` if it holds none: what a model
/// given the path is given, and where. Every modification and revocation
/// on the path applies to the message it names, which comes before it, so
/// the path is gone through twice: once for them, then for the messages. A
/// message taken back
/// holds none any more; its entry stays, and a prompt part placed after it
/// stays where it was. The one rule every reader of a transcript's messages
/// reads them by (issue 234).
pub fn as_they_stand<'a, P>(
    path: P,
) -> impl Iterator<Item = (&'a Node<TranscriptEntry>, Option<Message>)>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    let path = path.into_iter();
    let mut changes: HashMap<MessageId, Vec<&'a TranscriptEntry>> = HashMap::new();
    for node in path.clone() {
        if let Some(id) = node.entry.changed() {
            changes.entry(id).or_default().push(&node.entry);
        }
    }
    path.map(move |node| {
        let message = node.entry.message().and_then(|message| {
            let mut message = message.clone();
            for change in changes.get(&message.id).into_iter().flatten() {
                change.apply_to(&mut message);
            }
            message.revoked.is_none().then_some(message)
        });
        (node, message)
    })
}

/// The entries of `path` - a path of a transcript from its root - that hold a message as a model
/// given the path is given it whole, each with that message as it stands: without one taken back,
/// or of a turn given up as `Lowered` (`TranscriptEntry::lowered_turn`), of which a model is given
/// only which tools it called (issues 141, 258). What a model has before it of the transcript.
pub fn as_seen_whole<'a, P>(path: P) -> Vec<(&'a Node<TranscriptEntry>, Message)>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    let path = path.into_iter();
    let lowered: HashSet<TurnId> =
        path.clone().filter_map(|node| node.entry.lowered_turn()).map(|(turn, _)| turn).collect();
    as_they_stand(path)
        .filter_map(|(node, message)| {
            let message = message?;
            let hidden = message.turn_id.is_some_and(|turn| lowered.contains(&turn));
            (!hidden).then_some((node, message))
        })
        .collect()
}

/// What the agent knows on `path` as a model given the path sees it whole (`as_seen_whole`, issue
/// 538): each entry that holds a message, with the knowledge it holds - what it gives, if it is
/// given (`TranscriptEntry::knowledge`), and what its tools read or wrote
/// (`ToolCallResult::knowledge`, `knowledge_of`). What a compaction gives again.
pub fn knowledge_as_seen_whole<'a, P>(
    path: P,
) -> Vec<(&'a Node<TranscriptEntry>, Vec<KnowledgeSource>)>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    as_seen_whole(path)
        .into_iter()
        .map(|(node, message)| (node, knowledge_of(node, &message).cloned().collect()))
        .collect()
}

/// The knowledge the entry `node` holds, its message standing as `message`: what it gives, if it
/// is given (`TranscriptEntry::knowledge`), and what its tools read or wrote
/// (`ToolCallResult::knowledge`, issue 538).
pub fn knowledge_of<'a>(
    node: &'a Node<TranscriptEntry>,
    message: &'a Message,
) -> impl Iterator<Item = &'a KnowledgeSource> {
    let read = message.tool_results.iter().flat_map(|r| &r.knowledge);
    node.entry.knowledge().into_iter().chain(read.map(|k| &k.source))
}

/// What is given on `path` as a model given the path is given it (issues 389, 537): each entry
/// `TranscriptEntry::Given` of what it sees whole (`as_seen_whole`). What stands given, for a turn
/// to give only what does not (`AgentChannel::given`, `AgentChannel::give_parts`).
pub(crate) fn given_as_they_stand<'a, P>(path: P) -> Vec<(&'a Node<TranscriptEntry>, Message)>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    as_seen_whole(path)
        .into_iter()
        .filter(|(node, _)| matches!(node.entry, TranscriptEntry::Given { .. }))
        .collect()
}

/// The parts of prompt components on `path` that stand given (`given_as_they_stand`), each entry
/// (`TranscriptEntry::part_of`) with its message as it stands (issue 537): what stands of the
/// components' parts, for a turn to give where they changed (`AgentChannel::give_parts`) and
/// a compaction to carry over (`carried_over`).
pub fn parts_as_given<'a, P>(path: P) -> Vec<(&'a Node<TranscriptEntry>, Message)>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    given_as_they_stand(path)
        .into_iter()
        .filter(|(node, _)| node.entry.part_of().is_some())
        .collect()
}

/// The brief under way on `path` - a path of a transcript from its root - (issue 622): the last
/// brief given on it (`GivenSource::Brief`), if no turn ended after it and it stands given
/// (`given_as_they_stand`). The delegate takes the first turn that ends after a brief as the one
/// answering it; a brief answered is history. A person's call ends it too, though the delegate
/// takes it for no answer, since its turn records its end as every turn does: it comes between a
/// brief and the turn answering it only if a person invokes an operation of the agent there before
/// that turn begins, and the request to answer follows the brief at once.
pub(crate) fn brief_under_way<'a, P>(path: P) -> Option<&'a Node<TranscriptEntry>>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    let path = path.into_iter();
    let last = path.clone().fold(None, |last, node| match &node.entry {
        TranscriptEntry::Given { source: Some(GivenSource::Brief), .. } => Some(node.digest),
        entry if entry.ended_turn().is_some() => None,
        _ => last,
    })?;
    given_as_they_stand(path).into_iter().map(|(node, _)| node).find(|node| node.digest == last)
}

/// The entries of `path` - a path of a transcript from its root - that a compaction carries over
/// rather than replacing them: the parts of prompt components that stand on it (`parts_as_given`,
/// issue 537), and the brief under way (`brief_under_way`, issue 622). Copied after the
/// replacement (`Transcript::compact`), they stay as they are, and so count as kept wherever the
/// path is cut; what is handed a model to write the replacement leaves them out
/// (`ContextResolver::conversation_until`).
pub(crate) fn carried_over<'a, P>(path: P) -> HashSet<Digest>
where
    P: IntoIterator<Item = &'a Node<TranscriptEntry>>,
    P::IntoIter: Clone,
{
    let path = path.into_iter();
    let parts = parts_as_given(path.clone()).into_iter().map(|(node, _)| node);
    parts.chain(brief_under_way(path)).map(|node| node.digest).collect()
}

/// The message `id` as `nodes` - a transcript's, in the order they were
/// added: of every branch, or of one path - hold it: as it was first
/// recorded, with every change of it since, in the order they were, and
/// nothing else cloned. `None` if they do not hold it. On every branch,
/// what a receiver given a branch holding it knows of it (issue 236), read
/// by a store, which holds every branch (`TranscriptStore::message`, issue
/// 380); on a branch, what a change of it is checked against
/// (`Transcript::modify`).
pub fn known<'a>(
    mut nodes: impl Iterator<Item = &'a Node<TranscriptEntry>>,
    id: MessageId,
) -> Option<Message> {
    let mut message =
        nodes.by_ref().find_map(|node| node.entry.message().filter(|m| m.id == id)).cloned()?;
    nodes
        .filter(|node| node.entry.changed() == Some(id))
        .for_each(|node| node.entry.apply_to(&mut message));
    Some(message)
}

impl Transcript {
    /// The digest of the branch of `thread`, `None` while it is empty.
    pub fn digest(&self, thread: ThreadId) -> Option<Digest> {
        self.last(thread).map(|node| node.digest)
    }

    /// The entries of the branch of `thread`, from its root up to its head.
    pub fn entries(
        &self,
        thread: ThreadId,
    ) -> impl DoubleEndedIterator<Item = &Node<TranscriptEntry>> + ExactSizeIterator + Clone {
        self.branch(thread).iter().map(|at| &self.nodes[at])
    }

    /// The last entry of the branch of `thread`, its head.
    pub fn last(&self, thread: ThreadId) -> Option<&Node<TranscriptEntry>> {
        self.branch(thread).last().map(|at| &self.nodes[at])
    }

    /// The messages of the branch of `thread` as they stand: what the model
    /// is given in that thread.
    pub fn messages(&self, thread: ThreadId) -> Vec<Message> {
        as_they_stand(self.entries(thread)).filter_map(|(_, message)| message).collect()
    }

    /// The entries of the branch of `thread` a compaction carries over rather than replacing them
    /// (`carried_over`).
    pub fn carried_over(&self, thread: ThreadId) -> HashSet<Digest> {
        carried_over(self.entries(thread))
    }

    /// The entries of the path `digest` names: from the root up to and
    /// including the entry with that digest, on whichever branch it is, or
    /// `None` if it does not hold the whole path - as for an entry no head
    /// reaches any more, once it let go of it.
    pub fn prefix(&self, digest: &Digest) -> Option<Vec<&Node<TranscriptEntry>>> {
        let mut path = vec![&self.nodes[self.index.get(digest)?]];
        while let Some(parent) = path.last().and_then(|node| node.parent) {
            path.push(&self.nodes[self.index.get(&parent)?]);
        }
        path.reverse();
        Some(path)
    }

    /// Appends `msg` to the branch of `thread`, and returns the digest of
    /// the branch before it.
    pub fn push(&mut self, thread: ThreadId, msg: Message) -> Option<Digest> {
        self.record(thread, TranscriptEntry::Message(msg))
    }

    /// Appends `msgs` to the branch of `thread`, one after the other.
    pub fn extend(&mut self, thread: ThreadId, msgs: Vec<Message>) {
        for msg in msgs {
            self.push(thread, msg);
        }
    }

    /// Appends `msg` to the branch of `thread`, given to read - as `source`,
    /// if it is knowledge or a part (issues 16, 389, 537) -, and returns the
    /// digest of the branch before it.
    pub fn give(
        &mut self,
        thread: ThreadId,
        msg: Message,
        source: Option<GivenSource>,
    ) -> Option<Digest> {
        self.record(thread, TranscriptEntry::Given { message: msg, source })
    }

    /// Records `entry` on the branch of `thread`, what happened that is no
    /// change of a message (`TranscriptEntry::changed`): a message said or
    /// given - as `push` and `give` record one -, how a turn ended (issue
    /// 258), after its messages, where a compaction's part of a branch ends
    /// (issue 387), after what it wrote; a copy of any of them on a branch
    /// of its own (issue 16). A change is recorded by its own method -
    /// `modify`, `revoke`, `reclassify` -, which says whether it applies.
    /// Returns the digest of the branch before it.
    pub fn record(&mut self, thread: ThreadId, entry: TranscriptEntry) -> Option<Digest> {
        debug_assert!(entry.changed().is_none(), "a change is recorded by its own method");
        self.append(thread, entry)
    }

    /// Appends `entry`, whatever it is, with its digest, to the branch of
    /// `thread`, and returns the digest of the branch before it. An entry
    /// with the digest of one it holds is that entry - the same predecessor
    /// and the same content - and is not added twice: the head moves to it.
    fn append(&mut self, thread: ThreadId, entry: TranscriptEntry) -> Option<Digest> {
        let previous = self.digest(thread);
        let digest = digest::transcript_chain(previous.as_ref(), &entry);
        let at = match self.index.get(&digest) {
            Some(&at) => at,
            None => {
                let at = self.end;
                self.nodes.insert(at, Node::new(at, digest, previous, entry));
                self.index.insert(digest, at);
                self.pending.push(at);
                self.end = at.next();
                at
            }
        };
        self.branches.entry(thread).or_default().push(at);
        previous
    }

    /// The threads it holds a branch of.
    pub fn threads(&self) -> impl Iterator<Item = ThreadId> + '_ {
        self.branches.keys().copied()
    }

    /// Begins the branch of `thread` as the branch of the thread it hangs at stood at its message,
    /// `origin` (issue 602): forked, up to and including the last entry of that message, for a
    /// thread the agent is taken into - however far that branch went on since. A branch that does
    /// not hold the message is forked whole: the agent has not taken it in yet, and so nothing
    /// after it either - or never heard it, or a compaction replaced it, where what came after it
    /// is forked with it. Nothing if that thread has no branch: the branch of `thread` begins at
    /// the root with its first entry.
    pub fn fork(&mut self, thread: ThreadId, origin: ThreadOrigin) {
        let Some(branch) = self.branches.get(&origin.thread) else { return };
        let holds =
            |at: &Position| self.nodes[at].entry.message().map(|m| m.id) == Some(origin.message);
        let end = branch.iter().rposition(holds).map_or(branch.len(), |at| at + 1);
        let forked = branch[..end].to_vec();
        self.branches.insert(thread, forked);
    }

    /// Begins the branch of `thread` anew, and returns the digest of what it
    /// held: for a receiver that keeps what it was given - a remote agent -
    /// once the branch was given to it (issue 205), and for a thread the
    /// agent no longer takes part in (issue 602). What it held stays, which
    /// the digest names, and what comes after is a branch of its own.
    pub fn start_anew(&mut self, thread: ThreadId) -> Option<Digest> {
        let given = self.digest(thread);
        self.branches.remove(&thread);
        given
    }

    /// Begins the branch of `thread` anew as a compaction does (issue 16): a branch of its own from
    /// the root. On it come `replacement` - what stands for the older entries -, given to read,
    /// each as its source if it is knowledge (issue 389); then what it carries over that stands
    /// before the entries kept - the parts of prompt components and the brief under way
    /// (`carried_over`, issues 537, 622) -; then the entries of the branch from `keep_from` on -
    /// `None`: none - as they stand; and last where the compaction's part of the branch ends
    /// (`TranscriptEntry::Compacted`, issue 387).
    ///
    /// Nothing is removed: the old branch stays, and every digest it had
    /// names what it did. Of the entries kept, a message is copied as it
    /// stands - a change of it is in it, one taken back is left out - and a
    /// turn's end as it is, an earlier compaction's end not at all
    /// (`TranscriptEntry::copy_standing`); every copy gets a digest of its
    /// own, since what comes before it is another.
    ///
    /// Returns where each entry of the old branch stands on the new one: one carried over at its
    /// copy, another entry replaced at the end of the replacement - `None` without one -, one kept
    /// at its copy, or at the copy before it if it has none - a change of a message, which is in
    /// its copy. `None`, and nothing changes, if the branch is empty, if `keep_from` is not on it,
    /// or if the new branch would be empty.
    pub fn compact(
        &mut self,
        thread: ThreadId,
        replacement: Vec<(Message, Option<GivenSource>)>,
        keep_from: Option<Digest>,
    ) -> Option<HashMap<Digest, Option<Digest>>> {
        let path: Vec<_> = self.entries(thread).collect();
        if path.is_empty() {
            return None;
        }
        let start = match keep_from {
            None => path.len(),
            Some(first) => path.iter().position(|node| node.digest == first)?,
        };
        // Each entry with its copy as it stands on the whole path - a part
        // replaced may be taken back after it -, `None` if none is made.
        let mut copies: Vec<(Digest, Option<TranscriptEntry>)> =
            as_they_stand(path.iter().copied())
                .map(|(node, standing)| (node.digest, node.entry.copy_standing(standing)))
                .collect();
        let kept = copies.split_off(start);
        let carried_over = self.carried_over(thread);
        let (carried, replaced): (Vec<_>, Vec<_>) =
            copies.into_iter().partition(|(old, _)| carried_over.contains(old));
        if replacement.is_empty()
            && carried.is_empty()
            && kept.iter().all(|(_, copy)| copy.is_none())
        {
            return None;
        }
        self.start_anew(thread);
        for (message, source) in replacement {
            self.give(thread, message, source);
        }
        let replacement_end = self.digest(thread);
        let mut moved: HashMap<Digest, Option<Digest>> =
            replaced.into_iter().map(|(old, _)| (old, replacement_end)).collect();
        for (old, copy) in carried.into_iter().chain(kept) {
            if let Some(copy) = copy {
                self.record(thread, copy);
            }
            moved.insert(old, self.digest(thread));
        }
        self.record(thread, TranscriptEntry::Compacted { at: Utc::now() });
        Some(moved)
    }

    /// The threads whose branch takes `change` - a modification, a taking back or a
    /// reclassification of a message (`TranscriptEntry::changed`): it holds the message as it
    /// stands and, for a modification, it can be modified so (`Message::modify`). None for an
    /// entry that changes no message.
    pub fn holding(&self, change: &TranscriptEntry) -> Vec<ThreadId> {
        match change {
            TranscriptEntry::Modified { message: modified } => {
                self.threads_where(modified.id, |mut message| message.modify(modified))
            }
            TranscriptEntry::Revoked { message, .. }
            | TranscriptEntry::Reclassified { message, .. } => {
                self.threads_where(*message, |_| true)
            }
            _ => Vec::new(),
        }
    }

    /// Records `change` - a modification, a taking back or a reclassification of a message that
    /// the branch of `thread` takes (`holding`) - on that branch alone (issue 602): what a change
    /// of the whole channel is recorded on once the branch's turn has its step's results.
    pub fn record_change(&mut self, thread: ThreadId, change: TranscriptEntry) {
        debug_assert!(change.changed().is_some(), "a change of a message");
        self.append(thread, change);
    }

    /// Whether `modify` takes `modified`: a change of a message a branch
    /// holds as it stands that it can be modified to.
    pub fn takes(&self, modified: &Message) -> bool {
        !self.threads_where(modified.id, |mut message| message.modify(modified)).is_empty()
    }

    /// The threads whose branch holds the message `id` as it stands - not
    /// taken back - and for whom `fits` holds of it.
    fn threads_where(&self, id: MessageId, fits: impl Fn(Message) -> bool) -> Vec<ThreadId> {
        self.branches
            .keys()
            .copied()
            .filter(|&thread| {
                known(self.entries(thread), id)
                    .filter(|message| message.revoked.is_none())
                    .is_some_and(&fits)
            })
            .collect()
    }

    /// The position the next entry is given, on whichever branch.
    pub fn end(&self) -> Position {
        self.end
    }

    /// The entries added since it was last stored (`mark_stored`) - those
    /// no head reaches any more among them: every position given reaches
    /// the store - and the head of every thread; `None` if nothing changed.
    pub fn changes(&self) -> Option<StoredTranscript> {
        let heads = self.heads();
        if self.pending.is_empty() && heads == self.stored_heads {
            return None;
        }
        let entries = self.pending.iter().map(|at| self.nodes[at].clone()).collect();
        Some(StoredTranscript { entries, heads })
    }

    /// Forgets the changes: they are stored.
    pub fn mark_stored(&mut self) {
        self.pending.clear();
        self.stored_heads = self.heads();
    }

    /// Lets go of the entries no head reaches, of those stored alone (issue
    /// 380): what lies on a branch a compaction left, or before an external
    /// agent's call, is read from the store.
    pub fn keep_window(&mut self) {
        let kept: HashSet<Position> =
            self.branches.values().flatten().chain(&self.pending).copied().collect();
        self.nodes.retain(|at, _| kept.contains(at));
        self.index.retain(|_, at| kept.contains(at));
    }

    /// The transcript as a store loaded it: the branch of every thread, from
    /// its root up to its head, and `end`, the position after the last entry
    /// stored; with nothing to store.
    ///
    /// # Errors
    /// If a branch is no path from a root, an entry lies at or past `end`,
    /// or two entries lie at one position.
    pub fn loaded(
        end: Position,
        branches: BTreeMap<ThreadId, Vec<Node<TranscriptEntry>>>,
    ) -> Result<Self, String> {
        let mut transcript = Self { end, ..Self::default() };
        for (thread, path) in branches {
            let mut previous = None;
            let mut positions = Vec::with_capacity(path.len());
            for node in path {
                if node.parent != previous {
                    return Err(format!(
                        "the branch of thread {thread} does not go on at entry {}",
                        node.digest
                    ));
                }
                if node.seq >= end {
                    return Err(format!("entry {} lies past the end, {end}", node.digest));
                }
                previous = Some(node.digest);
                positions.push(node.seq);
                match transcript.nodes.get(&node.seq) {
                    Some(held) if held.digest != node.digest => {
                        return Err(format!("two entries at position {}", node.seq));
                    }
                    Some(_) => {}
                    None => {
                        transcript.index.entry(node.digest).or_insert(node.seq);
                        transcript.nodes.insert(node.seq, node);
                    }
                }
            }
            if !positions.is_empty() {
                transcript.branches.insert(thread, positions);
            }
        }
        transcript.stored_heads = transcript.heads();
        Ok(transcript)
    }

    /// The head of every thread with an entry, by its position.
    fn heads(&self) -> BTreeMap<ThreadId, Position> {
        self.branches
            .iter()
            .filter_map(|(&thread, branch)| branch.last().map(|&at| (thread, at)))
            .collect()
    }

    /// The positions of the branch of `thread`, empty if it has none.
    fn branch(&self, thread: ThreadId) -> &[Position] {
        self.branches.get(&thread).map_or(&[], Vec::as_slice)
    }
}

impl TranscriptEntry {
    /// What the transcript records of `announced` that the agent is told of rather than hears
    /// (issue 408): who joined or left, by whose act - the envelope's sender, called by the name
    /// it was sent in -, when it was sent. `None` for any other event.
    pub fn of_announced(announced: &Envelope) -> Option<Self> {
        let by = announced.context.sender_id;
        let by_name = announced.context.sender_name.clone();
        let at = announced.timestamp;
        match &announced.event {
            ActorEvent::ParticipantJoined { participant, name, .. } => {
                Some(TranscriptEntry::ParticipantJoined {
                    participant: *participant,
                    name: name.clone(),
                    by,
                    by_name,
                    at,
                })
            }
            ActorEvent::ParticipantLeft { participant, name, .. } => {
                Some(TranscriptEntry::ParticipantLeft {
                    participant: *participant,
                    name: name.clone(),
                    by,
                    by_name,
                    at,
                })
            }
            _ => None,
        }
    }

    /// The message, if this is one.
    pub fn message(&self) -> Option<&Message> {
        match self {
            TranscriptEntry::Message(message) | TranscriptEntry::Given { message, .. } => {
                Some(message)
            }
            TranscriptEntry::Modified { .. }
            | TranscriptEntry::Revoked { .. }
            | TranscriptEntry::Reclassified { .. }
            | TranscriptEntry::TurnFinished { .. }
            | TranscriptEntry::TurnGivenUp { .. }
            | TranscriptEntry::Compacted { .. }
            | TranscriptEntry::ParticipantJoined { .. }
            | TranscriptEntry::ParticipantLeft { .. } => None,
        }
    }

    /// The copy of the entry a compaction keeps on a branch of its own
    /// (issue 16), given `standing`, its message as it stands on its path
    /// (`as_they_stand`): a message as it stands - a change of it is in the
    /// copy -, none if it was taken back; a turn's end and a change of who
    /// takes part as they are. Nothing of
    /// a change, which is in the copy of its message, nor of an earlier
    /// compaction's end, which ends what that compaction wrote.
    fn copy_standing(&self, standing: Option<Message>) -> Option<TranscriptEntry> {
        match (self, standing) {
            (TranscriptEntry::Message(_), Some(message)) => Some(TranscriptEntry::Message(message)),
            (TranscriptEntry::Given { source, .. }, Some(message)) => {
                Some(TranscriptEntry::Given { message, source: source.clone() })
            }
            (
                TranscriptEntry::TurnFinished { .. }
                | TranscriptEntry::TurnGivenUp { .. }
                | TranscriptEntry::ParticipantJoined { .. }
                | TranscriptEntry::ParticipantLeft { .. },
                _,
            ) => Some(self.clone()),
            (TranscriptEntry::Message(_) | TranscriptEntry::Given { .. }, None)
            | (
                TranscriptEntry::Modified { .. }
                | TranscriptEntry::Revoked { .. }
                | TranscriptEntry::Reclassified { .. }
                | TranscriptEntry::Compacted { .. },
                _,
            ) => None,
        }
    }

    /// The knowledge this gives, if it is knowledge given into the transcript
    /// (`GivenSource::Knowledge`, issue 389): a skill loaded, a file read.
    pub fn knowledge(&self) -> Option<&KnowledgeSource> {
        match self {
            TranscriptEntry::Given { source: Some(GivenSource::Knowledge(source)), .. } => {
                Some(source)
            }
            _ => None,
        }
    }

    /// The prompt component whose part this is, if it is one given into the
    /// transcript (`GivenSource::Part`, issue 537).
    pub fn part_of(&self) -> Option<&str> {
        match self {
            TranscriptEntry::Given { source: Some(GivenSource::Part(component)), .. } => {
                Some(component)
            }
            _ => None,
        }
    }

    /// The turn given up because the channel was lowered below it, and the
    /// classification it was lowered to, if this is that turn's end (issues
    /// 141, 258): what it read may not flow into the channel, so a model is
    /// given which tools it called and nothing else.
    pub fn lowered_turn(&self) -> Option<(TurnId, &Classification)> {
        match self {
            TranscriptEntry::TurnGivenUp {
                turn_id,
                reason: GivenUpReason::Lowered { channel },
                ..
            } => Some((*turn_id, channel)),
            _ => None,
        }
    }

    /// The turn whose end this is, if it is one.
    pub fn ended_turn(&self) -> Option<TurnId> {
        match self {
            TranscriptEntry::TurnFinished { turn_id, .. }
            | TranscriptEntry::TurnGivenUp { turn_id, .. } => Some(*turn_id),
            TranscriptEntry::Message(_)
            | TranscriptEntry::Given { .. }
            | TranscriptEntry::Modified { .. }
            | TranscriptEntry::Revoked { .. }
            | TranscriptEntry::Reclassified { .. }
            | TranscriptEntry::Compacted { .. }
            | TranscriptEntry::ParticipantJoined { .. }
            | TranscriptEntry::ParticipantLeft { .. } => None,
        }
    }

    /// How what it records of a message is classified: a message's, a
    /// modification's or a reclassification's classification. Who was
    /// given every entry has seen all of them (issue 236): they only add.
    pub fn classification(&self) -> Option<&Classification> {
        match self {
            TranscriptEntry::Message(message)
            | TranscriptEntry::Given { message, .. }
            | TranscriptEntry::Modified { message } => Some(&message.classification),
            TranscriptEntry::Reclassified { classification, .. } => Some(classification),
            TranscriptEntry::Revoked { .. }
            | TranscriptEntry::TurnFinished { .. }
            | TranscriptEntry::TurnGivenUp { .. }
            | TranscriptEntry::Compacted { .. }
            | TranscriptEntry::ParticipantJoined { .. }
            | TranscriptEntry::ParticipantLeft { .. } => None,
        }
    }

    /// The message it modifies, takes back or reclassifies, if it does.
    pub fn changed(&self) -> Option<MessageId> {
        match self {
            TranscriptEntry::Modified { message } => Some(message.id),
            TranscriptEntry::Revoked { message, .. }
            | TranscriptEntry::Reclassified { message, .. } => Some(*message),
            TranscriptEntry::Message(_)
            | TranscriptEntry::Given { .. }
            | TranscriptEntry::TurnFinished { .. }
            | TranscriptEntry::TurnGivenUp { .. }
            | TranscriptEntry::Compacted { .. }
            | TranscriptEntry::ParticipantJoined { .. }
            | TranscriptEntry::ParticipantLeft { .. } => None,
        }
    }

    /// Applies what it changes to `message` as it stands, if it changes it.
    fn apply_to(&self, message: &mut Message) {
        match self {
            TranscriptEntry::Modified { message: modified } => {
                message.modify(modified);
            }
            TranscriptEntry::Revoked { at, .. } => {
                message.revoke(*at);
            }
            TranscriptEntry::Reclassified { classification, .. } => {
                message.reclassify(classification);
            }
            TranscriptEntry::Message(_)
            | TranscriptEntry::Given { .. }
            | TranscriptEntry::TurnFinished { .. }
            | TranscriptEntry::TurnGivenUp { .. }
            | TranscriptEntry::Compacted { .. }
            | TranscriptEntry::ParticipantJoined { .. }
            | TranscriptEntry::ParticipantLeft { .. } => {}
        }
    }
}

/// Written by every node it added - also those no head reaches any more -, each with the message
/// it holds or changes, and the heads of its threads; loaded by its heads, the branch of every
/// thread followed back from its head to its root (issues 380, 602, 657).
#[async_trait]
impl ChainPart for Transcript {
    fn added(&self) -> Result<Option<AddedNodes>, String> {
        let Some(changes) = self.changes() else { return Ok(None) };
        let nodes = changes.entries.iter().map(|node| {
            let about =
                node.entry.message().map(|message| message.id).or_else(|| node.entry.changed());
            Ok((node.with_entry(written(&node.entry)?), about))
        });
        let nodes = nodes.collect::<Result<_, String>>()?;
        Ok(Some(AddedNodes { nodes, head: written(&changes.heads)? }))
    }

    fn mark_stored(&mut self) {
        Transcript::mark_stored(self);
    }

    async fn load(&mut self, stored: &dyn ChainReader) -> StoreResult<()> {
        let heads: BTreeMap<ThreadId, Position> = match stored.head().await? {
            Value::Null => BTreeMap::new(),
            heads => read_as(heads)?,
        };
        let mut branches = BTreeMap::new();
        for (thread, at) in heads {
            branches.insert(thread, nodes_as(path_to(stored, at).await?)?);
        }
        *self = Transcript::loaded(stored.end().await?, branches)
            .map_err(|what| StoreError::Unreadable { what })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confidentiality::Confidentiality;
    use crate::digest::{self, message_chain};
    use crate::message::testing::{id, make_message};
    use crate::workspace::{Workspace, WorkspaceId};
    use chrono::Duration;
    use std::slice;

    /// Records `change` on every branch that takes it, as a change of the whole channel is; whether
    /// any did.
    fn change(transcript: &mut Transcript, change: TranscriptEntry) -> bool {
        let holding = transcript.holding(&change);
        for &thread in &holding {
            transcript.record_change(thread, change.clone());
        }
        !holding.is_empty()
    }

    /// `transcript` as a store gives it back (`Transcript::loaded`): the branch of every thread
    /// it has a head for, read from its root, with nothing to store.
    fn reloaded(transcript: &Transcript) -> Transcript {
        let heads = transcript.changes().expect("not stored").heads;
        let branches = heads
            .into_keys()
            .map(|thread| (thread, transcript.entries(thread).cloned().collect()))
            .collect();
        Transcript::loaded(transcript.end(), branches).expect("a transcript")
    }

    /// Every entry `transcript` added and did not store yet: all it holds, of a transcript never
    /// stored.
    fn unstored(transcript: &Transcript) -> Vec<Node<TranscriptEntry>> {
        transcript.changes().map(|changes| changes.entries).unwrap_or_default()
    }

    #[test]
    fn a_transcript_started_anew_holds_what_comes_after_and_keeps_what_it_held_as_a_branch() {
        let mut transcript = Transcript::default();
        let ids = |entries: Vec<&Node<TranscriptEntry>>| {
            entries.into_iter().filter_map(|e| e.entry.message()).map(|m| m.id).collect::<Vec<_>>()
        };
        assert_eq!(transcript.start_anew(ThreadId::default()), None, "it held nothing");
        transcript.extend(ThreadId::default(), vec![make_message(id(1)), make_message(id(2))]);
        let first = transcript.start_anew(ThreadId::default()).expect("what it held");
        assert!(transcript.messages(ThreadId::default()).is_empty(), "nothing new yet");
        transcript.extend(ThreadId::default(), vec![make_message(id(3))]);
        let second = transcript.start_anew(ThreadId::default()).expect("what it held since");
        assert_eq!(ids(transcript.prefix(&first).unwrap()), vec![id(1), id(2)]);
        assert_eq!(
            ids(transcript.prefix(&second).unwrap()),
            vec![id(3)],
            "only what came after the first"
        );
        assert_eq!(
            ids(unstored(&transcript).iter().collect()),
            vec![id(1), id(2), id(3)],
            "all it ever held, in order"
        );
    }

    /// Issue 602: a branch for every thread, each with a head of its own; an entry with the
    /// digest of one held is that entry, whichever branch added it; what a thread said is on its
    /// branch alone.
    #[test]
    fn every_thread_has_a_branch_of_its_own_and_the_same_entry_is_held_once() {
        let (line, side) = (ThreadId::new(), ThreadId::new());
        let mut transcript = Transcript::default();
        transcript.push(line, make_message(id(1)));
        transcript.push(side, make_message(id(1)));
        assert_eq!(transcript.digest(line), transcript.digest(side), "the same entry");
        transcript.push(line, make_message(id(2)));
        transcript.push(side, make_message(id(3)));

        let ids = |thread| transcript.messages(thread).iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!((ids(line), ids(side)), (vec![id(1), id(2)], vec![id(1), id(3)]));
        assert_eq!(transcript.end().get(), 3, "the first entry held once, positions given once");
        let changes = transcript.changes().expect("not stored");
        assert_eq!(
            changes.heads,
            BTreeMap::from([(line, Position::new(1)), (side, Position::new(2))]),
            "the head of each thread, by its position"
        );
        let loaded = reloaded(&transcript);
        assert_eq!(
            (loaded.digest(line), loaded.digest(side)),
            (transcript.digest(line), transcript.digest(side)),
            "and so it is loaded"
        );
    }

    /// Issue 602: a branch forked from another begins as that one stood at the message its thread
    /// hangs at, however far it went on since, goes on its own way from there, and is stored and
    /// loaded with a head of its own; at a message the other does not hold, it is forked whole;
    /// forked from a thread without a branch, it begins at the root.
    #[test]
    fn a_branch_forked_begins_as_the_other_stood_at_its_message_and_goes_on_its_own_way() {
        let (line, side) = (ThreadId::new(), ThreadId::new());
        let (later, fresh) = (ThreadId::new(), ThreadId::new());
        let mut transcript = Transcript::default();
        let messages = [1, 2, 3].map(|n| make_message(id(n)));
        transcript.extend(line, messages.to_vec());
        transcript.fork(side, ThreadOrigin { thread: line, message: id(2) });
        transcript.push(side, make_message(id(4)));
        transcript.push(line, make_message(id(5)));
        let ids = |transcript: &Transcript, thread| {
            transcript.messages(thread).iter().map(|m| m.id).collect::<Vec<_>>()
        };
        assert_eq!(
            ids(&transcript, side),
            [id(1), id(2), id(4)],
            "up to its message, then its own"
        );
        assert_eq!(ids(&transcript, line), [id(1), id(2), id(3), id(5)], "nothing of the side");
        let loaded = reloaded(&transcript);
        assert_eq!(ids(&loaded, side), ids(&transcript, side), "loaded from its own head");

        transcript.fork(later, ThreadOrigin { thread: line, message: id(9) });
        assert_eq!(transcript.digest(later), transcript.digest(line), "not taken in yet: whole");
        transcript.fork(fresh, ThreadOrigin { thread: ThreadId::new(), message: id(1) });
        assert_eq!(transcript.digest(fresh), None, "nothing to fork from: no branch yet");
    }

    /// Issue 602: a change of a message is recorded on every branch that holds it, and on no
    /// other.
    #[test]
    fn a_change_is_recorded_on_every_branch_that_holds_the_message() {
        let (line, side, other) = (ThreadId::new(), ThreadId::new(), ThreadId::new());
        let mut transcript = Transcript::default();
        transcript.push(line, make_message(id(1)));
        transcript.push(side, make_message(id(1)));
        transcript.push(other, make_message(id(2)));
        let corrected = Message { content: Some("corrected".to_string()), ..make_message(id(1)) };

        assert!(change(&mut transcript, TranscriptEntry::Modified { message: corrected }));
        let content = |thread| transcript.messages(thread)[0].content.clone().unwrap_or_default();
        assert_eq!(
            (content(line), content(side)),
            ("corrected".to_string(), "corrected".to_string())
        );
        assert_eq!(content(other), "hello", "a branch without it is left as it is");
        assert!(change(
            &mut transcript,
            TranscriptEntry::Revoked { message: id(2), at: Utc::now() }
        ));
        assert!(
            transcript.messages(other).is_empty()
                && !change(
                    &mut transcript,
                    TranscriptEntry::Revoked { message: id(2), at: Utc::now() }
                )
        );
    }

    /// Issues 380, 602: what no head reaches stays until it is stored - every position given
    /// reaches the store -, and goes then; what a head reaches stays.
    #[test]
    fn what_no_head_reaches_is_let_go_once_it_is_stored() {
        let (line, side) = (ThreadId::new(), ThreadId::new());
        let mut transcript = Transcript::default();
        transcript.push(line, make_message(id(1)));
        transcript.push(side, make_message(id(2)));
        let left = transcript.start_anew(line).expect("what it held");
        transcript.push(line, make_message(id(3)));

        let changes = transcript.changes().expect("not stored");
        assert_eq!(changes.entries.len(), 3, "also what no head reaches");
        transcript.keep_window();
        assert!(transcript.prefix(&left).is_some(), "nothing goes before it is stored");
        transcript.mark_stored();
        transcript.keep_window();
        assert!(transcript.prefix(&left).is_none(), "what no head reaches is the store's");
        assert_eq!(
            (transcript.messages(line).len(), transcript.messages(side).len()),
            (1, 1),
            "what a head reaches stays"
        );
        assert!(transcript.changes().is_none(), "nothing to store");
    }

    /// What a store gives back is a branch from a root for every thread, within its end.
    #[test]
    fn a_transcript_is_loaded_only_from_branches_that_go_from_a_root() {
        let line = ThreadId::new();
        let mut transcript = Transcript::default();
        transcript.extend(line, vec![make_message(id(1)), make_message(id(2))]);
        let nodes = unstored(&transcript);
        let loaded = |path: Vec<Node<TranscriptEntry>>, end: u64| {
            Transcript::loaded(Position::new(end), BTreeMap::from([(line, path)]))
        };
        assert!(loaded(nodes.clone(), 2).is_ok());
        assert!(loaded(vec![nodes[1].clone()], 2).is_err(), "not from a root");
        assert!(loaded(nodes.clone(), 1).is_err(), "past the end");
        let moved = Node { seq: Position::new(0), ..nodes[1].clone() };
        let two = Transcript::loaded(
            Position::new(2),
            BTreeMap::from([
                (line, nodes.clone()),
                (ThreadId::new(), vec![nodes[0].clone(), moved]),
            ]),
        );
        assert!(two.is_err(), "two entries at one position");
    }

    #[test]
    fn a_message_given_is_read_as_its_message_and_hashed_as_one() {
        let source =
            KnowledgeSource::entity::<Workspace>(WorkspaceId::new(), Some(digest::prompt("steps")));
        let (mut given, mut said) = (Transcript::default(), Transcript::default());
        given.push(ThreadId::default(), make_message(id(1)));
        said.push(ThreadId::default(), make_message(id(1)));
        given.give(
            ThreadId::default(),
            make_message(id(2)),
            Some(GivenSource::Knowledge(source.clone())),
        );
        said.push(ThreadId::default(), make_message(id(2)));
        assert_eq!(
            given.digest(ThreadId::default()),
            said.digest(ThreadId::default()),
            "the model is given the same"
        );
        assert_eq!(
            given.messages(ThreadId::default()).iter().map(|m| m.id).collect::<Vec<_>>(),
            [id(1), id(2)]
        );
        assert_eq!(known(given.entries(ThreadId::default()), id(2)).map(|m| m.id), Some(id(2)));
        let entry = &given.last(ThreadId::default()).unwrap().entry;
        assert!(
            matches!(
                entry,
                TranscriptEntry::Given { source: Some(GivenSource::Knowledge(s)), .. }
                    if *s == source
            ),
            "and keeps what it is"
        );
        assert_eq!(entry.classification(), Some(&make_message(id(2)).classification));
    }

    #[test]
    fn message_context_empty_state() {
        let context = Transcript::default();

        assert_eq!(context.digest(ThreadId::default()), None);
        assert!(context.messages(ThreadId::default()).is_empty());
    }

    #[test]
    fn message_context_chains_the_digests_of_its_messages() {
        let (m1, m2, m3) = (make_message(id(1)), make_message(id(2)), make_message(id(3)));

        let mut context = Transcript::default();
        let before: Vec<_> = [&m1, &m2, &m3]
            .into_iter()
            .map(|m| context.push(ThreadId::default(), m.clone()))
            .collect();

        let d1 = message_chain(None, &m1);
        let d2 = message_chain(Some(&d1), &m2);
        let d3 = message_chain(Some(&d2), &m3);
        assert_eq!(context.digest(ThreadId::default()), Some(d3));
        assert_eq!(
            before,
            vec![None, Some(d1), Some(d2)],
            "each message with the context it came after"
        );
        assert_eq!(
            context.messages(ThreadId::default()).iter().map(|m| m.id).collect::<Vec<_>>(),
            vec![m1.id, m2.id, m3.id]
        );
    }

    #[test]
    fn message_context_extend_matches_repeated_push_digest() {
        let messages = vec![make_message(id(11)), make_message(id(12)), make_message(id(13))];

        let mut extend_context = Transcript::default();
        extend_context.extend(ThreadId::default(), messages.clone());

        let mut push_context = Transcript::default();
        for message in messages {
            push_context.push(ThreadId::default(), message);
        }

        assert_eq!(
            extend_context.digest(ThreadId::default()),
            push_context.digest(ThreadId::default())
        );
    }

    #[test]
    fn a_digest_names_the_prefix_it_was_taken_at() {
        let mut context = Transcript::default();
        context.extend(ThreadId::default(), vec![make_message(id(1)), make_message(id(2))]);
        let at_two = context.digest(ThreadId::default()).unwrap();
        context.push(ThreadId::default(), make_message(id(3)));

        let prefix = context.prefix(&at_two).expect("an earlier digest names a prefix");
        assert_eq!(
            prefix.iter().filter_map(|e| e.entry.message()).map(|m| m.id).collect::<Vec<_>>(),
            vec![id(1), id(2)]
        );
        assert!(context.prefix(&digest::prompt("elsewhere")).is_none());
    }

    #[test]
    fn digests_are_kept_as_recorded() {
        let mut context = Transcript::default();
        context.extend(ThreadId::default(), vec![make_message(id(1)), make_message(id(2))]);

        // What was recorded stands, even if today's scheme would compute
        // something else - as it will for anything recorded under an
        // earlier version of it.
        let recorded = digest::prompt("recorded under another scheme");
        let mut stored = unstored(&context);
        stored[1].digest = recorded;
        let branches = BTreeMap::from([(ThreadId::default(), stored)]);
        let loaded = Transcript::loaded(context.end(), branches).expect("a transcript");
        assert_eq!(loaded.digest(ThreadId::default()), Some(recorded));
        assert!(loaded.prefix(&recorded).is_some(), "and references to it resolve");
    }

    /// The message `n` of the turn `turn`.
    fn of_turn(turn: TurnId, n: u128) -> Message {
        Message { turn_id: Some(turn), ..make_message(id(n)) }
    }

    /// The end of the turn `turn`, given up for `reason`, at `at`.
    fn given_up(turn: TurnId, reason: GivenUpReason, at: DateTime<Utc>) -> TranscriptEntry {
        TranscriptEntry::TurnGivenUp { turn_id: turn, reason, at }
    }

    /// A transcript of one message, a turn of two given up, and a message
    /// after: `(transcript, the turn)`.
    fn with_a_turn_given_up() -> (Transcript, TurnId) {
        let turn = TurnId::new();
        let mut transcript = Transcript::default();
        transcript.push(ThreadId::default(), make_message(id(1)));
        transcript.extend(ThreadId::default(), vec![of_turn(turn, 2), of_turn(turn, 3)]);
        transcript.record(
            ThreadId::default(),
            given_up(turn, GivenUpReason::Failed { message: "boom".to_string() }, Utc::now()),
        );
        transcript.push(ThreadId::default(), make_message(id(4)));
        (transcript, turn)
    }

    /// How the turn `turn` ended, as the entries of `transcript` on its
    /// branch say.
    fn end_of(transcript: &Transcript, turn: TurnId) -> Option<TranscriptEntry> {
        transcript
            .entries(ThreadId::default())
            .map(|n| n.entry.clone())
            .find(|e| e.ended_turn() == Some(turn))
    }

    #[test]
    fn a_turn_given_up_keeps_what_it_said_and_is_recorded_after_it() {
        let (transcript, turn) = with_a_turn_given_up();
        let loaded = reloaded(&transcript);
        assert!(matches!(
            end_of(&loaded, turn),
            Some(TranscriptEntry::TurnGivenUp { reason: GivenUpReason::Failed { .. }, .. })
        ));
        assert_eq!(
            loaded.messages(ThreadId::default()).iter().map(|m| m.id).collect::<Vec<_>>(),
            [id(1), id(2), id(3), id(4)],
            "what it said is not unsaid"
        );
        let entries: Vec<_> =
            loaded.entries(ThreadId::default()).map(|n| n.entry.ended_turn().is_some()).collect();
        assert_eq!(
            entries,
            [false, false, false, true, false],
            "its end on the branch, after its messages"
        );
        assert_eq!(unstored(&transcript).len(), 5, "and nothing branches");
    }

    #[test]
    fn the_end_of_a_turn_is_covered_by_the_digest_but_not_its_time() {
        let (transcript, turn) = with_a_turn_given_up();
        let ended = |end: TranscriptEntry| {
            let mut other = Transcript::default();
            other.push(ThreadId::default(), make_message(id(1)));
            other.extend(ThreadId::default(), vec![of_turn(turn, 2), of_turn(turn, 3)]);
            other.record(ThreadId::default(), end);
            other.push(ThreadId::default(), make_message(id(4)));
            other.digest(ThreadId::default())
        };
        let boom = GivenUpReason::Failed { message: "boom".to_string() };
        let earlier = Utc::now() - Duration::hours(1);
        assert_eq!(
            ended(given_up(turn, boom.clone(), earlier)),
            transcript.digest(ThreadId::default()),
            "the same end at another time"
        );
        assert_ne!(
            ended(given_up(turn, GivenUpReason::Left, earlier)),
            transcript.digest(ThreadId::default()),
            "another reason"
        );
        assert_ne!(
            ended(given_up(TurnId::new(), boom, earlier)),
            transcript.digest(ThreadId::default()),
            "another turn"
        );
        assert_ne!(
            ended(TranscriptEntry::TurnFinished { turn_id: turn, at: earlier }),
            transcript.digest(ThreadId::default()),
            "taken over"
        );
    }

    #[test]
    fn a_turn_given_up_reaches_the_stored_transcript_as_changes() {
        let mut transcript = Transcript::default();
        transcript.push(ThreadId::default(), make_message(id(1)));
        transcript.mark_stored();

        let turn = TurnId::new();
        transcript.extend(ThreadId::default(), vec![of_turn(turn, 2), of_turn(turn, 3)]);
        transcript.record(ThreadId::default(), given_up(turn, GivenUpReason::Left, Utc::now()));
        transcript.push(ThreadId::default(), make_message(id(4)));

        let changes = transcript.changes().expect("changed");
        assert_eq!(
            changes.entries.iter().map(|n| n.seq.get()).collect::<Vec<_>>(),
            [1, 2, 3, 4],
            "what was added since"
        );
        assert_eq!(changes.heads, BTreeMap::from([(ThreadId::default(), Position::new(4))]));
        let stored = reloaded(&transcript);
        assert_eq!(stored.digest(ThreadId::default()), transcript.digest(ThreadId::default()));
        assert_eq!(
            stored.messages(ThreadId::default()).iter().map(|m| m.id).collect::<Vec<_>>(),
            [id(1), id(2), id(3), id(4)]
        );
        assert!(
            matches!(end_of(&stored, turn), Some(TranscriptEntry::TurnGivenUp { .. })),
            "the end came along"
        );
    }

    #[test]
    fn a_change_is_given_to_the_model_from_where_it_was_recorded() {
        let at = Utc::now();
        let texts = |messages: Vec<Message>| {
            messages.into_iter().map(|m| m.content.unwrap_or_default()).collect::<Vec<_>>()
        };
        let mut transcript = Transcript::default();
        transcript.extend(
            ThreadId::default(),
            vec![
                make_message(id(1)),
                Message { content: Some("second".to_string()), ..make_message(id(2)) },
            ],
        );
        let before = transcript.digest(ThreadId::default()).unwrap();

        let corrected = Message {
            content: Some("corrected".to_string()),
            timestamp: at,
            ..make_message(id(1))
        };
        assert!(change(&mut transcript, TranscriptEntry::Modified { message: corrected }));
        assert!(change(&mut transcript, TranscriptEntry::Revoked { message: id(2), at }));
        assert!(
            !change(&mut transcript, TranscriptEntry::Revoked { message: id(2), at }),
            "taken back already"
        );
        let too_late = Message { content: Some("too late".to_string()), ..make_message(id(2)) };
        assert!(
            !change(&mut transcript, TranscriptEntry::Modified { message: too_late }),
            "taken back already"
        );
        assert!(
            !change(&mut transcript, TranscriptEntry::Revoked { message: id(9), at }),
            "never given"
        );
        transcript.push(ThreadId::default(), make_message(id(3)));

        assert_eq!(
            texts(transcript.messages(ThreadId::default())),
            ["corrected", "hello"],
            "as it stands, without what was taken back"
        );
        let then: Vec<Message> =
            as_they_stand(transcript.prefix(&before).unwrap()).filter_map(|(_, m)| m).collect();
        assert_eq!(
            texts(then),
            ["hello", "second"],
            "a digest taken before names what was given then"
        );
        let entries = as_they_stand(transcript.entries(ThreadId::default()))
            .map(|(_, m)| m.map(|m| m.id))
            .collect::<Vec<_>>();
        assert_eq!(
            entries,
            [Some(id(1)), None, None, None, Some(id(3))],
            "every entry stays, in its place"
        );

        let loaded = reloaded(&transcript);
        assert_eq!(texts(loaded.messages(ThreadId::default())), ["corrected", "hello"]);
        assert_eq!(loaded.digest(ThreadId::default()), transcript.digest(ThreadId::default()));
    }

    #[test]
    fn a_reclassification_is_given_from_where_it_was_recorded_and_reaches_the_stored_transcript() {
        let public = Classification::PUBLIC;
        let classifications = |messages: Vec<Message>| {
            messages.into_iter().map(|m| m.classification).collect::<Vec<_>>()
        };
        let mut transcript = Transcript::default();
        transcript.extend(ThreadId::default(), vec![make_message(id(1)), make_message(id(2))]);
        transcript.mark_stored();
        let before = transcript.digest(ThreadId::default()).unwrap();

        assert!(change(
            &mut transcript,
            TranscriptEntry::Reclassified { message: id(1), classification: public.clone() }
        ));
        assert_ne!(
            transcript.digest(ThreadId::default()),
            Some(before),
            "recorded: the digest covers it"
        );
        change(&mut transcript, TranscriptEntry::Revoked { message: id(2), at: Utc::now() });
        assert!(
            !change(
                &mut transcript,
                TranscriptEntry::Reclassified { message: id(2), classification: public.clone() }
            ),
            "taken back"
        );
        assert!(
            !change(
                &mut transcript,
                TranscriptEntry::Reclassified { message: id(9), classification: public.clone() }
            ),
            "never given"
        );

        let internal = make_message(id(1)).classification;
        assert_eq!(
            classifications(transcript.messages(ThreadId::default())),
            slice::from_ref(&public),
            "as it stands"
        );
        let then: Vec<Message> =
            as_they_stand(transcript.prefix(&before).unwrap()).filter_map(|(_, m)| m).collect();
        assert_eq!(
            classifications(then),
            [internal.clone(), internal],
            "a digest taken before names what was given then"
        );

        let changes = transcript.changes().expect("changed");
        assert!(
            changes.entries.iter().any(|n| matches!(n.entry, TranscriptEntry::Reclassified { .. })),
            "the reclassification is what changed"
        );
        let stored = reloaded(&transcript);
        assert_eq!(stored.digest(ThreadId::default()), transcript.digest(ThreadId::default()));
        assert_eq!(classifications(stored.messages(ThreadId::default())), [public]);
    }

    #[test]
    fn a_message_is_found_on_whichever_branch_holds_it_as_it_stands_there() {
        let at = Utc::now();
        let mut transcript = Transcript::default();
        transcript.extend(ThreadId::default(), vec![make_message(id(1)), make_message(id(2))]);
        let corrected = Message {
            content: Some("corrected".to_string()),
            timestamp: at,
            ..make_message(id(1))
        };
        assert!(change(&mut transcript, TranscriptEntry::Modified { message: corrected }));
        change(&mut transcript, TranscriptEntry::Revoked { message: id(2), at });
        transcript.start_anew(ThreadId::default());
        transcript.push(ThreadId::default(), make_message(id(3)));

        assert_eq!(
            known(unstored(&transcript).iter(), id(1)).and_then(|m| m.content).as_deref(),
            Some("corrected"),
            "on no branch, with its change"
        );
        assert!(
            known(unstored(&transcript).iter(), id(2)).is_some_and(|m| m.revoked.is_some()),
            "taken back"
        );
        assert_eq!(
            known(unstored(&transcript).iter(), id(3)).map(|m| m.id),
            Some(id(3)),
            "on the branch"
        );
        assert!(known(unstored(&transcript).iter(), id(9)).is_none(), "never held");
    }

    #[test]
    fn what_an_entry_records_of_a_message_says_how_it_is_classified() {
        let confidential = Classification::general(Confidentiality::Confidential);
        let modified = TranscriptEntry::Modified {
            message: Message { classification: confidential.clone(), ..make_message(id(1)) },
        };
        assert_eq!(modified.classification(), Some(&confidential), "a modification may raise it");
        let released = TranscriptEntry::Reclassified {
            message: id(1),
            classification: Classification::PUBLIC,
        };
        assert_eq!(released.classification(), Some(&Classification::PUBLIC));
        assert_eq!(
            TranscriptEntry::Revoked { message: id(1), at: Utc::now() }.classification(),
            None,
            "says nothing"
        );
    }

    #[test]
    fn a_change_applies_only_on_a_branch_that_holds_the_message() {
        let mut transcript = Transcript::default();
        transcript.push(ThreadId::default(), make_message(id(1)));
        transcript.push(ThreadId::default(), make_message(id(2)));
        transcript.start_anew(ThreadId::default());
        transcript.push(ThreadId::default(), make_message(id(1)));
        assert!(
            !change(&mut transcript, TranscriptEntry::Revoked { message: id(2), at: Utc::now() }),
            "not given to the model any more"
        );
        assert_eq!(unstored(&transcript).len(), 2, "nothing recorded, the first entry the same");
    }

    /// Issues 16, 387, 389: a compaction writes a branch of its own - the
    /// replacement, then what it keeps as it stands, then its end - and says
    /// where every entry of the old path stands on it.
    #[test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since laid out (issue 624)")]
    fn a_compaction_begins_a_branch_of_its_own_and_says_where_the_old_entries_stand_on_it() {
        let mut transcript = Transcript::default();
        assert_eq!(
            transcript.compact(ThreadId::default(), vec![(make_message(id(9)), None)], None),
            None,
            "not an empty transcript"
        );
        let turn = TurnId::new();
        transcript.push(ThreadId::default(), make_message(id(1)));
        transcript.push(ThreadId::default(), make_message(id(2)));
        transcript.record(
            ThreadId::default(),
            TranscriptEntry::TurnFinished { turn_id: turn, at: Utc::now() },
        );
        transcript.extend(ThreadId::default(), vec![make_message(id(3)), make_message(id(4))]);
        let changed = Message { content: Some("changed".to_string()), ..make_message(id(3)) };
        change(&mut transcript, TranscriptEntry::Modified { message: changed });
        change(&mut transcript, TranscriptEntry::Revoked { message: id(4), at: Utc::now() });
        transcript.record(ThreadId::default(), TranscriptEntry::Compacted { at: Utc::now() });
        let old: Vec<Digest> = transcript.entries(ThreadId::default()).map(|n| n.digest).collect();
        let head = transcript.digest(ThreadId::default());

        assert_eq!(
            transcript.compact(ThreadId::default(), Vec::new(), None),
            None,
            "not to nothing"
        );
        assert_eq!(
            transcript.compact(ThreadId::default(), Vec::new(), old.last().copied()),
            None,
            "nor to an earlier compaction's end alone"
        );
        assert_eq!(
            transcript.compact(
                ThreadId::default(),
                vec![(make_message(id(9)), None)],
                Some(digest::prompt("elsewhere"))
            ),
            None,
            "not from what is not on the branch"
        );
        assert_eq!(
            (transcript.digest(ThreadId::default()), unstored(&transcript).len()),
            (head, old.len()),
            "nothing changed"
        );

        let source =
            KnowledgeSource::entity::<Workspace>(WorkspaceId::new(), Some(digest::prompt("steps")));
        let moved = transcript
            .compact(
                ThreadId::default(),
                vec![
                    (make_message(id(10)), None),
                    (make_message(id(11)), Some(GivenSource::Knowledge(source.clone()))),
                ],
                Some(old[1]),
            )
            .expect("compacted");

        let new: Vec<_> = transcript.entries(ThreadId::default()).collect();
        let entries: Vec<(&str, Option<MessageId>)> = new
            .iter()
            .map(|n| match &n.entry {
                TranscriptEntry::Message(m) => ("said", Some(m.id)),
                TranscriptEntry::Given { message, .. } => ("given", Some(message.id)),
                TranscriptEntry::TurnFinished { turn_id, .. } if *turn_id == turn => {
                    ("finished", None)
                }
                TranscriptEntry::Compacted { .. } => ("compacted", None),
                _ => ("other", None),
            })
            .collect();
        assert_eq!(
            entries,
            [
                ("given", Some(id(10))),
                ("given", Some(id(11))),
                ("said", Some(id(2))),
                ("finished", None),
                ("said", Some(id(3))),
                ("compacted", None),
            ],
            "the replacement given, what was kept as it stands - the message taken back, the changes and the earlier end left out -, then its end"
        );
        assert_eq!(
            new[4].entry.message().and_then(|m| m.content.as_deref()),
            Some("changed"),
            "a change is in its message's copy"
        );
        let sources: Vec<_> = new[..2]
            .iter()
            .map(|n| match &n.entry {
                TranscriptEntry::Given { source, .. } => source.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(
            sources,
            [None, Some(GivenSource::Knowledge(source))],
            "each as it was given, knowledge or not"
        );
        assert!(transcript.prefix(&head.unwrap()).is_some(), "the old branch stays");

        let at = |i: usize| Some(new[i].digest);
        let stands: Vec<Option<Digest>> =
            old.iter().map(|digest| moved.get(digest).copied().flatten()).collect();
        assert_eq!(stands, [at(1), at(2), at(3), at(4), at(4), at(4), at(4), at(4)],
            "a replaced entry at the replacement's end, a kept one at its copy, or the copy before it");
        assert_eq!(moved.len(), old.len(), "every entry of the old path");
    }

    /// Issue 537: a part of a prompt component that stands in what a compaction replaces is kept
    /// after the replacement, as it stands; one taken back is not.
    #[test]
    fn a_compaction_keeps_the_parts_that_stand_in_what_it_replaces() {
        let part = |component: &str| Some(GivenSource::Part(component.to_string()));
        let mut transcript = Transcript::default();
        transcript.give(ThreadId::default(), make_message(id(1)), part("roster"));
        transcript.give(ThreadId::default(), make_message(id(2)), part("language"));
        let lowered = TurnId::new();
        transcript.give(ThreadId::default(), of_turn(lowered, 5), part("briefing"));
        let channel = Classification::PUBLIC;
        transcript.record(
            ThreadId::default(),
            given_up(lowered, GivenUpReason::Lowered { channel }, Utc::now()),
        );
        transcript.push(ThreadId::default(), make_message(id(3)));
        transcript.push(ThreadId::default(), make_message(id(4)));
        change(&mut transcript, TranscriptEntry::Revoked { message: id(2), at: Utc::now() });
        let roster = transcript.entries(ThreadId::default()).next().unwrap().digest;
        let keep_from = transcript.entries(ThreadId::default()).nth(5).map(|node| node.digest);

        let moved = transcript
            .compact(ThreadId::default(), vec![(make_message(id(10)), None)], keep_from)
            .expect("compacted");

        let ids: Vec<_> = transcript.messages(ThreadId::default()).iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            [id(10), id(1), id(4)],
            "the summary, the part that stands, what was kept - not the part taken back, nor the \
             one of a turn given up as lowered, which the model is given nothing of"
        );
        assert!(
            matches!(
                &transcript.entries(ThreadId::default()).nth(1).unwrap().entry,
                TranscriptEntry::Given { source, .. } if *source == part("roster")
            ),
            "still the part of its component"
        );
        assert_eq!(
            moved.get(&roster).copied().flatten(),
            Some(transcript.entries(ThreadId::default()).nth(1).unwrap().digest),
            "a part replaced stands at its copy"
        );
    }

    /// Issue 622: the brief under way - the last given, after which no turn ended - is kept after
    /// the replacement as it stands, as a brief, by every compaction until a turn ends; one a turn
    /// answered is replaced.
    #[test]
    fn a_compaction_keeps_the_brief_under_way_and_replaces_one_answered() {
        let thread = ThreadId::default();
        let brief = Some(GivenSource::Brief);
        let mut transcript = Transcript::default();
        transcript.give(thread, make_message(id(1)), brief.clone());
        let answered = TurnId::new();
        transcript.push(thread, of_turn(answered, 2));
        transcript
            .record(thread, TranscriptEntry::TurnFinished { turn_id: answered, at: Utc::now() });
        transcript.give(thread, make_message(id(3)), brief.clone());
        let under_way = TurnId::new();
        transcript.push(thread, of_turn(under_way, 4));
        transcript.push(thread, of_turn(under_way, 5));
        let keep_from = transcript.last(thread).map(|node| node.digest);

        transcript
            .compact(thread, vec![(make_message(id(10)), None)], keep_from)
            .expect("compacted");

        let ids: Vec<_> = transcript.messages(thread).iter().map(|m| m.id).collect();
        assert_eq!(
            ids,
            [id(10), id(3), id(5)],
            "the summary, the brief under way, what was kept - not the brief answered"
        );
        assert!(
            matches!(
                &transcript.entries(thread).nth(1).unwrap().entry,
                TranscriptEntry::Given { source, .. } if *source == brief
            ),
            "still a brief"
        );

        transcript.push(thread, of_turn(under_way, 6));
        let keep_from = transcript.last(thread).map(|node| node.digest);
        transcript
            .compact(thread, vec![(make_message(id(11)), None)], keep_from)
            .expect("compacted");
        let ids: Vec<_> = transcript.messages(thread).iter().map(|m| m.id).collect();
        assert_eq!(ids, [id(11), id(3), id(6)], "kept again while its turn goes on");

        transcript
            .record(thread, TranscriptEntry::TurnFinished { turn_id: under_way, at: Utc::now() });
        assert!(transcript.carried_over(thread).is_empty(), "answered, it is history");
    }
}
