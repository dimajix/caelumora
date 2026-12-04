//! Procedures (issue 593): every guarded structural change - one that has to hold objects a `Key`
//! names against other such changes: a session made, opened, stopped, deleted, restored, purged or
//! put into another project, every session stopped as the process ends, a session's own project
//! lifted into a shared one, a shared project deleted, restored or purged, someone taken into a
//! session, a channel or a thread or let go from it, an agent's deletion or restoring followed in
//! its channels, a channel created, deleted, restored, built again or reclassified, a thread opened
//! or closed - as one procedure, which the `ProcedureExecutor` carries out while the procedure
//! holds the objects it changes.
//!
//! Whether a change is one is decided by that conflict, not by what it changes: putting a session
//! into another project changes an attribute, and is a procedure since deleting the project
//! enumerates the sessions that lie in it. An attribute that conflicts only with another write of
//! it is kept apart by its revision (issue 492), without a procedure.
//!
//! A procedure is first only asked for. Carried out in a task of the executor's, it enumerates
//! what it would change from the top down and locks it as it finds it (`Procedure::enumerate`):
//! exclusively what it changes, shared what only has to stay as it is - and the parents of every
//! key shared with it, which the key names by its path (`Key`). An object it finds locked defers
//! it: it lets go of everything, waits until that object is free and enumerates again. Holding its
//! objects, it checks the state it finds and the permissions of what no single object does, before
//! it asks anything of others - the building blocks enforce what they do themselves -, and carries
//! the change out or refuses it (`Procedure::carry_out`), recording how to undo each step
//! (`Compensation`), which
//! the executor undoes, the last first, if a later step fails. Nothing waits while it holds
//! anything, so no order of locks is needed; a key at which a deferred procedure waits admits
//! nobody after it, so that a stop is not starved by a stream of small changes.
//!
//! A procedure keeps its place in the queue of one key alone: deferred at another, it waits there
//! anew, at the end. One that locks many keys under steady traffic on them can so be held back
//! long - fair for each key, not across keys.
//!
//! What a procedure locks under a session holds that session against the other processes that share
//! the stores, until the procedure is done (`SessionHolds`, issue 659): one that another process
//! holds refuses the procedure as it locks it (`ProcedureError::RunsElsewhere`), which ends without
//! waiting - that process may hold it as long as the session runs there. Whether it does is told
//! only to whoever may read the session: a procedure within a session reads it as its caller before
//! it locks anything (`in_session::InSession`), and the others ask, once refused, whether their
//! caller may read it, and answer as for one that is not there otherwise (`Procedure::refused`).
//!
//! No procedure is carried out within another: it would wait for the keys the other holds, and so
//! for itself; the executor refuses it (`ProcedureError::Nested`). Code procedures share is shared
//! as functions, and what every procedure within a session does - reaching, locking and finding
//! it - by the step type they are written as (`in_session::InSession`). What holds the objects lies
//! around them, in the executor: the objects know nothing of locking, and nothing of it is in their
//! signatures.

pub mod channel;
mod compensation;
mod executor;
pub mod follower;
pub(crate) mod in_session;
mod locks;
pub mod participant;
pub mod project;
pub mod session;
#[cfg(test)]
pub(crate) mod testing;
pub mod thread;

pub(crate) use compensation::all_or_nothing;
pub use compensation::Compensation;
pub use executor::ProcedureExecutor;
pub use in_session::SessionAt;
pub use locks::{Conflict, Locks};

use crate::kernel::Kernel;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{ChannelId, ThreadId};
use caelumora_domain::project::ProjectId;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreError;
use std::fmt;

/// An object of the logical graph a procedure locks, named by its path from the top: locking it
/// locks its parents shared (`Key::parent`). A project stands apart from the path, since a session
/// is put into a shared project and taken out again: a procedure locks it where it matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A session, with everything in it.
    Session(SessionId),
    /// A project.
    Project(ProjectId),
    /// A channel of a session.
    Channel(SessionId, ChannelId),
    /// A thread of a channel.
    Thread(SessionId, ChannelId, ThreadId),
    /// The part of an actor in a session and in every channel of it.
    Participant(SessionId, ActorId),
}

impl Key {
    /// The key it hangs under; `None` for a session or a project.
    fn parent(&self) -> Option<Key> {
        match *self {
            Key::Session(_) | Key::Project(_) => None,
            Key::Channel(session, _) | Key::Participant(session, _) => Some(Key::Session(session)),
            Key::Thread(session, channel, _) => Some(Key::Channel(session, channel)),
        }
    }

    /// Its parents and itself, from the top down.
    fn path(&self) -> Vec<Key> {
        let mut path = vec![*self];
        while let Some(parent) = path.last().and_then(Key::parent) {
            path.push(parent);
        }
        path.reverse();
        path
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Session(session) => write!(f, "session {session}"),
            Key::Project(project) => write!(f, "project {project}"),
            Key::Channel(session, channel) => write!(f, "channel {session}/{channel}"),
            Key::Thread(session, channel, thread) => {
                write!(f, "thread {session}/{channel}/{thread}")
            }
            Key::Participant(session, actor) => write!(f, "participant {actor} of {session}"),
        }
    }
}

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

    /// Finds from the top down in `kernel` what it would change and locks it as it finds it; reads
    /// and locks, nothing else. Called again after every conflict that defers it; one that refuses
    /// it - a session another process holds - ends it.
    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict>;

    /// Holding its objects, checks the state it finds - permissions too - and carries the change
    /// out by the services of `kernel` or refuses it, recording in `log` how to undo each step.
    /// One that panics is not undone: its locks are let go and its caller is answered
    /// `ProcedureError::Ended`, but what it did stays - which is why no procedure unwraps.
    async fn carry_out(
        self,
        plan: Self::Plan,
        kernel: &Kernel,
        log: &mut Compensation,
    ) -> Result<Self::Output, Self::Error>;

    /// What it answers, refused as it enumerated - `refusal`, that another process holds a session
    /// it would lock -: the refusal, but where its caller is to learn nothing of a session they may
    /// not read, as of the procedures of a session (`procedure::session::refused`, issue 659).
    async fn refused(
        self,
        _kernel: &Kernel,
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
    /// The kernel it is carried out in is gone: the process is ending.
    #[error("Caelumora is ending: its kernel is gone")]
    Gone,
    /// Its task ended without an answer; the log tells why.
    #[error("The procedure ended without an answer")]
    Ended,
    /// A session it would lock runs in another process that shares the stores, or is held there
    /// (issue 554): nothing of it is changed here meanwhile.
    #[error("The session {0} runs in another process")]
    RunsElsewhere(SessionId),
    /// Whether another process holds a session it would lock cannot be asked (issue 554).
    #[error("The session {0} cannot be held against the other processes")]
    Unheld(SessionId, #[source] StoreError),
}
