//! What the tests of the locks and of their users share: sessions held against another process as
//! the lock of a file would hold them, which a test tells what that process holds.
#![expect(
    clippy::unwrap_used,
    reason = "test support: what fails here fails the test that uses it"
)]

use crate::{SessionLease, SessionLocks};
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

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
