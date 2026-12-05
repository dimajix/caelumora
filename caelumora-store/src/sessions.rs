//! The lease of a session for the process it runs in, against the other processes that share the
//! store (`SessionLocks`, issue 554): a session runs in one process, and no other starts, deletes,
//! restores or purges it meanwhile.

use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use std::fmt::{self, Debug};

/// The lease of a session for this process (issue 554), for as long as it is kept: dropping it lets
/// the session go.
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

/// Leases sessions against the other processes that share the store (issue 554).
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
