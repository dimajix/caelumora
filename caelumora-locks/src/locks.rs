//! How a procedure holds its objects: the table of what each holds and which waits where, `Locks`,
//! through which a procedure enumerating its objects locks them, and the run of a procedure under
//! them (`carry_out`). `Locks` holds the sessions the objects lie in against the other processes
//! that share the stores too (`SessionLeases`). What a procedure holds exclusively it proves to
//! the steps it hands it to (`Locked`).
//!
//! A key is held shared by any number of procedures or exclusively by one. A lock is never waited
//! for while anything is held: a conflict defers the procedure (`Deferred`), which lets go of
//! everything and waits at the key in its queue (`Table::wait`), holding nothing. A key whose queue
//! is not empty admits nobody but the first in it - fair, so that nobody is starved -, who keeps
//! its place while it enumerates again, until it locks the key, defers elsewhere or is done. A key
//! is in the table only while it is held or waited for.

use crate::{Procedure, ProcedureError, SessionLease, SessionLeases};
use caelumora_domain::lock::Key;
use caelumora_domain::session::SessionId;
use caelumora_entity::compensation::{all_or_nothing, CompensationLog};
use std::any;
use std::collections::hash_map::Entry as MapEntry;
use std::collections::{HashMap, VecDeque};
use std::marker::PhantomData;
use std::pin::pin;
use std::sync::{self, Arc};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time;
use tracing::warn;

/// How long a procedure waits at a key before that is logged: well past the longest a procedure
/// holds one for an actor to end, which is no fault.
const LONG_WAIT: Duration = Duration::from_secs(10);

/// Which of the procedures under way one is, for the table.
pub(crate) type ProcedureId = u64;

/// How a key is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mode {
    /// It stays as it is: others may hold it shared too.
    Shared,
    /// It is changed: nobody else holds it.
    Exclusive,
}

/// A procedure, as the table names it in the log: its id and the name of its type.
#[derive(Debug, Clone, Copy)]
struct Locker {
    id: ProcedureId,
    name: &'static str,
}

/// Who holds a key and how, and who waits for it, in order.
#[derive(Debug, Default)]
struct Entry {
    lockers: HashMap<ProcedureId, (Mode, &'static str)>,
    waiting: VecDeque<ProcedureId>,
}

impl Entry {
    /// Whether `id` may hold the key as `mode` asks besides those who hold it now.
    fn admits(&self, id: ProcedureId, mode: Mode) -> bool {
        let mut others = self.lockers.iter().filter(|(locker, _)| **locker != id);
        match mode {
            Mode::Exclusive => others.next().is_none(),
            Mode::Shared => others.all(|(_, (held, _))| *held == Mode::Shared),
        }
    }

    /// Whether it is neither held nor waited for, and leaves the table.
    fn is_unused(&self) -> bool {
        self.lockers.is_empty() && self.waiting.is_empty()
    }
}

/// The keys held and waited for by the procedures under way.
#[derive(Debug, Default)]
pub(crate) struct Table {
    entries: sync::Mutex<HashMap<Key, Entry>>,
    /// Told whenever a key is let go or a waiter leaves its queue.
    changed: Notify,
}

impl Table {
    fn entries(&self) -> sync::MutexGuard<'_, HashMap<Key, Entry>> {
        self.entries.lock().unwrap_or_else(sync::PoisonError::into_inner)
    }

    /// Locks `key` for `locker` as `mode` asks, if it admits it now; whether it did. One it holds
    /// already is held as the stronger of both modes.
    fn try_lock(&self, locker: Locker, key: Key, mode: Mode) -> bool {
        let mut entries = self.entries();
        let entry = entries.entry(key).or_default();
        if entry.lockers.get(&locker.id).is_some_and(|(held, _)| *held >= mode) {
            return true;
        }
        let first = entry.waiting.front().copied();
        if first.is_some_and(|waiter| waiter != locker.id) || !entry.admits(locker.id, mode) {
            return false;
        }
        if first == Some(locker.id) {
            entry.waiting.pop_front();
        }
        let held = entry.lockers.entry(locker.id).or_insert((mode, locker.name));
        held.0 = held.0.max(mode);
        true
    }

