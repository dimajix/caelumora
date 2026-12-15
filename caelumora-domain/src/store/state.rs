//! What a state is to the `StateStore` (issue 657): its kind and where it lies (`StateKind`,
//! `StateKey`, and of a part of it `PartKey`), its document, journaled (`Journaled`), and the parts
//! it keeps apart from it (`Part`) - chains, with what each folds as it is written (`Fold`), and
//! values kept by digest -, each written by what it added since it was stored and loaded as far as
//! its holder holds it, through what a store keeps of it (`ChainReader`). The declaration is what a
//! store writes and loads every state by, so that a new kind of state or a new part of one changes
//! no store.

use super::{Journaled, StoreError, StoreResult};
use crate::actor::ActorId;
use crate::agent::AgentId;
use crate::chain::{Node, Order, Position};
use crate::channel::ChannelId;
use crate::digest::Digest;
use crate::kept::{Kept, KeptKind};
use crate::message::MessageId;
use crate::user::UserId;
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Display;
use std::ops::Range;

/// A kind of state the `StateStore` keeps, as `EntityKind` is of entities: the name its states are
/// kept under, unique among the kinds of state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateKind(&'static str);

impl StateKind {
    /// The kind named `name`, written in `snake_case`.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// Its name, which a store keeps its states under.
    pub fn name(self) -> &'static str {
        self.0
    }
}

/// Written as its name, as errors give it.
impl Display for StateKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Where a state lies: the channel it is of, and whom of it it is, if not the channel itself - an
/// agent or a user in it. What a store keeps it under beside its kind, and what deleting the states
/// of a channel or of a holder finds it by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StateKey {
    channel: ChannelId,
    holder: Option<ActorId>,
}

impl StateKey {
    /// Where the state of `channel` itself lies.
    pub fn of_channel(channel: ChannelId) -> Self {
        Self { channel, holder: None }
    }

    /// Where the state of `holder` in `channel` lies.
    pub fn held_by(holder: ActorId, channel: ChannelId) -> Self {
        Self { channel, holder: Some(holder) }
    }

    /// The channel the state is of.
    pub fn channel(&self) -> ChannelId {
        self.channel
    }

    /// Whom of its channel the state is, `None` for the channel's own.
    pub fn holder(&self) -> Option<ActorId> {
        self.holder
    }
}

/// Written as the channel it is of, and its holder: `channel <id>`, `<holder> in channel <id>`, as
/// errors give it.
impl Display for StateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.holder {
            Some(holder) => write!(f, "{holder} in channel {}", self.channel),
            None => write!(f, "channel {}", self.channel),
        }
    }
}

impl From<ChannelId> for StateKey {
    fn from(channel: ChannelId) -> Self {
        Self::of_channel(channel)
    }
}

impl From<(AgentId, ChannelId)> for StateKey {
    fn from((agent, channel): (AgentId, ChannelId)) -> Self {
        Self::held_by(ActorId::Agent(agent), channel)
    }
}

impl From<(UserId, ChannelId)> for StateKey {
    fn from((user, channel): (UserId, ChannelId)) -> Self {
        Self::held_by(ActorId::User(user), channel)
    }
}

/// Where a part of a state lies: the state's kind and key, and the part's name, unique among the
/// parts of its state - what a store keeps a chain, what it folds or values kept by digest under,
/// and names where something about it fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PartKey {
    kind: StateKind,
    key: StateKey,
    name: &'static str,
}

impl PartKey {
    /// The part `name` of the state `key` of `kind`.
    pub fn new(kind: StateKind, key: StateKey, name: &'static str) -> Self {
        Self { kind, key, name }
    }

    /// The kind of its state.
    pub fn kind(&self) -> StateKind {
        self.kind
    }

    /// The key of its state.
    pub fn state_key(&self) -> StateKey {
        self.key
    }

    /// Its name among the parts of its state.
    pub fn name(&self) -> &'static str {
        self.name
    }
}

/// Written as `the <name> of the <kind> of <key>`, as errors give it.
impl Display for PartKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the {} of the {} of {}", self.name, self.kind, self.key)
    }
}

