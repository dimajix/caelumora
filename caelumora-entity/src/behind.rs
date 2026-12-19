//! What is kept behind an entity, which goes with it (issues 518, 607, 639): removed by whoever
//! keeps it when the entity is purged, or discarded as it was made a moment ago - an agent's state
//! by the state store, a workspace's place by its storages, an agent's memory by the plugin that
//! keeps it.
//!
//! Each keeper is a `KeptBehind` of the kind, which the `Lifecycle` of the kind holds and calls, in
//! the order it was given them.

use async_trait::async_trait;
use caelumora_domain::store::{StoreResult, Stored};

/// What a keeper keeps behind the entities of kind `T`: removed as one is purged, or discarded as
/// it was made a moment ago, by the `Lifecycle` of the kind.
#[async_trait]
pub trait KeptBehind<T: Stored>: Send + Sync {
    /// Removes what it keeps behind `entity`, whose purge is begun - or which is discarded -: if it
    /// fails, the entity stays deleted, its purge begun, and the next purge calls it again. Nothing
    /// to remove is no error.
    ///
    /// # Errors
    /// Whatever its store reports; as `StoreError::Backend` a failure of what else it keeps - a
    /// storage that is gone or fails.
    async fn remove_behind(&self, entity: &T) -> StoreResult<()>;
}
