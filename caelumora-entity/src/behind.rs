//! What is kept behind an entity and goes with it: removed by its keeper when the entity is purged,
//! or discarded when it was made a moment ago.
//!
//! A keeper keeps something of its own behind an entity, such as a state store an agent's state.
//! Each keeper is a `KeptBehind` of the kind, which the `Lifecycle` of the kind holds and calls in
//! the order it was given them.

use async_trait::async_trait;
use caelumora_domain::store::{StoreResult, Stored};

/// What a keeper keeps behind the entities of kind `T`.
///
/// The `Lifecycle` of the kind removes it as an entity is purged, or discards it as an entity made
/// a moment ago is discarded.
#[async_trait]
pub trait KeptBehind<T: Stored>: Send + Sync {
    /// Removes what it keeps behind `entity`, whose purge has begun or which is discarded.
    ///
    /// Nothing to remove is no error. If it fails, the entity stays deleted with its purge begun,
    /// and the next purge calls it again.
    ///
    /// # Errors
    /// Whatever its store reports, and `StoreError::Backend` for a failure of what else it keeps,
    /// such as a storage that is gone or fails.
    async fn remove_behind(&self, entity: &T) -> StoreResult<()>;
}