/// A state the `StateStore` keeps: its document, journaled, and its parts kept apart from it. Every
/// state has one writer, whose puts never overlap (issue 215, `StateStore`).
pub trait State: Journaled {
    /// Its kind, unique among the kinds of state.
    const KIND: StateKind;
    /// What names one state of the kind.
    type Key: Into<StateKey> + Send;

    /// Its parts kept apart from its document, each by its name, unique among them, in the order a
    /// store writes them - before the document, which names what they hold; none by default. The
    /// field of a part is left out of the document (`#[serde(skip)]`), so that it is written once.
    fn parts(&mut self) -> Vec<Part<'_>> {
        Vec::new()
    }

    /// Whether it has work under way, which a restart starts again (issue 388); never by default.
    fn has_work_under_way(&self) -> bool {
        false
    }
}

/// A part of a state kept apart from its document (issues 379, 380, 383), by its name.
pub enum Part<'a> {
    /// A chain - a history, a transcript -: written by the nodes it added, loaded as it says.
    Chain { name: &'static str, chain: Box<dyn ChainPart + 'a> },
    /// Values kept once by digest: written by those added, loaded those of `load`.
    Kept { name: &'static str, kept: &'a mut dyn KeptPart, load: Vec<Digest> },
}

impl<'a> Part<'a> {
    /// The chain `chain`, named `name`.
    pub fn chain(name: &'static str, chain: impl ChainPart + 'a) -> Self {
        Self::Chain { name, chain: Box::new(chain) }
    }

    /// The values `kept` of `kind`, named as the kind is; loaded those of `load`.
    pub fn kept<V>(kind: KeptKind<V>, kept: &'a mut Kept<V>, load: Vec<Digest>) -> Self
    where
        V: Serialize + DeserializeOwned + Clone + Send,
    {
        Self::Kept { name: kind.name(), kept, load }
    }
}

/// What a chain of a state added since it was stored, as a store writes it.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedNodes {
    /// The nodes added, in the order of their positions, each as it is written, with the message
    /// it holds or changes, if any: what a store finds it by.
    pub nodes: Vec<(Node<Value>, Option<MessageId>)>,
    /// Its head after them, as it is written.
    pub head: Value,
}

/// A chain of a state as a store writes and loads it: every node it added kept by its position, and
/// its head.
#[async_trait]
pub trait ChainPart: Send {
    /// What it added since it was stored - its nodes and its head -; `None` if nothing.
    ///
    /// # Errors
    /// If a node or its head cannot be written.
    fn added(&self) -> Result<Option<AddedNodes>, String>;

    /// Forgets what it added: it is stored.
    fn mark_stored(&mut self);

    /// What is folded of it as it is written, if anything (`Fold`); nothing by default: a chain
    /// without is folded as it is read.
    fn fold(&self) -> Option<&dyn Fold> {
        None
    }

    /// Takes in `document`, what its fold keeps of the whole chain (`Fold`), as a store loads it -
    /// `None` if nothing is folded yet: for a holder that keeps the fold live as it adds to the
    /// chain. Folded up to the chain's end where its writer loads it (`StateStore::get`), as far
    /// as it is folded where it is read beside the writer (`StateStore::get_document`). Nothing by
    /// default.
    ///
    /// # Errors
    /// If `document` is not of the chain's fold.
    fn take_folded(&mut self, document: Option<Value>) -> Result<(), String> {
        let _ = document;
        Ok(())
    }

    /// Loads it from what a store keeps of it, `stored`, as far as its holder holds it.
    ///
    /// # Errors
    /// Whatever reading `stored` fails with, or `Unreadable` if what is kept is not such a chain.
    async fn load(&mut self, stored: &dyn ChainReader) -> StoreResult<()>;
}

/// A chain borrowed is written and loaded as the chain itself.
#[async_trait]
impl<T: ChainPart + ?Sized> ChainPart for &mut T {
    fn added(&self) -> Result<Option<AddedNodes>, String> {
        (**self).added()
    }

    fn mark_stored(&mut self) {
        (**self).mark_stored();
    }

