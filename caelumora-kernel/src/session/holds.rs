//! `SessionHolds`: the holds of this process on sessions against the other processes that share the
//! stores (issue 554), one per session, shared by whoever needs it - a session's run, and every
//! procedure that locks it (issue 659).

use crate::procedure::ProcedureError;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use caelumora_store::sessions::{SessionHold, SessionLocks};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// The holds of this process on sessions against the other processes that share the stores (issue
/// 554): one per session, kept as long as anyone here keeps it - the session's run while it runs
/// here (`SessionManager::start`), a procedure while it locks the session (`Locks`, issue 659) -
/// and let go once nobody does.
pub(crate) struct SessionHolds {
    /// What holds a session against the other processes, if any share the stores.
    locks: Option<Arc<dyn SessionLocks>>,
    /// The holds kept here, found while anyone keeps them.
    held: Mutex<HashMap<SessionId, Weak<SessionHold>>>,
}

impl fmt::Debug for SessionHolds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionHolds").field("locks", &self.locks).finish_non_exhaustive()
    }
}

impl SessionHolds {
    /// The holds of sessions by `locks`; none needed where no other process shares the stores.
    pub(crate) fn new(locks: Option<Arc<dyn SessionLocks>>) -> Self {
        Self { locks, held: Mutex::new(HashMap::new()) }
    }

    /// The hold of this process on session `id` - the one kept here already, or taken -; `None`
    /// where no other process shares the stores.
    ///
    /// # Errors
    /// `ProcedureError::RunsElsewhere` if another process holds it, `ProcedureError::Unheld` if
    /// that cannot be asked.
    pub(crate) fn hold(&self, id: SessionId) -> Result<Option<Arc<SessionHold>>, ProcedureError> {
        let Some(locks) = &self.locks else { return Ok(None) };
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, hold| hold.strong_count() > 0);
        if let Some(hold) = held.get(&id).and_then(Weak::upgrade) {
            return Ok(Some(hold));
        }
        match locks.try_hold(id) {
            Ok(Some(hold)) => {
                let hold = Arc::new(hold);
                held.insert(id, Arc::downgrade(&hold));
                Ok(Some(hold))
            }
            Ok(None) => Err(ProcedureError::RunsElsewhere(id)),
            Err(error) => Err(ProcedureError::Unheld(id, error)),
        }
    }

    /// Lets go of `holds`, under the lock that `hold` finds them by, so that a hold let go by its
    /// last keeper is gone - its file closed, say - before anyone here takes it anew.
    pub(crate) fn let_go(&self, holds: impl IntoIterator<Item = Arc<SessionHold>>) {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        holds.into_iter().for_each(drop);
        drop(held);
    }

    /// Removes what holding session `id` keeps against the other processes, once it is purged,
    /// while the caller holds it; nothing where no other process shares the stores (issue 554).
    ///
    /// # Errors
    /// As `SessionLocks::forget`.
    pub(crate) fn forget(&self, id: SessionId) -> StoreResult<()> {
        self.locks.as_ref().map_or(Ok(()), |locks| locks.forget(id))
    }
}
