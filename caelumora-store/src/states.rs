//! How a state is put and read by what it declares (issue 657), the same for every backend that
//! keeps the states by their core (`StateStore::declared`): a put gathers what each part added and
//! what the chains fold of their new nodes, writes it with the document in one `write`, and marks
//! the state and its parts stored once that returned; a get replays the journal onto the snapshot
//! and loads every part as far as the state holds it.

use crate::{StateStore, StateWrite};
use caelumora_domain::chain::Node;
use caelumora_domain::store::state::{Part, State, StateKey, StateKind};
use caelumora_domain::store::{StoreError, StoreResult};
use serde::Serialize;
use serde_json::Value;

/// The state of kind `S` stored under `key`, with its parts as far as it holds them; `None` if none
/// is.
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
                    let end = store.chain(S::KIND, key, name)?.end().await?;
                    let new: Vec<Node<Value>> = added
                        .nodes
                        .iter()
                        .filter(|(node, _)| node.seq >= end)
                        .map(|(node, _)| node.clone())
                        .collect();
                    if !new.is_empty() {
                        let about = fold.changes(&new).map_err(|e| failed(S::KIND, key, &e))?;
                        let items = store.items(S::KIND, key, name, about.as_deref()).await?;
                        let document = store.folded(S::KIND, key, name).await?;
                        let taken = fold
                            .take(items, document, &new)
                            .map_err(|e| failed(S::KIND, key, &e))?;
                        folded.push((name, taken));
                    }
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
