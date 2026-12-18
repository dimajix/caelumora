//! The stores, as their clients see them.

use domain::store::{StoreError, Stored};
use std::{
    collections::HashMap,
    mem,
    sync::{Mutex, PoisonError},
};

/// The documents of one kind.
pub struct Store<T: Stored> {
    documents: Mutex<HashMap<T::Id, T>>,
}

impl<T: Stored> Default for Store<T> {
    fn default() -> Self {
        Store { documents: Mutex::new(HashMap::new()) }
    }
}

impl<T: Stored> Store<T> {
    /// An empty store.
    pub fn new() -> Store<T> {
        Store::default()
    }

    /// The document of the id.
    ///
    /// # Errors
    /// `NotFound` where none is stored.
    pub fn load(&self, id: T::Id) -> Result<T, StoreError> {
        let documents = self.documents.lock().unwrap_or_else(PoisonError::into_inner);
        documents.get(&id).cloned().ok_or_else(|| not_found::<T>(id))
    }

    /// Stores a new document.
    ///
    /// # Errors
    /// `Exists` where one of its id is stored.
    pub fn insert(&self, document: T) -> Result<(), StoreError> {
        let mut documents = self.documents.lock().unwrap_or_else(PoisonError::into_inner);
        let id = document.id();
        if documents.contains_key(&id) {
            return Err(StoreError::Exists { id: id.to_string() });
        }
        documents.insert(id, document);
        Ok(())
    }

    /// Replaces a stored document, and answers it as it was.
    ///
    /// # Errors
    /// `NotFound` where none of its id is stored.
    pub fn replace(&self, document: T) -> Result<T, StoreError> {
        let mut documents = self.documents.lock().unwrap_or_else(PoisonError::into_inner);
        let id = document.id();
        match documents.get_mut(&id) {
            Some(stored) => Ok(mem::replace(stored, document)),
            None => Err(not_found::<T>(id)),
        }
    }

    /// Removes the document of the id, if there is one.
    pub fn remove(&self, id: T::Id) -> Option<T> {
        self.documents.lock().unwrap_or_else(PoisonError::into_inner).remove(&id)
    }

    /// The documents that meet the condition.
    pub fn find(&self, condition: impl Fn(&T) -> bool) -> Vec<T> {
        let documents = self.documents.lock().unwrap_or_else(PoisonError::into_inner);
        documents.values().filter(|document| condition(document)).cloned().collect()
    }
}

fn not_found<T: Stored>(id: T::Id) -> StoreError {
    StoreError::NotFound { id: id.to_string() }
}
