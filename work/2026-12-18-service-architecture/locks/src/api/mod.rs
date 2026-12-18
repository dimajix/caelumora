//! The locks as a procedure, or a service's own act, takes them: one table of the process, and
//! the proof of a lock held.
//!
//! A key is told by its type and its value (`LockKey`), never by how it reads, so that keys of two
//! kinds never exclude each other. A proof is made by the table alone and lives as long as the lock
//! is held, borrowed from the table, so that no task keeps it:
//!
//! ```compile_fail,E0515
//! use domain::UserId;
//! use locks::api::{LockTable, Locked};
//!
//! fn kept_beyond_the_hold(table: LockTable) -> Locked<'static, UserId> {
//!     table.exclusive(UserId(7)).unwrap()
//! }
//! ```

use domain::lock::LockKey;
use std::{
    any::Any,
    error::Error,
    fmt,
    sync::{Mutex, PoisonError},
};

/// Another change holds what was to be locked: the caller defers and tries again, or gives up.
#[derive(Debug, PartialEq, Eq)]
pub struct Busy {
    /// The key held, as it is displayed.
    pub key: String,
}

impl fmt::Display for Busy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is held by another change", self.key)
    }
}

impl Error for Busy {}

/// Whether the key held, its type erased, is `key`: of its type, and equal to it.
fn is<K: LockKey>(held: &(dyn Any + Send), key: &K) -> bool {
    held.downcast_ref::<K>() == Some(key)
}

/// The keys held by the changes under way: one table of the process, which its plugin makes.
#[derive(Default)]
pub struct LockTable {
    held: Mutex<Vec<Box<dyn Any + Send>>>,
}

impl LockTable {
    /// An empty table. The program's is its plugin's, one for the process; a table made beside it
    /// excludes nothing against it - a test of a service alone makes its own.
    pub fn new() -> LockTable {
        LockTable::default()
    }

    /// Holds `key` exclusively until the proof is dropped; one held already is `Busy`, without
    /// waiting, for the caller to defer and try again.
    ///
    /// # Errors
    /// `Busy`, naming the key, where another change holds it.
    pub fn exclusive<K: LockKey>(&self, key: K) -> Result<Locked<'_, K>, Busy> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.iter().any(|other| is(other.as_ref(), &key)) {
            return Err(Busy { key: key.to_string() });
        }
        held.push(Box::new(key.clone()));
        Ok(Locked { table: self, key })
    }
}

/// The proof that `key` is held exclusively, given back as it is dropped: what a step of a service
/// asks for, since it locks nothing itself.
pub struct Locked<'l, K: LockKey> {
    table: &'l LockTable,
    key: K,
}

impl<K: LockKey> Locked<'_, K> {
    /// The key held: what a step that makes something takes its object by, as nothing else names
    /// it yet.
    pub fn key(&self) -> &K {
        &self.key
    }

    /// Whether the lock covers `key`. In the prototype a lock covers its own key alone; a
    /// session's would cover its channels, and what lies in its scope.
    pub fn covers(&self, key: &K) -> bool {
        self.key == *key
    }
}

impl<K: LockKey> Drop for Locked<'_, K> {
    fn drop(&mut self) {
        let mut held = self.table.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = held.iter().position(|other| is(other.as_ref(), &self.key)) {
            held.swap_remove(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Busy, LockTable};
    use domain::lock::LockKey;
    use std::fmt;

    /// A key of a kind of the tests, read as its number alone.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct Apple(u32);

    /// A key of another kind, read as its number alone too.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    struct Pear(u32);

    impl LockKey for Apple {}

    impl LockKey for Pear {}

    impl fmt::Display for Apple {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}", self.0)
        }
    }

    impl fmt::Display for Pear {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}", self.0)
        }
    }

    #[test]
    fn a_key_is_held_against_others_until_its_proof_is_dropped() {
        let table = LockTable::new();
        let held = table.exclusive(Apple(1)).unwrap();
        assert_eq!(table.exclusive(Apple(1)).err(), Some(Busy { key: "1".into() }));
        assert!(table.exclusive(Apple(2)).is_ok());
        assert!(held.covers(&Apple(1)) && !held.covers(&Apple(2)));
        drop(held);
        assert!(table.exclusive(Apple(1)).is_ok());
    }

    #[test]
    fn keys_of_two_kinds_that_read_alike_exclude_nothing() {
        let table = LockTable::new();
        let _apple = table.exclusive(Apple(1)).unwrap();
        assert_eq!(Apple(1).to_string(), Pear(1).to_string());
        assert!(table.exclusive(Pear(1)).is_ok());
    }
}