    /// Lets go of `keys`, held by `id`.
    fn release(&self, id: ProcedureId, keys: impl IntoIterator<Item = Key>) {
        let mut entries = self.entries();
        for key in keys {
            if let MapEntry::Occupied(mut entry) = entries.entry(key) {
                entry.get_mut().lockers.remove(&id);
                if entry.get().is_unused() {
                    entry.remove();
                }
            }
        }
        drop(entries);
        self.changed.notify_waiters();
    }

    /// Takes `id` out of the queue of `key`, where it waited or kept its place.
    fn leave_queue(&self, id: ProcedureId, key: Key) {
        let mut entries = self.entries();
        if let MapEntry::Occupied(mut entry) = entries.entry(key) {
            entry.get_mut().waiting.retain(|waiter| *waiter != id);
            if entry.get().is_unused() {
                entry.remove();
            }
        }
        drop(entries);
        self.changed.notify_waiters();
    }

    /// Waits, holding nothing, until `locker` is the first in the queue of `key` and the key admits
    /// it as `mode` asks; it keeps its place there. Logs a wait longer than `LONG_WAIT`, with
    /// whoever holds the key: what a procedure waits for must not wait for a procedure itself.
    async fn wait(&self, locker: Locker, key: Key, mode: Mode) {
        {
            let mut entries = self.entries();
            let entry = entries.entry(key).or_default();
            if !entry.waiting.contains(&locker.id) {
                entry.waiting.push_back(locker.id);
            }
        }
        let mut warned = false;
        loop {
            let mut changed = pin!(self.changed.notified());
            changed.as_mut().enable();
            if self.is_turn_of(locker.id, key, mode) {
                return;
            }
            if warned {
                changed.await;
            } else if time::timeout(LONG_WAIT, changed).await.is_err() {
                warned = true;
                warn!(
                    "{} waits for {} longer than {:?}, held by {}",
                    locker.name,
                    key,
                    LONG_WAIT,
                    self.lockers_of(key).join(", ")
                );
            }
        }
    }

    /// Whether `id` is the first in the queue of `key`, and the key admits it as `mode` asks.
    fn is_turn_of(&self, id: ProcedureId, key: Key, mode: Mode) -> bool {
        self.entries().get(&key).is_none_or(|entry| {
            entry.waiting.front().is_none_or(|waiter| *waiter == id) && entry.admits(id, mode)
        })
    }

    /// The names of the procedures that hold `key`, for the log.
    fn lockers_of(&self, key: Key) -> Vec<&'static str> {
        self.entries()
            .get(&key)
            .map(|entry| entry.lockers.values().map(|(_, name)| *name).collect())
            .unwrap_or_default()
    }
}

/// What the tests see of the table.
#[cfg(test)]
impl Table {
    /// Whether `key` is in the table: held or waited for.
    pub fn knows(&self, key: Key) -> bool {
        self.entries().contains_key(&key)
    }
}

/// Why a procedure does not hold what it enumerates: returned by `Locks`, and passed on by
/// `Procedure::enumerate`. Deferred - another procedure of this process holds an object -, after
/// which the executor lets go of everything the procedure holds, waits for the object and has it
/// enumerate again; or refused - another process holds the session the object lies in, or that
/// cannot be asked -, which the executor answers its caller (`ProcedureError::RunsElsewhere`).
/// Which it is, and why, the `Locks` that made it keep.
#[derive(Debug)]
pub struct Conflict(());

/// That a procedure found an object locked and is deferred: it waits for `key` as `mode` asks.
#[derive(Debug)]
struct Deferred {
    key: Key,
    mode: Mode,
}

/// What a procedure enumerating found, for its executor: deferred, to wait and enumerate again, or
/// refused, with why.
#[derive(Debug)]
enum Unlocked {
    Deferred(Deferred),
    Refused(ProcedureError),
}

/// The locks of one procedure: through them it locks the objects it enumerates, and holds the
/// sessions they lie in against the other processes; the executor lets go of them all once the
/// procedure is done, deferred or given up.
#[derive(Debug)]
pub struct Locks<'t> {
    table: &'t Table,
    leases: &'t SessionLeases,
    locker: Locker,
    /// The keys it holds, each as the stronger of the modes it locked it in.
    held: HashMap<Key, Mode>,
    /// The leases of the sessions it locked a key under; `None` where none is needed.
    sessions: HashMap<SessionId, Option<Arc<SessionLease>>>,
    /// The key at which it waited, where it keeps its place until it locks it.
    queued: Option<Key>,
    /// What deferred it, once a lock conflicted: it locks nothing more until it enumerates again.
    deferred: Option<Deferred>,
    /// Why a session could not be held, once it could not: it locks nothing more.
    refusal: Option<ProcedureError>,
}