    fn fold(&self) -> Option<&dyn Fold> {
        (**self).fold()
    }

    fn take_folded(&mut self, document: Option<Value>) -> Result<(), String> {
        (**self).take_folded(document)
    }

    async fn load(&mut self, stored: &dyn ChainReader) -> StoreResult<()> {
        (**self).load(stored).await
    }
}

/// What a chain folds of its nodes as they are written (issue 657): items as they stand, each at
/// the position of the node that added it and about a message, and one document of the whole chain:
/// a history's items and its attendance (issues 379, 417). A chain folded as it is written is read
/// by how things stand now - a page of a history is filtered by it -; one without is folded as it
/// is read (a transcript, `known`). How a node is folded in is the entry's rule; the `Fold` says
/// what is kept of it.
pub trait Fold: Send + Sync {
    /// The messages whose items the nodes `added` change; `None` if they change every item.
    ///
    /// # Errors
    /// If a node is not of the chain's kind.
    fn changes(&self, added: &[Node<Value>]) -> Result<Option<Vec<MessageId>>, String>;

    /// Folds the nodes `added`, each new and none missing, into `items` - those they change, as
    /// stored - and into `document`, the chain's as stored, if any: the items as they stand after
    /// them, and the document.
    ///
    /// # Errors
    /// If a node, an item or the document is not of the chain's kind.
    fn take(
        &self,
        items: Vec<(Position, Value)>,
        document: Option<Value>,
        added: &[Node<Value>],
    ) -> Result<Folded, String>;

    /// Everything folded anew from `nodes`, every node of the chain, in the order of their
    /// positions.
    ///
    /// # Errors
    /// If a node is not of the chain's kind.
    fn of(&self, nodes: &[Node<Value>]) -> Result<Folded, String>;
}

/// What a `Fold` makes of the nodes it takes, as a store keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Folded {
    /// The items changed or added.
    pub items: Vec<FoldedItem>,
    /// The document of the whole chain, as it is written.
    pub document: Value,
}

/// An item a chain folds as it is written, as a store keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct FoldedItem {
    /// The position of the node that added it.
    pub at: Position,
    /// The message it is about, which it is found by.
    pub about: Option<MessageId>,
    /// The item as it stands, as it is written.
    pub item: Value,
}

/// What a store keeps of one chain of one state, as `ChainPart::load` reads it: its nodes by
/// position, each as it was written, and its head.
#[async_trait]
pub trait ChainReader: Send + Sync {
    /// Its head as it was written; `Value::Null` if nothing is kept.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn head(&self) -> StoreResult<Value>;

    /// The position after its last node, as far as its head was written: a node a crash left past
    /// it is not there.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn end(&self) -> StoreResult<Position>;

    /// Its nodes at the positions `range` holds, up to its end, in the order `order`, at most
    /// `limit`.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn nodes(
        &self,
        range: Range<Position>,
        order: Order,
        limit: Option<usize>,
    ) -> StoreResult<Vec<Node<Value>>>;

    /// Its nodes about one of the messages `messages` - holding or changing it -, in the order of
    /// their positions.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn about(&self, messages: &[MessageId]) -> StoreResult<Vec<Node<Value>>>;
}

/// Values kept once by digest beside a state, as a store writes and loads them.
pub trait KeptPart: Send {
    /// Those added since they were stored, each as it is written.
    ///
    /// # Errors
    /// If a value cannot be written.
    fn added(&self) -> Result<Vec<(Digest, Value)>, String>;

    /// Forgets what was added: it is stored.
    fn mark_stored(&mut self);

    /// Takes `values` as a store read them, each by its digest, with nothing to store.
    ///
    /// # Errors
    /// If a value is not of its kind.
    fn load(&mut self, values: BTreeMap<Digest, Value>) -> Result<(), String>;
}

/// `entry` as a store writes it, an error naming what failed.
pub(crate) fn written<E: Serialize>(entry: &E) -> Result<Value, String> {
    serde_json::to_value(entry).map_err(|e| e.to_string())
}

