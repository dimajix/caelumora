//! What keeps guarded structural changes apart: the trait `Procedure` each is written as, and the
//! `ProcedureExecutor`, which carries it out while it holds the objects it locks (`Key`).
//!
//! A procedure is first only asked for. Carried out in a task of the executor's, it enumerates
//! what it would change from the top down and locks it as it finds it (`Procedure::enumerate`):
//! exclusively what it changes, shared what only has to stay as it is - and the parents of every
//! key shared with it, which the key names by its path (`Key::path`). An object it finds locked
//! defers it: it lets go of everything, waits until that object is free and enumerates again.
//! Holding its objects, it checks the state it finds and the permissions of what no single object
//! does, before it asks anything of others - the building blocks enforce what they do themselves -,
//! and carries the change out or refuses it (`Procedure::carry_out`), recording how to undo each
//! step (`CompensationLog`), which the executor undoes, the last first, if a later step fails.
//! Nothing waits while it holds anything, so no order of locks is needed; a key at which a deferred
//! procedure waits admits nobody after it, so that a stop is not starved by a stream of small
//! changes.
//!
//! A procedure keeps its place in the queue of one key alone: deferred at another, it waits there
//! anew, at the end. One that locks many keys under steady traffic on them can so be held back
//! long - fair for each key, not across keys.
//!
//! What a procedure locks under a session holds that session against the other processes that share
//! the stores, until the procedure is done (`SessionLeases`): one that another process holds
//! refuses the procedure as it locks it (`ProcedureError::RunsElsewhere`), which ends without
//! waiting - that process may hold it as long as the session runs there. Whether it does is told
//! only to whoever may read the session: the procedure answers a refusal as its caller may learn it
//! (`Procedure::refused`).
//!
//! No procedure is carried out within another: it would wait for the keys the other holds, and so
//! for itself; the executor refuses it (`ProcedureError::Nested`). What holds the objects lies
//! around them, in the executor: the objects know nothing of locking. Only a step that changes an
//! object takes the proof that its procedure holds it (`Locked`), and refuses one that does not
//! cover it (`Uncovered`).
//!
//! A procedure is carried out in a context (`Procedure::Context`): the services its owner finds its
//! objects by and changes them through, handed to the executor with it. Each owner of procedures
//! binds the executor to its context, so that its callers hand the procedure alone.

mod executor;
mod leases;
mod locks;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use executor::ProcedureExecutor;
pub use leases::{SessionLease, SessionLeases, SessionLocks};
pub use locks::{Conflict, Locked, Locks, Uncovered};

use async_trait::async_trait;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreError;
use caelumora_entity::compensation::CompensationLog;

/// A guarded structural change: one that has to hold objects a `Key` names against other such
/// changes, carried out by the `ProcedureExecutor` in a task of its own.
#[async_trait]
pub trait Procedure: Send + Sync + 'static {
    /// What enumerating found and carrying the procedure out needs - what reading failed at too.
    type Plan: Send;
    /// What it answers its caller.
    type Output: Send + 'static;
    /// What it fails with - and what the executor fails with.
    type Error: From<ProcedureError> + Send + 'static;
    /// What it is carried out in: the services its owner finds its objects by and changes them
    /// through, handed to it as it runs.
    type Context: Send + Sync + 'static;

    /// Finds from the top down by `context` what it would change and locks it as it finds it; reads
    /// and locks, nothing else. Called again after every conflict that defers it; one that refuses
    /// it - a session another process holds - ends it.
    async fn enumerate(
        &self,
        context: &Self::Context,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict>;

    /// Holding its objects, checks the state it finds - permissions too - and carries the change
    /// out by the services of `context` or refuses it, recording in `log` how to undo each step.
    /// A step that changes an object is handed the proof that it holds the object (`locks`,
    /// `Locks::locked`). One that panics is not undone: its locks are let go and its caller is
    /// answered `ProcedureError::Ended`, but what it did stays, which is why no procedure unwraps.
    async fn carry_out(
        self,
        plan: Self::Plan,
        context: &Self::Context,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<Self::Output, Self::Error>;

    /// What it answers, refused as it enumerated - `refusal`, that another process holds a session
    /// it would lock -: the refusal, but where its caller is to learn nothing of a session they may
    /// not read.
    async fn refused(
        self,
        _context: &Self::Context,
        refusal: ProcedureError,
    ) -> Result<Self::Output, Self::Error>
    where
        Self: Sized,
    {
        Err(refusal.into())
    }
}

/// What the executor fails with instead of carrying a procedure out.
#[derive(Debug, thiserror::Error)]
pub enum ProcedureError {
    /// Asked for in carrying out another, which holds the keys it would wait for.
    #[error("A procedure is not carried out within another")]
    Nested,
    /// The executor admits no procedure any more: the process is ending.
    #[error("Caelumora is shutting down: nothing is started or changed any more")]
    ShuttingDown,
    /// What it would be carried out in is gone: the process is ending.
    #[error("Caelumora is ending: its services are gone")]
    Gone,
    /// Its task ended without an answer; the log tells why.
    #[error("The procedure ended without an answer")]
    Ended,
    /// A session it would lock runs in another process that shares the stores, or is leased there:
    /// nothing of it is changed here meanwhile.
    #[error("The session {0} runs in another process")]
    RunsElsewhere(SessionId),
    /// Whether another process leased a session it would lock cannot be asked.
    #[error("The session {0} cannot be leased against the other processes")]
    Unleased(SessionId, #[source] StoreError),
}