impl<'t> Locks<'t> {
    /// The locks of `locker` in `table`, leasing the sessions they lock by `leases`, none locked
    /// yet.
    fn new(table: &'t Table, leases: &'t SessionLeases, locker: Locker) -> Self {
        Self {
            table,
            leases,
            locker,
            held: HashMap::new(),
            sessions: HashMap::new(),
            queued: None,
            deferred: None,
            refusal: None,
        }
    }

    /// Locks `key` shared - it stays as it is while the procedure holds it -, and its parents; and
    /// holds the session it lies in against the other processes.
    ///
    /// # Errors
    /// A `Conflict` that defers the procedure if it or one of its parents is held exclusively by
    /// another, or waited for; one that refuses it if another process holds its session.
    pub fn shared(&mut self, key: Key) -> Result<(), Conflict> {
        self.lock(key, Mode::Shared)
    }

    /// Locks `key` exclusively - the procedure alone changes it while it holds it -, and its
    /// parents shared; and holds the session it lies in against the other processes.
    ///
    /// # Errors
    /// A `Conflict` that defers the procedure if another holds it, or one of its parents
    /// exclusively, or waits for one; one that refuses it if another process holds its session.
    pub fn exclusive(&mut self, key: Key) -> Result<(), Conflict> {
        self.lock(key, Mode::Exclusive)
    }

    fn lock(&mut self, key: Key, mode: Mode) -> Result<(), Conflict> {
        if self.refusal.is_some() || self.deferred.is_some() {
            return Err(Conflict(()));
        }
        let path = key.path();
        let last = path.len() - 1;
        for (at, step) in path.into_iter().enumerate() {
            let mode = if at == last { mode } else { Mode::Shared };
            if !self.table.try_lock(self.locker, step, mode) {
                self.deferred = Some(Deferred { key: step, mode });
                return Err(Conflict(()));
            }
            let held = self.held.entry(step).or_insert(mode);
            *held = (*held).max(mode);
            if let Key::Session(id) = step {
                self.lease(id)?;
            }
        }
        Ok(())
    }

    /// Leases session `id` against the other processes, unless it does already.
    fn lease(&mut self, id: SessionId) -> Result<(), Conflict> {
        if self.sessions.contains_key(&id) {
            return Ok(());
        }
        match self.leases.lease(id) {
            Ok(lease) => {
                self.sessions.insert(id, lease);
                Ok(())
            }
            Err(refusal) => {
                self.refusal = Some(refusal);
                Err(Conflict(()))
            }
        }
    }

    /// The proof that the procedure holds `key` exclusively, or a key above it on its path, which
    /// covers it: for the steps it hands it to. Had of the locks shared, while the procedure
    /// carries out, so that nothing is locked any more and no proof outlasts the procedure.
    ///
    /// # Errors
    /// `Uncovered` if it holds neither exclusively: a fault of its locks.
    pub fn locked(&self, key: Key) -> Result<Locked<'_>, Uncovered> {
        let exclusive = |held: &Key| self.held.get(held) == Some(&Mode::Exclusive);
        match key.path().into_iter().rev().find(exclusive) {
            Some(held) => Ok(Locked { key: held, held: PhantomData }),
            None => Err(Uncovered { key }),
        }
    }

    /// What the procedure `enumerated`, unless a lock conflicted as it did - also where it did not
    /// pass the conflict on: then what refused or deferred it.
    fn checked<T>(&mut self, enumerated: Result<T, Conflict>) -> Result<T, Unlocked> {
        if let Some(refusal) = self.refusal.take() {
            return Err(Unlocked::Refused(refusal));
        }
        if let Some(deferred) = self.deferred.take() {
            return Err(Unlocked::Deferred(deferred));
        }
        // Every conflict is recorded as it is made, so none is left here.
        enumerated.map_err(|_| {
            warn!("{} passed on a conflict its locks did not record", self.locker.name);
            Unlocked::Refused(ProcedureError::Ended)
        })
    }

    /// Lets go of everything, and waits at the key `deferred` names until it is its turn there. Its
    /// place there is known before it waits, so that a wait given up - dropped - leaves the queue
    /// too.
    async fn wait_for(&mut self, deferred: Deferred) {
        self.release();
        let Deferred { key, mode } = deferred;
        if let Some(queued) = self.queued.replace(key).filter(|queued| *queued != key) {
            self.table.leave_queue(self.locker.id, queued);
        }
        self.table.wait(self.locker, key, mode).await;
    }

    /// Gives up the place it kept in a queue, once it enumerated without locking that key.
    fn settle(&mut self) {
        if let Some(queued) = self.queued.take() {
            self.table.leave_queue(self.locker.id, queued);
        }
    }

    /// Lets go of every key it holds, and releases the leases of their sessions first: whoever the
    /// keys admit next finds the sessions released, and leases them again.
    fn release(&mut self) {
        self.leases.release(self.sessions.drain().filter_map(|(_, lease)| lease));
        self.table.release(self.locker.id, self.held.drain().map(|(key, _)| key));
    }
}

