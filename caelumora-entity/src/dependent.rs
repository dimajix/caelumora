//! What goes with an entity unconditionally, in the system's name: its dependents.
//!
//! A dependent is something of its own that an owner keeps for an entity, such as a state store
//! an agent's states, or the live controllers of this instance. It follows the entity's deletion
//! and restoring, and is purged as the entity is purged, or discarded as the entity made a moment
//! ago is discarded. Each is a `Dependent` of the kind, which the `Lifecycle`
//! of the kind holds and calls in the order it was given them.

use async_trait::async_trait;
use caelumora_domain::store::{StoreError, StoreResult, Stored};
use caelumora_microkernel::Binding;
use std::sync::Arc;
use tracing::warn;

/// What an owner keeps for each entity of kind `T`, which follows the entity's deletion and
/// restoring, and is purged with it.
///
/// The `Lifecycle` of the kind has it follow every deletion and restoring of an entity
/// (`follow_removal`), and purges it as an entity is purged, or as an entity made a moment ago is
/// discarded.
#[async_trait]
pub trait Dependent<T: Stored>: Send + Sync {
    /// Purges what it keeps for `entity`, whose purge has begun or which is discarded.
    ///
    /// Nothing to purge is no error. If it fails, the entity stays deleted with its purge begun,
    /// and the next purge calls it again.
    ///
    /// # Errors
    /// Whatever its store reports, and `StoreError::Backend` for a failure of what else it keeps,
    /// such as a storage that is gone or fails.
    async fn purge(&self, entity: &T) -> StoreResult<()>;

    /// Follows that `entity` was marked deleted or its mark taken away, once it is stored and
    /// before it is announced, so that whoever learns of it finds what is kept in step; one that
    /// cannot follow logs it.
    ///
    /// Nothing by default.
    async fn follow_removal(&self, _entity: &T::Id) {}
}

/// Dependents in a row, as one: each follows a deletion and a restoring, and they are purged one
/// after the other in their order, the first that fails ending the purge.
#[async_trait]
impl<T: Stored> Dependent<T> for Vec<Arc<dyn Dependent<T>>> {
    async fn purge(&self, entity: &T) -> StoreResult<()> {
        for dependent in self {
            dependent.purge(entity).await?;
        }
        Ok(())
    }

    async fn follow_removal(&self, entity: &T::Id) {
        for dependent in self {
            dependent.follow_removal(entity).await;
        }
    }
}

/// The dependent it is bound to, as a service binds another's (`Binding`). While it is bound to
/// nothing, it refuses a purge, which would leave behind what is kept for the entity.
#[async_trait]
impl<T: Stored> Dependent<T> for Binding<dyn Dependent<T>> {
    async fn purge(&self, entity: &T) -> StoreResult<()> {
        let Some(dependent) = self.get() else {
            let refused = format!("the dependents of {} are bound to nothing yet", T::KIND);
            return Err(StoreError::Backend(refused));
        };
        dependent.purge(entity).await
    }

    async fn follow_removal(&self, entity: &T::Id) {
        match self.get() {
            Some(dependent) => dependent.follow_removal(entity).await,
            None => warn!(kind = %T::KIND, "The dependents of a kind are bound to nothing yet"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::Personality;
    use std::sync::Mutex;

    /// A dependent that tells `seen` what it was asked, under its `name`, and fails its purges if
    /// it `fails`.
    struct Recorder {
        name: &'static str,
        fails: bool,
        seen: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait]
    impl Dependent<Personality> for Recorder {
        async fn purge(&self, _: &Personality) -> StoreResult<()> {
            self.seen.lock().unwrap().push(format!("purge {}", self.name));
            if self.fails {
                return Err(StoreError::Backend(format!("{} fails", self.name)));
            }
            Ok(())
        }

        async fn follow_removal(&self, _: &<Personality as Stored>::Id) {
            self.seen.lock().unwrap().push(format!("follow {}", self.name));
        }
    }

    /// Dependents `first` and `second` in a row, telling `seen`; the first fails if `fails`.
    fn row(fails: bool, seen: &Arc<Mutex<Vec<String>>>) -> Vec<Arc<dyn Dependent<Personality>>> {
        let first = Recorder { name: "first", fails, seen: Arc::clone(seen) };
        let second = Recorder { name: "second", fails: false, seen: Arc::clone(seen) };
        vec![Arc::new(first), Arc::new(second)]
    }

    /// Dependents in a row follow a removal and are purged one after the other, in their order.
    #[tokio::test]
    async fn dependents_in_a_row_follow_and_are_purged_in_their_order() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let dependents = row(false, &seen);
        let personality = make_personality("plain");

        dependents.follow_removal(&personality.id()).await;
        dependents.purge(&personality).await.unwrap();

        let told = seen.lock().unwrap().clone();
        let expected = ["follow first", "follow second", "purge first", "purge second"];
        assert_eq!(told, expected, "each in its order");
    }

    /// The first dependent that fails ends the purge of a row: those after it are not asked.
    #[tokio::test]
    async fn the_first_dependent_that_fails_ends_the_purge() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let dependents = row(true, &seen);

        let purged = dependents.purge(&make_personality("plain")).await;

        assert!(matches!(purged, Err(StoreError::Backend(_))), "its error: {purged:?}");
        assert_eq!(*seen.lock().unwrap(), ["purge first"], "the second is not asked");
    }

    /// Bound to nothing, the dependents refuse a purge, so that nothing kept for the entity is left
    /// behind as it goes.
    #[tokio::test]
    async fn unbound_dependents_refuse_a_purge() {
        let dependents = Binding::<dyn Dependent<Personality>>::default();

        let purged = dependents.purge(&make_personality("plain")).await;

        assert!(matches!(purged, Err(StoreError::Backend(_))), "refused: {purged:?}");
    }

    /// Bound, the dependents follow a removal and are purged as those they are bound to.
    #[tokio::test]
    async fn bound_dependents_are_those_they_are_bound_to() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let dependents = Binding::<dyn Dependent<Personality>>::default();
        dependents.bind(Arc::new(Recorder {
            name: "bound",
            fails: false,
            seen: Arc::clone(&seen),
        }));
        let personality = make_personality("plain");

        dependents.follow_removal(&personality.id()).await;
        dependents.purge(&personality).await.unwrap();

        assert_eq!(*seen.lock().unwrap(), ["follow bound", "purge bound"], "those bound to");
    }
}
