//! What goes with an entity unconditionally, in the system's name: its dependents.
//!
//! A dependent is something of its own that an owner keeps for an entity, such as a state store
//! an agent's states, or the live controllers of this instance. It follows the entity's deletion
//! and restoring, and is purged as the entity is purged, or discarded as the entity made a moment
//! ago is discarded. Each is a `Dependent` of the kind, which the `Lifecycle`
//! of the kind holds and calls in the order it was given them.

use async_trait::async_trait;
use caelumora_domain::store::{StoreResult, Stored};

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
