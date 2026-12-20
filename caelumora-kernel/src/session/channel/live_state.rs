//! `LiveState`: a state a controller is the one writer of, as it stands (issue 658), and the
//! `StateWriting` of a change of it.

use caelumora_domain::store::state::State;
use caelumora_domain::store::StoreResult;
use caelumora_store::StateStore;
use std::fmt::{self, Debug};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use tokio::sync::{Mutex, MutexGuard};

/// A state a controller is the one writer of in this instance, as it stands (issue 658): held in
/// memory, changed under its lock, and stored with what changed of it since it was stored last -
/// its journal and its parts (issue 657) -, as `LiveDocument` is for a document. The lock held
/// while a change is stored keeps the changes in the order they were made, and what the controller
/// announces of them too, which it does while it holds the `StateWriting`.
///
/// Unlike a `LiveDocument`, it is changed first and stored after, since what the store writes is
/// what changed of the state in memory; a change whose put fails stays, for its controller to
/// keep - stored with the next - or to set back. Its readers wait for a change under way, where a
/// document's read what was taken over; and the state store asks no permission: the controller's
/// methods ask what they need.
pub(super) struct LiveState<S: State> {
    key: S::Key,
    current: Mutex<S>,
    store: Arc<dyn StateStore>,
}

impl<S: State + Debug> Debug for LiveState<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveState").field("current", &self.current).finish_non_exhaustive()
    }
}

impl<S: State> LiveState<S>
where
    S::Key: Copy,
{
    /// `state`, which is kept under `key`, written to `store`.
    pub(super) fn new(key: S::Key, state: S, store: Arc<dyn StateStore>) -> Self {
        Self { key, current: Mutex::new(state), store }
    }

    /// What `read` reads of the state as it stands, waiting for a change under way.
    pub(super) async fn read<R>(&self, read: impl FnOnce(&S) -> R) -> R {
        read(&*self.current.lock().await)
    }

    /// Takes the state over as the store keeps it now, under the lock, so that no change of this
    /// instance comes between: for a state another process may have written while nobody here
    /// wrote it (issue 554), as `LiveDocument::take_stored` takes a document over. A state the
    /// store no longer keeps is left as it is held.
    ///
    /// # Errors
    /// Whatever the store reports; the state is unchanged then.
    pub(super) async fn take_stored(&self) -> StoreResult<()> {
        let mut current = self.current.lock().await;
        if let Some(stored) = self.store.get::<S>(self.key).await? {
            *current = stored;
        }
        Ok(())
    }

    /// Begins a change, under the lock until the `StateWriting` is dropped.
    pub(super) async fn write(&self) -> StateWriting<'_, S> {
        StateWriting { live: self, state: self.current.lock().await }
    }
}

/// A change of a `LiveState` under way, holding its lock: the state, to read and change
/// (`Deref`), then stored (`store`) - or left unstored, where the change changed nothing.
pub(super) struct StateWriting<'a, S: State> {
    live: &'a LiveState<S>,
    state: MutexGuard<'a, S>,
}

impl<S: State> StateWriting<'_, S>
where
    S::Key: Copy,
{
    /// Stores the state as it now stands (`StateStore::put`).
    ///
    /// # Errors
    /// Whatever the store reports. What was changed stays changed then, and is stored with the next
    /// change that is: the store marks nothing stored that it did not write.
    pub(super) async fn store(&mut self) -> StoreResult<()> {
        self.live.store.put(self.live.key, &mut *self.state).await
    }
}

impl<S: State> Deref for StateWriting<'_, S> {
    type Target = S;

    fn deref(&self) -> &S {
        &self.state
    }
}

impl<S: State> DerefMut for StateWriting<'_, S> {
    fn deref_mut(&mut self) -> &mut S {
        &mut self.state
    }
}