impl Drop for Locks<'_> {
    fn drop(&mut self) {
        self.settle();
        self.release();
    }
}

/// The proof that a procedure holds a key exclusively, for as long as it carries out: what a step
/// that changes an object requires of its caller (`Locked::require_covering`). Had of the
/// procedure's locks alone (`Locks::locked`).
#[derive(Debug, Clone, Copy)]
pub struct Locked<'l> {
    key: Key,
    held: PhantomData<&'l Locks<'l>>,
}

impl Locked<'_> {
    /// The key held.
    pub fn key(&self) -> Key {
        self.key
    }

    /// Whether the lock covers `key`: it is the key held, or lies beneath it on its path.
    pub fn covers(&self, key: Key) -> bool {
        key.path().contains(&self.key)
    }

    /// Requires that the lock covers `key`, which a step changes: a step changes only what its
    /// procedure holds exclusively, so that no other procedure sees it change.
    ///
    /// # Errors
    /// `Uncovered` if it does not cover it, a fault of the procedure that handed it.
    pub fn require_covering(&self, key: Key) -> Result<(), Uncovered> {
        if self.covers(key) {
            Ok(())
        } else {
            Err(Uncovered { key })
        }
    }
}

/// What a procedure does not hold exclusively, though it changes it: a step handed a proof that
/// does not cover it, or no proof to be had. A fault of the procedure's locks, never of its caller.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{key} is not held by the procedure that changes it")]
pub struct Uncovered {
    /// What the step would have changed.
    pub key: Key,
}

/// Carries `procedure`, of `id`, out in `context`, locking in `table` and leasing by `leases`:
/// enumerates it until it holds what it found without a conflict, waiting at each conflict that
/// defers it holding nothing - and answers one that refuses it at once, as the procedure answers a
/// refusal -; then carries it out, undoing what it recorded if it fails, and lets go of everything.
pub(crate) async fn carry_out<P: Procedure>(
    table: &Table,
    leases: &SessionLeases,
    context: &P::Context,
    id: ProcedureId,
    procedure: P,
) -> Result<P::Output, P::Error> {
    let name = any::type_name::<P>();
    let mut locks = Locks::new(table, leases, Locker { id, name });
    let plan = loop {
        let enumerated = procedure.enumerate(context, &mut locks).await;
        match locks.checked(enumerated) {
            Ok(plan) => break plan,
            Err(Unlocked::Deferred(deferred)) => locks.wait_for(deferred).await,
            Err(Unlocked::Refused(refusal)) => {
                drop(locks);
                return procedure.refused(context, refusal).await;
            }
        }
    };
    locks.settle();
    let carried_out = all_or_nothing(name, async |log: &mut CompensationLog| {
        procedure.carry_out(plan, context, &locks, log).await
    })
    .await;
    drop(locks);
    carried_out
}

/// The locks in `table` of a test's procedure `locker`, leasing by `leases`, none locked yet: for
/// a test that hands a step the proof of a key (`testing::TestLocks`).
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn test_locks<'t>(
    table: &'t Table,
    leases: &'t SessionLeases,
    locker: ProcedureId,
) -> Locks<'t> {
    Locks::new(table, leases, Locker { id: locker, name: "a test" })
}

#[cfg(test)]
mod tests {
    use super::{Locked, Locker, Locks, Table, Unlocked};
    use crate::SessionLeases;
    use caelumora_domain::channel::{ChannelId, ThreadId};
    use caelumora_domain::lock::Key;
    use caelumora_domain::session::SessionId;
    use std::time::Duration;
    use tokio::time;

