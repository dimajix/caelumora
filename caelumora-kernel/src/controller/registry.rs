//! `LiveRegistry`: the objects of one kind this instance holds live and shares among all that use
//! them, by id (issues 121, 406, 467, 658).
//!
//! An object is held weakly: whoever uses it - an actor, a running session, a view - keeps it
//! alive, and one nobody uses any more is loaded again the next time it is asked for. However many
//! ask for it at the same time, it is loaded once: the registry stays locked while it is loaded.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, Weak};
use tokio::sync::Mutex;

/// The objects of one kind this instance holds live and shares among all that use them, by id: a
/// controller of a session, a channel, an agent, a user, a workspace or a project, of a channel's
/// state or a user's in a channel, or a personality as it lives.
#[derive(Debug)]
pub(super) struct LiveRegistry<K, L> {
    objects: Mutex<HashMap<K, Weak<L>>>,
}

impl<K, L> Default for LiveRegistry<K, L> {
    fn default() -> Self {
        Self { objects: Mutex::default() }
    }
}

impl<K: Clone + Eq + Hash, L> LiveRegistry<K, L> {
    /// The object of `id` that lives, or the one `load` makes - the registry held meanwhile, so
    /// that it is made once however many ask at the same time. The entries of objects nobody holds
    /// any more are dropped as a new one is kept.
    ///
    /// # Errors
    /// What `load` fails with; nothing is kept then.
    pub(super) async fn get_or_load<E, F>(
        &self,
        id: K,
        load: impl FnOnce() -> F,
    ) -> Result<Arc<L>, E>
    where
        F: Future<Output = Result<L, E>>,
    {
        let mut objects = self.objects.lock().await;
        if let Some(live) = objects.get(&id).and_then(Weak::upgrade) {
            return Ok(live);
        }
        let live = Arc::new(load().await?);
        objects.retain(|_, object| object.strong_count() > 0);
        objects.insert(id, Arc::downgrade(&live));
        Ok(live)
    }

    /// The object of `id` with what `read` reads of it anew - taken in by the one that lives
    /// (`renew`), or made of it (`make`) -, for an object that follows no change and is read anew
    /// whenever it is asked for (`LivePersonality`). Read with the registry held, so that what is
    /// read is taken in in the order it was read.
    ///
    /// # Errors
    /// What `read` fails with; the object that lives is then unchanged, and none is made.
    pub(super) async fn read_anew<V, E>(
        &self,
        id: K,
        read: impl Future<Output = Result<V, E>>,
        make: impl FnOnce(V) -> L,
        renew: impl FnOnce(&L, V),
    ) -> Result<Arc<L>, E> {
        let mut objects = self.objects.lock().await;
        let value = read.await?;
        if let Some(live) = objects.get(&id).and_then(Weak::upgrade) {
            renew(&live, value);
            return Ok(live);
        }
        let live = Arc::new(make(value));
        objects.retain(|_, object| object.strong_count() > 0);
        objects.insert(id, Arc::downgrade(&live));
        Ok(live)
    }

    /// The object of `id`, if one lives; the registry is not held once it is found.
    pub(super) async fn live(&self, id: &K) -> Option<Arc<L>> {
        self.objects.lock().await.get(id).and_then(Weak::upgrade)
    }

    /// Every object that lives; the registry is not held while they are used.
    pub(super) async fn all_live(&self) -> Vec<Arc<L>> {
        self.objects.lock().await.values().filter_map(Weak::upgrade).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::task;

    /// An object is loaded once while it lives, however many ask at the same time - the second
    /// asking while the first is loading -, and loaded again once nobody holds it.
    #[tokio::test]
    async fn an_object_is_loaded_once_while_it_lives() {
        let registry = LiveRegistry::<u32, String>::default();
        let loads = AtomicUsize::new(0);
        let load = || async {
            task::yield_now().await;
            loads.fetch_add(1, Ordering::SeqCst);
            Ok::<_, Infallible>("live".to_string())
        };

        let (first, second) =
            tokio::join!(registry.get_or_load(1, load), registry.get_or_load(1, load));
        let (first, second) = (first.unwrap(), second.unwrap());
        assert!(Arc::ptr_eq(&first, &second), "both are given the one that lives");
        assert_eq!(loads.load(Ordering::SeqCst), 1, "loaded once");
        assert!(registry.live(&1).await.is_some(), "found while it lives");
        assert_eq!(registry.all_live().await.len(), 1);

        drop((first, second));
        assert!(registry.live(&1).await.is_none(), "gone once nobody holds it");
        registry.get_or_load(1, load).await.unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 2, "and loaded again");
    }

    /// What fails to load is not kept.
    #[tokio::test]
    async fn what_fails_to_load_is_not_kept() {
        let registry = LiveRegistry::<u32, String>::default();
        let failed = registry.get_or_load(1, || async { Err::<String, _>("gone") }).await;
        assert_eq!(failed.unwrap_err(), "gone");
        assert!(registry.live(&1).await.is_none());
    }

    /// What is read anew is taken in by the object that lives, or made into one, in the order it
    /// was read.
    #[tokio::test]
    async fn what_is_read_anew_is_taken_in_by_the_one_that_lives() {
        let registry = LiveRegistry::<u32, Mutex<u32>>::default();
        let renew = |live: &Mutex<u32>, read: u32| *live.try_lock().unwrap() = read;
        let read = |value: u32| async move { Ok::<_, Infallible>(value) };

        let made = registry.read_anew(1, read(1), Mutex::new, renew).await.unwrap();
        let renewed = registry.read_anew(1, read(2), Mutex::new, renew).await.unwrap();
        assert!(Arc::ptr_eq(&made, &renewed), "the one that lives takes it in");
        assert_eq!(*renewed.lock().await, 2, "as read last");
    }
}
