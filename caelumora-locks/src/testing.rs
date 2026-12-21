//! What the tests of the locks and of their users share: sessions held against another process as
//! the lock of a file would hold them, which a test tells what that process holds; and locks of a
//! table of a test's own, whose proofs a test hands a step.
#![expect(
    clippy::unwrap_used,
    reason = "test support: what fails here fails the test that uses it"
)]

use crate::locks::{test_locks, Table};
use crate::{Locks, SessionLease, SessionLeases, SessionLocks};
use caelumora_domain::lock::Key;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A table of locks of a test's own, apart from any executor: a test locks a key through it and
/// hands a step the proof (`Locks::locked`).
#[derive(Debug)]
pub struct TestLocks {
    table: Table,
    leases: SessionLeases,
    next: AtomicU64,
}

impl Default for TestLocks {
    fn default() -> Self {
        Self { table: Table::default(), leases: SessionLeases::new(None), next: AtomicU64::new(0) }
    }
}

impl TestLocks {
    /// The locks of a procedure of its own, holding `key` exclusively.
    ///
    /// # Panics
    /// If another of its locks holds `key` or a key it lies beneath.
    pub fn holding(&self, key: Key) -> Locks<'_> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut locks = test_locks(&self.table, &self.leases, id);
        locks.exclusive(key).unwrap();
        locks
    }
}

/// Holds sessions as the lock of a file would hold them, against another process the test tells
/// of.
#[derive(Debug, Default)]
pub struct SharedLocks {
    /// The sessions the other process holds.
    pub elsewhere: Mutex<HashSet<SessionId>>,
    /// The sessions held here, until their holds are dropped.
    here: Arc<Mutex<HashSet<SessionId>>>,
    /// The sessions whose holds were forgotten, as they were purged.
    pub forgotten: Mutex<Vec<SessionId>>,
    /// The sessions a hold was asked for, held or not.
    pub tried: Mutex<Vec<SessionId>>,
}

impl SharedLocks {
    /// Whether session `id` is held here.
    pub fn holds(&self, id: SessionId) -> bool {
        self.here.lock().unwrap().contains(&id)
    }
}

impl SessionLocks for SharedLocks {
    fn try_lease(&self, id: SessionId) -> StoreResult<Option<SessionLease>> {
        self.tried.lock().unwrap().push(id);
        if self.elsewhere.lock().unwrap().contains(&id) || !self.here.lock().unwrap().insert(id) {
            return Ok(None);
        }
        Ok(Some(SessionLease::new(HeldHere { here: Arc::clone(&self.here), id })))
    }

    fn forget(&self, id: SessionId) -> StoreResult<()> {
        self.forgotten.lock().unwrap().push(id);
        Ok(())
    }
}

/// A session held by `SharedLocks`, let go as it is dropped.
struct HeldHere {
    here: Arc<Mutex<HashSet<SessionId>>>,
    id: SessionId,
}

impl Drop for HeldHere {
    fn drop(&mut self) {
        self.here.lock().unwrap().remove(&self.id);
    }
}
