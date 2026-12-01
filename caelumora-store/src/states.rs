//! How a state is put and read by what it declares (issue 657), the same for every backend that
//! keeps the states by their core (`StateStore::declared`): a put gathers what each part added and
//! what the chains fold of their new nodes, writes it with the document in one `write`, and marks
//! the state and its parts stored once that returned; a get replays the journal onto the snapshot
//! and loads every part as far as the state holds it.

use crate::{FoldedDocument, FoldedWrite, StateStore, StateWrite};
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::store::state::{AddedNodes, Fold, Part, State, StateKey, StateKind};
use caelumora_domain::store::{StoreError, StoreResult};
use serde::Serialize;
use serde_json::Value;
use tracing::warn;

/// The state of kind `S` stored under `key`, with its parts as far as it holds them; `None` if none
/// is. A chain a crash left folded short is folded anew first (`fold_on`), so that what reads its
/// fold after the state was loaded - who takes part in a channel, as its loop starts - reads it
/// whole.
///
/// # Errors
/// What reading it fails with; `Backend` if what is kept is not such a state.
pub(crate) async fn get<S: State>(store: &dyn StateStore, key: S::Key) -> StoreResult<Option<S>> {
    let key = key.into();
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
    for part in state.parts() {
        match part {
            Part::Chain { name, mut chain } => {
                if let Some(fold) = chain.fold() {
                    fold_on(store, S::KIND, key, name, fold).await?;
                }
                let loaded = chain.load(&*store.chain(S::KIND, key, name)?).await;
                loaded.map_err(|e| failed(S::KIND, key, &format!("its {name}: {e}")))?;
            }
            Part::Kept { name, kept, load } => {
                let values = store.kept(S::KIND, key, name, &load).await?;
                kept.load(values).map_err(|e| failed(S::KIND, key, &format!("its {name}: {e}")))?;
            }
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
                let added = values.added().map_err(|e| failed(S::KIND, key, &e))?;
                if !added.is_empty() {
                    kept.push((name, added));
                }
            }
            Part::Chain { name, chain } => {
                let Some(added) = chain.added().map_err(|e| failed(S::KIND, key, &e))? else {
                    continue;
                };
                if let Some(fold) = chain.fold() {
                    let taken = fold_new(store, S::KIND, key, name, fold, &added).await?;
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

/// Folds the chain `chain` of the state `key` of `kind` anew by `fold` if a crash left it folded
/// short - not up to its end -, which a store that writes no transaction may.
///
/// # Errors
/// What reading or folding anew fails with.
async fn fold_on(
    store: &dyn StateStore,
    kind: StateKind,
    key: StateKey,
    chain: &'static str,
    fold: &dyn Fold,
) -> StoreResult<()> {
    let end = store.chain(kind, key, chain)?.end().await?;
    let folded = store.folded(kind, key, chain).await?;
    if folded.map_or(Position::START, |kept| kept.end) < end {
        warn!("The {chain} of {key} is folded short of its end, {end}; it is folded anew");
        store.refold(kind, key, chain, fold).await?;
    }
    Ok(())
}

/// What `fold` folds of the chain `chain` of the state `key` of `kind`, from where it is folded up
/// to on: the nodes kept past it - what a crash left unfolded - and those of `added` new to the
/// store; `None` if there are none.
///
/// # Errors
/// What reading what is kept fails with; `Backend` if a node is not of the chain's kind.
async fn fold_new(
    store: &dyn StateStore,
    kind: StateKind,
    key: StateKey,
    chain: &'static str,
    fold: &dyn Fold,
    added: &AddedNodes,
) -> StoreResult<Option<FoldedWrite>> {
    let kept = store.chain(kind, key, chain)?;
    let end = kept.end().await?;
    let document = store.folded(kind, key, chain).await?;
    let from = document.as_ref().map_or(Position::START, |kept| kept.end).min(end);
    let mut new = kept.nodes(from..end, Order::OldestFirst, None).await?;
    new.extend(
        added.nodes.iter().filter(|(node, _)| node.seq >= end).map(|(node, _)| node.clone()),
    );
    if new.is_empty() {
        return Ok(None);
    }
    let about = fold.changes(&new).map_err(|e| failed(kind, key, &e))?;
    let items = store.items(kind, key, chain, about.as_deref()).await?;
    let document = document.map(|kept| kept.document);
    let folded = fold.take(items, document, &new).map_err(|e| failed(kind, key, &e))?;
    let end = new.last().map_or(from, |node| node.seq.next());
    let document = FoldedDocument { document: folded.document, end };
    Ok(Some(FoldedWrite { items: folded.items, document }))
}

/// What folding the chain `chain` of the state `key` of `kind` anew by `fold` makes of `nodes` -
/// every node of it, in the order of their positions -, folded up to after the last of them: what
/// a backend puts in place of everything folded of it (`StateStore::refold`), under its lock or
/// in its transaction.
///
/// # Errors
/// `Backend` if a node is not of the chain's kind.
pub fn fold_anew(
    kind: StateKind,
    key: StateKey,
    chain: &str,
    fold: &dyn Fold,
    nodes: &[Node<Value>],
) -> StoreResult<FoldedWrite> {
    let anew = fold.of(nodes).map_err(|e| failed(kind, key, &format!("its {chain}: {e}")))?;
    let end = nodes.last().map_or(Position::START, |node| node.seq.next());
    let document = FoldedDocument { document: anew.document, end };
    Ok(FoldedWrite { items: anew.items, document })
}

/// `value` as it is written of the state `key` of `kind`.
fn written<T: Serialize + ?Sized>(kind: StateKind, key: StateKey, value: &T) -> StoreResult<Value> {
    serde_json::to_value(value).map_err(|e| failed(kind, key, &e.to_string()))
}

/// The failure of the state `key` of `kind` that `what` tells.
fn failed(kind: StateKind, key: StateKey, what: &str) -> StoreError {
    StoreError::Backend(format!("the {kind} of {key}: {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StoredDocument;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::message::MessageId;
    use caelumora_domain::store::Journaled;
    use caelumora_domain::user::{ReadMark, UserChannelState, UserId};

    /// A core that keeps one document, as a store with a journal gives it back.
    #[derive(Debug)]
    struct Journaling(StoredDocument);

    #[async_trait]
    impl StateStore for Journaling {
        fn declared(&self) -> bool {
            true
        }

        async fn document(
            &self,
            _kind: StateKind,
            _key: StateKey,
        ) -> StoreResult<Option<StoredDocument>> {
            Ok(Some(self.0.clone()))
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
        let store = Journaling(StoredDocument { snapshot, journal });
        let read = get::<UserChannelState>(&store, (user, channel)).await.unwrap();
        assert_eq!(read.expect("stored").read_in(line), Some(later), "the journal replayed");

        let torn = Journaling(StoredDocument {
            snapshot: serde_json::to_value(UserChannelState::default()).unwrap(),
            journal: vec![serde_json::json!({ "no": "changes" })],
        });
        let refused = get::<UserChannelState>(&torn, (user, channel)).await;
        assert!(matches!(refused, Err(StoreError::Backend(_))), "{refused:?}");
    }
}
