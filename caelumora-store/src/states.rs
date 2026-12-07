//! How a state is put and read by what it declares (issue 657), the same for every backend, over
//! the core of the `StateStore`: a put gathers what each part added and what the chains fold of
//! their new nodes, writes it with the document in one `write`, and marks the state and its parts
//! stored once that returned; a get replays the journal onto the snapshot (`get_document`) and
//! loads every part as far as the state holds it, a chain with what its fold keeps of it.

use crate::{FoldedDocument, FoldedWrite, StateStore, StateWrite};
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::message::MessageId;
use caelumora_domain::store::state::{AddedNodes, Fold, Part, PartKey, State, StateKey, StateKind};
use caelumora_domain::store::{StoreError, StoreResult};
use serde::Serialize;
use serde_json::Value;
use tracing::warn;

/// The state of kind `S` stored under `key`, with its parts as far as it holds them; `None` if none
/// is. A chain a crash left folded short is folded anew first (`fold_on`), so that its holder takes
/// in what its fold keeps of it whole (`ChainPart::take_folded`) - who takes part in a channel, as
/// its loop starts -, and so does what reads the fold after the state was loaded; one whose fold
/// its holder cannot take in is folded anew too, from the chain it is folded of.
///
/// # Errors
/// What reading it fails with; `Unreadable` if what is kept is not such a state.
pub(crate) async fn get<S: State>(store: &dyn StateStore, key: S::Key) -> StoreResult<Option<S>> {
    let key = key.into();
    let Some(mut state) = replayed::<S>(store, key).await? else { return Ok(None) };
    for part in state.parts() {
        match part {
            Part::Chain { name, mut chain } => {
                let part = PartKey::new(S::KIND, key, name);
                if let Some(fold) = chain.fold() {
                    let folded = fold_on(store, part, fold).await?;
                    if let Err(e) = chain.take_folded(folded.map(|folded| folded.document)) {
                        // What is folded is of the chain, which is folded anew.
                        warn!("What {part} folds cannot be taken in; it is folded anew: {e}");
                        if let Some(fold) = chain.fold() {
                            store.refold(part, fold).await?;
                        }
                        let folded = store.folded(part).await?.map(|folded| folded.document);
                        let taken = chain.take_folded(folded);
                        taken
                            .map_err(|e| StoreError::Unreadable { what: format!("{part}: {e}") })?;
                    }
                }
                let loaded = chain.load(&*store.chain(part)).await;
                loaded.map_err(|e| of_part(part, e))?;
            }
            Part::Kept { name, kept, load } => {
                let part = PartKey::new(S::KIND, key, name);
                let values = store.kept(part, &load).await?;
                kept.load(values)
                    .map_err(|e| StoreError::Unreadable { what: format!("{part}: {e}") })?;
            }
        }
    }
    Ok(Some(state))
}

/// The state of kind `S` stored under `key` as its document holds it, its journal replayed onto
/// its snapshot (`replayed`), and what the folds of its chains keep of them as far as they are
/// folded (`ChainPart::take_folded`) - no node loaded, nothing folded anew; `None` if none is.
///
/// # Errors
/// What reading it fails with; `Unreadable` if what is kept is not such a state.
pub(crate) async fn get_document<S: State>(
    store: &dyn StateStore,
    key: StateKey,
) -> StoreResult<Option<S>> {
    let Some(mut state) = replayed::<S>(store, key).await? else { return Ok(None) };
    for part in state.parts() {
        let Part::Chain { name, mut chain } = part else { continue };
        if chain.fold().is_none() {
            continue;
        }
        let part = PartKey::new(S::KIND, key, name);
        let folded = store.folded(part).await?.map(|folded| folded.document);
        let taken = chain.take_folded(folded);
        taken.map_err(|e| StoreError::Unreadable { what: format!("{part}: {e}") })?;
    }
    Ok(Some(state))
}

/// The state of kind `S` stored under `key` as its document holds it, its journal replayed onto
/// its snapshot; `None` if none is.
///
/// # Errors
/// What reading it fails with; `Unreadable` if what is kept is not such a state.
async fn replayed<S: State>(store: &dyn StateStore, key: StateKey) -> StoreResult<Option<S>> {
    let Some(stored) = store.document(S::KIND, key).await? else { return Ok(None) };
    let mut state: S = serde_json::from_value(stored.snapshot)
        .map_err(|e| failed(S::KIND, key, &format!("its document: {e}")))?;
    for (at, line) in stored.journal.into_iter().enumerate() {
        let changes: Vec<S::Change> = serde_json::from_value(line)
            .map_err(|e| failed(S::KIND, key, &format!("line {} of its journal: {e}", at + 1)))?;
        for change in changes {
            state.apply(change).map_err(|e| {
                failed(S::KIND, key, &format!("line {} of its journal does not fit: {e}", at + 1))
            })?;
        }
    }
    Ok(Some(state))
}

