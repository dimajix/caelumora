//! An entity store of one kind, standing in for `caelumora_store::EntityStore`: documents marked
//! deleted with a removal, a purge begun before what lies behind goes, and the one rule of access
//! the prototype needs - the system, or the owner, may delete, restore and purge.

use crate::domain::{Ctx, Filter, Removal, StoreError, StoreResult, Stored};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

struct Entry<T> {
    document: T,
    removal: Option<Removal>,
    purging: bool,
}

/// The documents of kind `T`.
pub struct Store<T: Stored> {
    entries: Mutex<HashMap<T::Id, Entry<T>>>,
    /// Writes refused from now on, for a test of what fails (`fail_on`).
    failing: Mutex<Vec<&'static str>>,
}

impl<T: Stored> Default for Store<T> {
    fn default() -> Self {
        Self { entries: Mutex::new(HashMap::new()), failing: Mutex::new(Vec::new()) }
    }
}

fn may(ctx: Ctx, owner: Ctx) -> bool {
    ctx == Ctx::System || ctx == owner
}

impl<T: Stored> Store<T> {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Fails every write named `what` from now on - "create", "delete", "restore", "purge".
    pub fn fail_on(&self, what: &'static str) {
        self.failing.lock().unwrap_or_else(PoisonError::into_inner).push(what);
    }

    fn check(&self, what: &'static str) -> StoreResult<()> {
        if self.failing.lock().unwrap_or_else(PoisonError::into_inner).contains(&what) {
            return Err(StoreError::Backend(format!("{what} {} fails", T::KIND)));
        }
        Ok(())
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<T::Id, Entry<T>>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn create(&self, document: &T) -> StoreResult<()> {
        self.check("create")?;
        let entry = Entry { document: document.clone(), removal: None, purging: false };
        self.entries().insert(document.id(), entry);
        Ok(())
    }

    /// The live document `id`.
    pub fn get(&self, id: T::Id) -> StoreResult<T> {
        match self.entries().get(&id) {
            Some(entry) if entry.removal.is_none() => Ok(entry.document.clone()),
            _ => Err(StoreError::NotFound(T::KIND)),
        }
    }

    /// The deleted document `id`, with its mark and whether its purge is begun.
    pub fn get_deleted(&self, id: T::Id) -> StoreResult<(T, Removal, bool)> {
        match self.entries().get(&id) {
            Some(Entry { document, removal: Some(removal), purging }) => {
                Ok((document.clone(), *removal, *purging))
            }
            _ => Err(StoreError::NotFound(T::KIND)),
        }
    }

    /// Marks `id` deleted on behalf of `ctx`; `false` if there is nothing live to mark.
    pub fn delete(&self, ctx: Ctx, id: T::Id, removal: Removal) -> StoreResult<bool> {
        self.check("delete")?;
        let mut entries = self.entries();
        let Some(entry) = entries.get_mut(&id).filter(|entry| entry.removal.is_none()) else {
            return Ok(false);
        };
        if !may(ctx, entry.document.owner()) {
            return Err(StoreError::PermissionDenied(T::KIND));
        }
        entry.removal = Some(removal);
        Ok(true)
    }

    /// Takes the mark of `id` away on behalf of `ctx`; not one whose purge is begun.
    pub fn restore(&self, ctx: Ctx, id: T::Id) -> StoreResult<T> {
        self.check("restore")?;
        let mut entries = self.entries();
        let entry = entries
            .get_mut(&id)
            .filter(|entry| entry.removal.is_some() && !entry.purging)
            .ok_or(StoreError::NotFound(T::KIND))?;
        if !may(ctx, entry.document.owner()) {
            return Err(StoreError::PermissionDenied(T::KIND));
        }
        entry.removal = None;
        Ok(entry.document.clone())
    }

    /// Begins the purge of the deleted `id` on behalf of `ctx`; `None` if there is none.
    pub fn begin_purge(&self, ctx: Ctx, id: T::Id) -> StoreResult<Option<T>> {
        let mut entries = self.entries();
        let Some(entry) = entries.get_mut(&id).filter(|entry| entry.removal.is_some()) else {
            return Ok(None);
        };
        if !may(ctx, entry.document.owner()) {
            return Err(StoreError::PermissionDenied(T::KIND));
        }
        entry.purging = true;
        Ok(Some(entry.document.clone()))
    }

    /// Removes the deleted `id` for good.
    pub fn purge(&self, id: T::Id) -> StoreResult<bool> {
        self.check("purge")?;
        Ok(self.entries().remove(&id).is_some())
    }

    /// The live documents `filter` finds.
    pub fn list(&self, filter: &Filter<T>) -> Vec<T> {
        let entries = self.entries();
        let live = entries.values().filter(|entry| entry.removal.is_none());
        live.map(|entry| entry.document.clone()).filter(|document| filter.meets(document)).collect()
    }

    /// The deleted documents `filter` finds, carrying `removal` if given.
    pub fn list_deleted(&self, removal: Option<Removal>, filter: &Filter<T>) -> Vec<T> {
        let entries = self.entries();
        let deleted = entries.values().filter(|entry| match (entry.removal, removal) {
            (Some(_), None) => true,
            (Some(mark), Some(wanted)) => mark == wanted,
            (None, _) => false,
        });
        deleted
            .map(|entry| entry.document.clone())
            .filter(|document| filter.meets(document))
            .collect()
    }
}
