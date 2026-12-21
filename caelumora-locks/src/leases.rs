//! The leases of this process on sessions against the other processes that share the stores: the
//! backend that holds a session (`SessionLocks`), and `SessionLeases`, one lease per session,
//! shared by whoever needs it - a session's run, and every procedure that locks it.

use crate::ProcedureError;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use std::collections::HashMap;
use std::fmt::{self, Debug};
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// Leases sessions against the other processes that share the stores: a session runs in one
/// process, and no other starts, deletes, restores or purges it meanwhile.
pub trait SessionLocks: Debug + Send + Sync {
    /// Leases session `id` for this process; `None` if another process leased it.
    ///
    /// # Errors
    /// If what holds it cannot be made or asked.
    fn try_lease(&self, id: SessionId) -> StoreResult<Option<SessionLease>>;

    /// Removes what leasing session `id` keeps, once the session is purged, while the caller leases
    /// it: nothing of a session purged stays behind.
    ///
    /// # Errors
    /// If what holds it cannot be removed.
    fn forget(&self, id: SessionId) -> StoreResult<()>;
}

/// The lease of a session for this process, for as long as it is kept: dropping it lets the
/// session go.
pub struct SessionLease {
    /// What its backend keeps while it holds the session, let go as it is dropped.
    _held: Box<dyn Send + Sync>,
}

impl Debug for SessionLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionLease").finish_non_exhaustive()
    }
}

impl SessionLease {
    /// The lease kept by `held`, whatever its backend keeps while it holds a session.
    pub fn new(held: impl Send + Sync + 'static) -> Self {
        Self { _held: Box::new(held) }
    }
}

/// The leases of this process on sessions against the other processes that share the stores: one
/// per session, kept as long as anyone here keeps it (a session's run while it runs here, a
/// procedure while it locks the session, `Locks`) and let go once nobody does.
pub struct SessionLeases {
    /// What holds a session against the other processes, if any share the stores.
    locks: Option<Arc<dyn SessionLocks>>,
    /// The leases kept here, found while anyone keeps them.
    held: Mutex<HashMap<SessionId, Weak<SessionLease>>>,
}

impl fmt::Debug for SessionLeases {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionLeases").field("locks", &self.locks).finish_non_exhaustive()
    }
}

impl SessionLeases {
    /// The leases of sessions by `locks`; none needed where no other process shares the stores.
    pub fn new(locks: Option<Arc<dyn SessionLocks>>) -> Self {
        Self { locks, held: Mutex::new(HashMap::new()) }
    }

    /// The lease of this process on session `id` - the one kept here already, or taken -; `None`
    /// where no other process shares the stores.
    ///
    /// # Errors
    /// `ProcedureError::RunsElsewhere` if another process holds it, `ProcedureError::Unleased` if
    /// that cannot be asked.
    pub fn lease(&self, id: SessionId) -> Result<Option<Arc<SessionLease>>, ProcedureError> {
        let Some(locks) = &self.locks else { return Ok(None) };
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, lease| lease.strong_count() > 0);
        if let Some(lease) = held.get(&id).and_then(Weak::upgrade) {
            return Ok(Some(lease));
        }
        match locks.try_lease(id) {
            Ok(Some(lease)) => {
                let lease = Arc::new(lease);
                held.insert(id, Arc::downgrade(&lease));
                Ok(Some(lease))
            }
            Ok(None) => Err(ProcedureError::RunsElsewhere(id)),
            Err(error) => Err(ProcedureError::Unleased(id, error)),
        }
    }

    /// Releases `leases`, under the lock that `lease` finds them by, so that a lease let go by its
    /// last keeper is gone - its file closed, say - before anyone here takes it anew.
    pub fn release(&self, leases: impl IntoIterator<Item = Arc<SessionLease>>) {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        leases.into_iter().for_each(drop);
        drop(held);
    }

    /// Removes what holding session `id` keeps against the other processes, once it is purged,
    /// while the caller holds it; nothing where no other process shares the stores.
    ///
    /// # Errors
    /// As `SessionLocks::forget`.
    pub fn forget(&self, id: SessionId) -> StoreResult<()> {
        self.locks.as_ref().map_or(Ok(()), |locks| locks.forget(id))
    }
}