/// Stores `state` under `key`: what each part added, what each chain folds of its nodes new to the
/// store, and the document, in one `write`; marks it and its parts stored once that returned.
///
/// # Errors
/// What reading what a chain folds, or writing, fails with; `Backend` if a part or the document
/// cannot be written. Nothing is marked then.
pub(crate) async fn put<S: State>(
    store: &dyn StateStore,
    key: S::Key,
    state: &mut S,
) -> StoreResult<()> {
    let key = key.into();
    let mut kept = Vec::new();
    let mut chains = Vec::new();
    let mut folded = Vec::new();
    let under_way = state.has_work_under_way();
    for part in state.parts() {
        match part {
            Part::Kept { name, kept: values, .. } => {
                let part = PartKey::new(S::KIND, key, name);
                let added =
                    values.added().map_err(|e| StoreError::Backend(format!("{part}: {e}")))?;
                if !added.is_empty() {
                    kept.push((name, added));
                }
            }
            Part::Chain { name, chain } => {
                let part = PartKey::new(S::KIND, key, name);
                let added =
                    chain.added().map_err(|e| StoreError::Backend(format!("{part}: {e}")))?;
                let Some(added) = added else { continue };
                if let Some(fold) = chain.fold() {
                    let taken = fold_new(store, part, fold, &added).await?;
                    folded.extend(taken.map(|taken| (name, taken)));
                }
                chains.push((name, added));
            }
        }
    }
    let write = StateWrite {
        document: written(S::KIND, key, &*state)?,
        changes: written(S::KIND, key, &state.changes())?,
        under_way,
        kept,
        chains,
        folded,
    };
    store.write(S::KIND, key, write).await?;
    for part in state.parts() {
        match part {
            Part::Kept { kept, .. } => kept.mark_stored(),
            Part::Chain { mut chain, .. } => chain.mark_stored(),
        }
    }
    state.mark_stored();
    Ok(())
}

/// Folds the chain `chain` anew by `fold` if a crash left it folded short - not up to its end -,
/// which a store that writes no transaction may: what its fold keeps of it then, up to its end;
/// `None` if nothing is folded of it.
///
/// # Errors
/// What reading or folding anew fails with.
async fn fold_on(
    store: &dyn StateStore,
    chain: PartKey,
    fold: &dyn Fold,
) -> StoreResult<Option<FoldedDocument>> {
    let end = store.chain(chain).end().await?;
    let folded = store.folded(chain).await?;
    if folded.as_ref().map_or(Position::START, |kept| kept.end) >= end {
        return Ok(folded);
    }
    warn!("{chain} is folded short of its end, {end}; it is folded anew");
    store.refold(chain, fold).await?;
    store.folded(chain).await
}

/// What `fold` folds of the chain `chain`, from where it is folded up to on: the nodes kept past
/// it - what a crash left unfolded - and those of `added` new to the store; `None` if there are
/// none.
///
/// # Errors
/// What reading what is kept fails with; `Backend` if a node is not of the chain's kind.
async fn fold_new(
    store: &dyn StateStore,
    chain: PartKey,
    fold: &dyn Fold,
    added: &AddedNodes,
) -> StoreResult<Option<FoldedWrite>> {
    let kept = store.chain(chain);
    let end = kept.end().await?;
    let document = store.folded(chain).await?;
    let from = document.as_ref().map_or(Position::START, |kept| kept.end).min(end);
    let mut new = kept.nodes(from..end, Order::OldestFirst, None).await?;
    new.extend(
        added.nodes.iter().filter(|(node, _)| node.seq >= end).map(|(node, _)| node.clone()),
    );
    if new.is_empty() {
        return Ok(None);
    }
    let about = fold.changes(&new).map_err(|e| unreadable(chain, &e))?;
    let items = store.items(chain, about.as_deref()).await?;
    let document = document.map(|kept| kept.document);
    let folded = fold.take(items, document, &new).map_err(|e| unreadable(chain, &e))?;
    let end = new.last().map_or(from, |node| node.seq.next());
    let document = FoldedDocument { document: folded.document, end };
    Ok(Some(FoldedWrite { items: folded.items, document }))
}