/// What `stored` names, as `T`; `Unreadable` if it is none.
pub(crate) fn read_as<T: DeserializeOwned>(stored: Value) -> StoreResult<T> {
    serde_json::from_value(stored).map_err(|e| StoreError::Unreadable { what: e.to_string() })
}

/// The nodes `stored`, each with its entry as `E`; `Unreadable` if one is none.
pub(crate) fn nodes_as<E: DeserializeOwned>(stored: Vec<Node<Value>>) -> StoreResult<Vec<Node<E>>> {
    let read =
        stored.into_iter().map(|node| node.read().map_err(|what| StoreError::Unreadable { what }));
    read.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::testing::context_in;
    use crate::actor::EventContext;
    use crate::agent::AgentChannelState;
    use crate::chain::{path, path_to};
    use crate::channel::{ChannelState, ThreadId};
    use crate::confidentiality::Classification;
    use crate::context::PromptAt;
    use crate::digest;
    use crate::message::testing::{id, make_message};
    use crate::message::MessageRole;
    use crate::tool::ToolSet;
    use crate::transcript::{Transcript, TranscriptEntry};
    use crate::turn::TurnState;
    use crate::user::UserChannelState;
    use crate::work::Work;

    /// One chain of one state as a store keeps it: every node written, by position, with the
    /// message it is about, and its head.
    struct KeptNodes {
        nodes: Vec<Node<Value>>,
        about: Vec<Option<MessageId>>,
        head: Value,
    }

    impl KeptNodes {
        /// What `part` added, kept as a store keeps it; the message each node is about, in order.
        fn of(part: &dyn ChainPart) -> (Self, Vec<Option<MessageId>>) {
            let added = part.added().unwrap().expect("something added");
            let about: Vec<_> = added.nodes.iter().map(|(_, about)| *about).collect();
            let nodes = added.nodes.into_iter().map(|(node, _)| node).collect();
            (Self { nodes, about: about.clone(), head: added.head }, about)
        }
    }

    #[async_trait]
    impl ChainReader for KeptNodes {
        async fn head(&self) -> StoreResult<Value> {
            Ok(self.head.clone())
        }

        async fn end(&self) -> StoreResult<Position> {
            Ok(Position::START.after(self.nodes.len() as u64))
        }

        async fn nodes(
            &self,
            range: Range<Position>,
            order: Order,
            limit: Option<usize>,
        ) -> StoreResult<Vec<Node<Value>>> {
            let mut nodes: Vec<_> =
                self.nodes.iter().filter(|node| range.contains(&node.seq)).cloned().collect();
            if order == Order::NewestFirst {
                nodes.reverse();
            }
            nodes.truncate(limit.unwrap_or(usize::MAX));
            Ok(nodes)
        }

        async fn about(&self, messages: &[MessageId]) -> StoreResult<Vec<Node<Value>>> {
            let about = self.nodes.iter().zip(&self.about);
            let found = about.filter(|(_, about)| about.is_some_and(|id| messages.contains(&id)));
            Ok(found.map(|(node, _)| node.clone()).collect())
        }
    }

    /// A path is followed back from the newest node with its digest, or from the node at a
    /// position, through the newest node before it with the digest it follows.
    #[tokio::test]
    async fn a_path_is_followed_back_from_the_newest_node_with_its_digest() {
        let node = |seq: u64, label: &str, parent: Option<&str>| -> Node<Value> {
            let parent = parent.map(digest::prompt);
            Node {
                seq: Position::new(seq),
                digest: digest::prompt(label),
                parent,
                entry: label.into(),
            }
        };
        // a - b, then anew: a again, and c after it.
        let nodes = vec![node(0, "a", None), node(1, "b", Some("a")), node(2, "a", None)];
        let nodes = [nodes, vec![node(3, "c", Some("a"))]].concat();
        let kept = KeptNodes { about: vec![None; nodes.len()], nodes, head: Value::Null };
        let seqs = |path: Vec<Node<Value>>| path.iter().map(|n| n.seq.get()).collect::<Vec<_>>();
        let found = path(&kept, digest::prompt("c")).await.unwrap().map(seqs);
        assert_eq!(found, Some(vec![2, 3]), "through the newest a before it");
        let found = path(&kept, digest::prompt("b")).await.unwrap().map(seqs);
        assert_eq!(found, Some(vec![0, 1]), "through the a before it");
        assert_eq!(path(&kept, digest::prompt("x")).await.unwrap(), None);
        assert_eq!(seqs(path_to(&kept, Position::new(1)).await.unwrap()), [0, 1], "by position");
        assert!(path_to(&kept, Position::new(9)).await.is_err(), "no node there");

        let broken = KeptNodes {
            nodes: vec![node(0, "b", Some("a"))],
            about: vec![None],
            head: Value::Null,
        };
        assert!(path(&broken, digest::prompt("b")).await.is_err(), "what it follows is not there");
    }

    /// The names of the parts of `state`, in the order they are written.
    fn names(state: &mut impl State) -> Vec<&'static str> {
        let named = state.parts().into_iter().map(|part| match part {
            Part::Chain { name, .. } | Part::Kept { name, .. } => name,
        });
        named.collect()
    }

    /// Each kind of state is kept under a name of its own, its parts before its document in the
    /// order it declares them.
    #[test]
    fn a_state_declares_its_kind_and_its_parts() {
        let channel = ChannelId::new();
        let kinds = [ChannelState::KIND, AgentChannelState::KIND, UserChannelState::KIND];
        assert_eq!(
            kinds.map(StateKind::name),
            ["channel_state", "agent_channel_state", "user_channel_state"]
        );
        assert_eq!(names(&mut ChannelState::new(channel)), ["history"]);
        assert_eq!(
            names(&mut AgentChannelState::default()),
            ["prompts", "offered_tools", "frames", "transcript"],
            "what the transcript names is written before it"
        );
        assert!(names(&mut UserChannelState::default()).is_empty(), "the document alone");
        let agent = AgentId::new();
        assert_eq!(
            StateKey::from((agent, channel)),
            StateKey::held_by(ActorId::Agent(agent), channel)
        );
        assert_eq!(StateKey::from(channel).holder(), None, "the channel's own");
    }

    /// A channel's history is written by the nodes it added, none about a message, and loaded from
    /// where the channel holds it on, with nothing to store.
    #[tokio::test]
    async fn a_history_is_loaded_from_where_it_is_held() {
        let channel = ChannelId::new();
        let mut state = ChannelState::new(channel);
        state.extend(&context_in(channel), (1..=3).map(|n| make_message(id(n))).collect());
        let mut parts = state.parts();
        let Part::Chain { chain, .. } = &mut parts[0] else { panic!("a chain") };
        let (kept, about) = KeptNodes::of(chain.as_ref());
        chain.mark_stored();
        assert_eq!(about, [None, None, None], "a history is found by its items");
        assert!(chain.added().unwrap().is_none(), "marked stored");
        drop(parts);

        let mut loaded = ChannelState::new(channel);
        loaded.history_from = Position::new(2);
        let mut parts = loaded.parts();
        let Part::Chain { chain, .. } = &mut parts[0] else { panic!("a chain") };
        chain.load(&kept).await.unwrap();
        drop(parts);
        assert_eq!(loaded.history().base(), Position::new(2), "from where it is held");
        assert_eq!(loaded.history().digest(), state.history().digest(), "up to its head");
        assert_eq!(loaded.history().entries().count(), 1);
        assert!(loaded.history().changes().is_none(), "nothing to store");

        let mut never = ChannelState::new(channel);
        never.history_from = Position::new(5);
        let mut parts = never.parts();
        let Part::Chain { chain, .. } = &mut parts[0] else { panic!("a chain") };
        let none = KeptNodes { nodes: Vec::new(), about: Vec::new(), head: Value::Null };
        chain.load(&none).await.expect("nothing kept: empty");
        drop(parts);
        assert_eq!(never.history().entries().count(), 0);
        assert_eq!(never.history().digest(), None);
    }

    /// A transcript is written by every node it added, each with the message it holds, and loaded
    /// by its heads.
    #[tokio::test]
    async fn a_transcript_is_loaded_by_its_heads() {
        let thread = ThreadId::default();
        let mut transcript = Transcript::default();
        transcript.extend(thread, (1..=3).map(|n| make_message(id(n))).collect());
        let modified = TranscriptEntry::Modified { message: make_message(id(2)) };
        transcript.record_change(thread, modified);
        let (kept, about) = KeptNodes::of(&transcript);
        assert_eq!(
            about,
            [Some(id(1)), Some(id(2)), Some(id(3)), Some(id(2))],
            "found by the messages they hold and change"
        );
        ChainPart::mark_stored(&mut transcript);
        assert!(ChainPart::added(&transcript).unwrap().is_none(), "marked stored");

        let mut loaded = Transcript::default();
        loaded.load(&kept).await.unwrap();
        let branch = |transcript: &Transcript| {
            transcript.entries(thread).map(|node| node.digest).collect::<Vec<_>>()
        };
        assert_eq!(branch(&loaded), branch(&transcript), "the branch its head ends");
        assert!(ChainPart::added(&loaded).unwrap().is_none(), "nothing to store");
        let mut never = Transcript::default();
        let none = KeptNodes { nodes: Vec::new(), about: Vec::new(), head: Value::Null };
        never.load(&none).await.expect("nothing kept: empty");
        assert_eq!(never.threads().count(), 0);
    }

    /// An agent's state loads the prompt texts and the tool sets its turns under way name, and no
    /// frame: the turn holds its own.
    #[test]
    fn an_agent_loads_what_its_turns_under_way_name() {
        let thread = ThreadId::default();
        let mut state = AgentChannelState::default();
        let classification = Classification::CHANNEL_DEFAULT;
        let mut work = Work::new(EventContext::default(), None, classification, Default::default());
        let sets = vec![ToolSet::new("calc", "calculates", Vec::new())];
        work.context.frame.tools = state.record.keep_offer(sets.clone());
        state.threads.entry(thread).or_default().turn =
            Some(TurnState { work, ..Default::default() });
        let system = state.record.keep_prompt(
            MessageRole::System,
            "system".to_string(),
            PromptAt::Start,
            None,
        );
        let turn = state.threads.entry(thread).or_default().turn.as_mut().expect("a turn");
        turn.work.context.frame.prompts.push(system.clone());
        let loads: Vec<(&str, Vec<Digest>)> = state
            .parts()
            .into_iter()
            .filter_map(|part| match part {
                Part::Kept { name, load, .. } => Some((name, load)),
                Part::Chain { .. } => None,
            })
            .collect();
        assert_eq!(
            loads,
            [
                ("prompts", vec![system.text]),
                ("offered_tools", vec![digest::tool_sets(&sets)]),
                ("frames", Vec::new())
            ]
        );
        assert!(
            AgentChannelState::default().parts().iter().all(|part| match part {
                Part::Kept { load, .. } => load.is_empty(),
                Part::Chain { .. } => true,
            }),
            "between turns none"
        );
    }

    /// Values kept by digest are written by those added and loaded those named, with nothing to
    /// store; a value not of its kind is refused.
    #[test]
    fn kept_values_are_loaded_as_they_were_written() {
        let mut state = AgentChannelState::default();
        state.record.keep_prompt(MessageRole::System, "system".to_string(), PromptAt::Start, None);
        let written = KeptPart::added(&state.record.prompts).unwrap();
        assert_eq!(written.len(), 1);
        KeptPart::mark_stored(&mut state.record.prompts);
        assert!(KeptPart::added(&state.record.prompts).unwrap().is_empty(), "marked stored");

        let mut loaded = AgentChannelState::default();
        KeptPart::load(&mut loaded.record.prompts, written.iter().cloned().collect()).unwrap();
        let (digest, _) = &written[0];
        assert_eq!(loaded.record.prompts.get(digest).map(String::as_str), Some("system"));
        assert!(loaded.record.prompts.changes().is_empty(), "nothing to store");
        let not_tools = written.into_iter().collect();
        assert!(
            KeptPart::load(&mut loaded.record.offered_tools, not_tools).is_err(),
            "not of its kind"
        );
    }
}
