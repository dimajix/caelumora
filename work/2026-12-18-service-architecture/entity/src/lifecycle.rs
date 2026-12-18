//! The lifecycle of a kind's documents: made and removed by its one owner, generic over the kind.

use domain::store::{StoreError, Stored};
use std::sync::Arc;
use store::api::Store;

/// What makes and deletes the documents of a kind; the service of the kind holds it.
pub struct Lifecycle<T: Stored> {
    store: Arc<Store<T>>,
}

impl<T: Stored> Lifecycle<T> {
    /// The lifecycle of the documents in the store.
    pub fn new(store: Arc<Store<T>>) -> Lifecycle<T> {
        Lifecycle { store }
    }

    /// Makes the document, and answers its id.
    ///
    /// # Errors
    /// `Exists` where one of its id is stored.
    pub fn create(&self, document: T) -> Result<T::Id, StoreError> {
        let id = document.id();
        self.store.insert(document)?;
        Ok(id)
    }

    /// Deletes the document of the id, and answers it, for an undo to put back; `None` where there
    /// is none.
    pub fn delete(&self, id: T::Id) -> Option<T> {
        self.store.remove(id)
    }

    /// The store its documents lie in, for the service's own reads.
    pub fn store(&self) -> &Arc<Store<T>> {
        &self.store
    }
}