/// The nodes of `added` - what the chain `chain` added since it was stored, each with the message
/// it is about - that a store keeping it up to the position `end` takes in: those from
/// `end` on, each right after the last. A node before `end` is there already - stored by a put its
/// holder did not learn had succeeded - and stays as it is, since a node never changes once stored
/// (issue 394). A store keeps a chain by position, not as a `Transcript`, which makes a digest
/// unique: a transcript dedupes only within what it holds, and the store keeps both.
///
/// # Errors
/// `Backend` if a node lies past the one after the last.
pub fn new_nodes(
    chain: PartKey,
    end: Position,
    added: Vec<(Node<Value>, Option<MessageId>)>,
) -> StoreResult<Vec<(Node<Value>, Option<MessageId>)>> {
    let new: Vec<_> = added.into_iter().filter(|(node, _)| node.seq >= end).collect();
    let mut next = end;
    for (node, _) in &new {
        if node.seq != next {
            return Err(StoreError::Backend(format!(
                "what {chain} added does not fit: an entry at position {} after the one after \
                 the last, {next}",
                node.seq
            )));
        }
        next = next.next();
    }
    Ok(new)
}

/// What folding the chain `chain` anew by `fold` makes of `nodes` -
/// every node of it, in the order of their positions -, folded up to after the last of them: what
/// a backend puts in place of everything folded of it (`StateStore::refold`), under its lock or
/// in its transaction.
///
/// # Errors
/// `Unreadable` if a node is not of the chain's kind.
pub fn fold_anew(
    chain: PartKey,
    fold: &dyn Fold,
    nodes: &[Node<Value>],
) -> StoreResult<FoldedWrite> {
    let anew = fold.of(nodes).map_err(|e| unreadable(chain, &e))?;
    let end = nodes.last().map_or(Position::START, |node| node.seq.next());
    let document = FoldedDocument { document: anew.document, end };
    Ok(FoldedWrite { items: anew.items, document })
}

/// `value` as it is written of the state `key` of `kind`; `Backend` if it cannot be, as a write
/// that fails.
fn written<T: Serialize + ?Sized>(kind: StateKind, key: StateKey, value: &T) -> StoreResult<Value> {
    let failed = |e: serde_json::Error| StoreError::Backend(format!("the {kind} of {key}: {e}"));
    serde_json::to_value(value).map_err(failed)
}

/// That what is kept of the chain `chain` cannot be read, as `why` tells: a node not of its kind,
/// or what is folded of it.
fn unreadable(chain: PartKey, why: &str) -> StoreError {
    StoreError::Unreadable { what: format!("{chain}: {why}") }
}

/// `error` of reading the part `part`, naming it: what cannot be read stays `Unreadable`, a store
/// that failed `Backend`.
fn of_part(part: PartKey, error: StoreError) -> StoreError {
    match error {
        StoreError::Unreadable { what } => {
            StoreError::Unreadable { what: format!("{part}: {what}") }
        }
        StoreError::Backend(what) => StoreError::Backend(format!("{part}: {what}")),
        error => error,
    }
}

