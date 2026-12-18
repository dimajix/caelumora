//! What a lock names (`LockKey`): one object of a kind, which a procedure, or a service's own act,
//! holds against the others.

use std::{fmt, hash::Hash};

/// What a lock names: one object of a kind - its id, or the name it is yet to be made by -, told
/// apart from the keys of other kinds by its type and from its own kind's by its value, never by
/// how it reads; named in messages as it reads (`Display`).
pub trait LockKey: Clone + Eq + Hash + fmt::Display + Send + Sync + 'static {}