    /// The locks are held across the awaits of a procedure, shared as it carries out, and the
    /// proof is handed to its steps: both go into futures that are sent between threads.
    #[test]
    fn the_locks_are_shared_and_the_proof_sent_across_threads() {
        fn sync<T: Sync>() {}
        fn send<T: Send>() {}
        sync::<Locks<'static>>();
        send::<Locked<'static>>();
    }

    /// A proof is had of a key held exclusively alone, and covers it and what lies beneath it on
    /// its path, nothing beside it and nothing above it.
    #[test]
    fn a_proof_of_a_key_held_exclusively_covers_what_lies_beneath_it() {
        let (table, leases) = (Table::default(), SessionLeases::new(None));
        let session = SessionId::new();
        let channel = Key::Channel(session, ChannelId::new());
        let mut locks = Locks::new(&table, &leases, Locker { id: 1, name: "locking" });
        locks.exclusive(channel).expect("free");

        let locked = locks.locked(channel).expect("the channel is held exclusively");
        let Key::Channel(_, of) = channel else { unreachable!("a channel") };
        let thread = Key::Thread(session, of, ThreadId::new());
        assert_eq!(locked.key(), channel, "the key held");
        assert!(locked.covers(channel), "covers the key held");
        assert!(locked.covers(thread), "covers a thread of the channel");
        assert!(!locked.covers(Key::Session(session)), "not the session above it");
        assert!(!locked.covers(Key::Channel(session, ChannelId::new())), "not a channel beside it");
        let uncovered = locked.require_covering(Key::Session(session));
        assert_eq!(uncovered.map_err(|e| e.key).unwrap_err(), Key::Session(session), "named");
        let session = Key::Session(session);
        assert!(locks.locked(session).is_err(), "the session is held shared alone");
    }

    /// A key held exclusively above another gives the proof of the key below, which it covers.
    #[test]
    fn a_key_held_exclusively_proves_what_lies_beneath_it() {
        let (table, leases) = (Table::default(), SessionLeases::new(None));
        let session = SessionId::new();
        let mut locks = Locks::new(&table, &leases, Locker { id: 1, name: "locking" });
        locks.exclusive(Key::Session(session)).expect("free");

        let channel = Key::Channel(session, ChannelId::new());
        let locked = locks.locked(channel).expect("covered by the session");
        assert_eq!(locked.key(), Key::Session(session), "the proof of the session");
        assert!(locked.covers(channel), "which covers the channel");
    }

    /// A key held shared, though the procedure also holds a key beneath it, proves nothing.
    #[test]
    fn a_key_held_shared_gives_no_proof() {
        let (table, leases) = (Table::default(), SessionLeases::new(None));
        let session = Key::Session(SessionId::new());
        let mut locks = Locks::new(&table, &leases, Locker { id: 1, name: "locking" });
        locks.shared(session).expect("free");

        let refused = locks.locked(session).map(|locked| locked.key()).map_err(|e| e.key);
        assert_eq!(refused, Err(session), "held shared, it is uncovered");
        locks.exclusive(session).expect("its own shared hold admits it");
        assert!(locks.locked(session).is_ok(), "held exclusively once locked so too");
    }

    /// A wait given up - its future dropped, as a shutdown whose bound passed drops it - leaves
    /// the key's queue, so that the key admits whoever comes next.
    #[tokio::test]
    async fn a_wait_given_up_leaves_the_queue() {
        let table = Table::default();
        let leases = SessionLeases::new(None);
        let key = Key::Session(SessionId::new());
        let mut holding = Locks::new(&table, &leases, Locker { id: 1, name: "holding" });
        holding.exclusive(key).expect("free");
        let mut waiting = Locks::new(&table, &leases, Locker { id: 2, name: "waiting" });
        let conflict = waiting.exclusive(key).expect_err("held by the other");
        let Err(Unlocked::Deferred(deferred)) = waiting.checked::<()>(Err(conflict)) else {
            panic!("deferred");
        };
        let given_up = time::timeout(Duration::from_millis(20), waiting.wait_for(deferred)).await;
        assert!(given_up.is_err(), "it waited until it gave up");
        drop(waiting);
        drop(holding);
        assert!(!table.knows(key), "nobody holds or waits for it");
        let mut next = Locks::new(&table, &leases, Locker { id: 3, name: "next" });
        next.exclusive(key).expect("admitted");
    }
}