/// What is kept of the state `key` of `kind` that cannot be read, as `what` tells.
fn failed(kind: StateKind, key: StateKey, what: &str) -> StoreError {
    StoreError::Unreadable { what: format!("the {kind} of {key}: {what}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JournaledDocument;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::digest::Digest;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::query::{FieldPath, Filter};
    use caelumora_domain::store::state::ChainReader;
    use caelumora_domain::store::Journaled;
    use caelumora_domain::user::{ReadMark, UserChannelState, UserId};
    use serde_json::Value;
    use std::collections::BTreeMap;
    use std::ops::Range;

    /// A core that keeps one document, as a store with a journal gives it back.
    #[derive(Debug)]
    struct Journaling(JournaledDocument);

    #[async_trait]
    impl StateStore for Journaling {
        async fn document(
            &self,
            _kind: StateKind,
            _key: StateKey,
        ) -> StoreResult<Option<JournaledDocument>> {
            Ok(Some(self.0.clone()))
        }

        async fn write(&self, _kind: StateKind, _key: StateKey, _: StateWrite) -> StoreResult<()> {
            Err(StoreError::Backend("a document alone is kept here".to_string()))
        }

        fn chain(&self, _chain: PartKey) -> Box<dyn ChainReader + '_> {
            unreachable!("a state without parts is read without a chain")
        }

        async fn kept(
            &self,
            _part: PartKey,
            _digests: &[Digest],
        ) -> StoreResult<BTreeMap<Digest, Value>> {
            Ok(BTreeMap::new())
        }

        async fn items(
            &self,
            _chain: PartKey,
            _about: Option<&[MessageId]>,
        ) -> StoreResult<Vec<(Position, Value)>> {
            Ok(Vec::new())
        }

        async fn items_before(
            &self,
            _chain: PartKey,
            _range: Range<Position>,
            _filter: Option<&Filter<FieldPath>>,
            _limit: usize,
        ) -> StoreResult<Vec<(Position, Value)>> {
            Ok(Vec::new())
        }

        async fn folded(&self, _chain: PartKey) -> StoreResult<Option<FoldedDocument>> {
            Ok(None)
        }

        async fn refold(&self, _chain: PartKey, _fold: &dyn Fold) -> StoreResult<()> {
            Ok(())
        }

        async fn under_way(&self, _kind: StateKind) -> StoreResult<Vec<ChannelId>> {
            Ok(Vec::new())
        }

        async fn delete_channel(&self, _channel: ChannelId) -> StoreResult<()> {
            Ok(())
        }

        async fn delete_held_by(&self, _holder: ActorId) -> StoreResult<()> {
            Ok(())
        }
    }

    /// A store takes in the nodes from where it keeps a chain up to on: one before is there
    /// already and stays as it is, one past the one after the last is refused.
    #[test]
    fn a_store_takes_in_the_nodes_from_its_end_on() {
        use caelumora_domain::chain::Node;
        use caelumora_domain::digest;
        let node = |seq: u64, label: &str| {
            let node = Node {
                seq: Position::new(seq),
                digest: digest::prompt(label),
                parent: None,
                entry: Value::from(label),
            };
            (node, None)
        };
        let end = Position::new(2);
        let chain = PartKey::new(StateKind::new("test"), ChannelId::new().into(), "chain");
        let added = new_nodes(chain, end, vec![node(1, "b"), node(2, "a"), node(3, "c")]);
        let seqs: Vec<_> = added.unwrap().iter().map(|(node, _)| node.seq.get()).collect();
        assert_eq!(seqs, [2, 3], "the one before its end there already");
        let refused = new_nodes(chain, end, vec![node(4, "c")]);
        assert!(matches!(refused, Err(StoreError::Backend(_))), "past the one after the last");
    }

    /// A state is read as its snapshot with every line of its journal replayed onto it, in order;
    /// a line that does not fit fails the read.
    #[tokio::test]
    async fn a_state_is_its_snapshot_with_its_journal_replayed() {
        let (user, channel) = (UserId::new(), ChannelId::new());
        let line = ThreadId::line(channel);
        let mark = |at: u64| ReadMark { position: Position::new(at), message: MessageId::new() };
        let mut state = UserChannelState::default();
        state.read_up_to(line, mark(7));
        let snapshot = serde_json::to_value(&state).unwrap();
        state.mark_stored();
        let later = mark(9);
        state.read_up_to(line, later);
        let journal = vec![serde_json::to_value(state.changes()).unwrap()];
        let store = Journaling(JournaledDocument { snapshot, journal });
        let read = get::<UserChannelState>(&store, (user, channel)).await.unwrap();
        assert_eq!(read.expect("stored").read_in(line), Some(later), "the journal replayed");

        let torn = Journaling(JournaledDocument {
            snapshot: serde_json::to_value(UserChannelState::default()).unwrap(),
            journal: vec![serde_json::json!({ "no": "changes" })],
        });
        let refused = get::<UserChannelState>(&torn, (user, channel)).await;
        assert!(matches!(refused, Err(StoreError::Unreadable { .. })), "{refused:?}");
    }

    /// A state's document is read alone, its journal replayed: a channel's state without its
    /// history, of which nothing is read - the core has no chain to give.
    #[tokio::test]
    async fn a_states_document_is_read_without_its_parts() {
        use caelumora_domain::channel::ChannelState;
        let channel = ChannelId::new();
        let snapshot = serde_json::to_value(ChannelState::new(channel)).unwrap();
        let store = Journaling(JournaledDocument { snapshot, journal: Vec::new() });
        let read = get_document::<ChannelState>(&store, channel.into()).await.unwrap();
        let read = read.expect("stored");
        assert!(read.is_open(ThreadId::line(channel)), "its document read");
        assert_eq!(read.history().end(), Position::START, "nothing of its history");
    }
}
