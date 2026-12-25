//! What is registered of one sort, each under its key once, with who registered it
//! (`Registrations`, `Registrar`).
//!
//! A sort is component kinds, services, sections of the configuration or backends of a service. A
//! second registration under a key that is taken is refused (`RegisteredTwice`) and the first kept,
//! so that what a program is built of does not depend on the order its plugins register in.

use crate::error::RegisteredTwice;
use std::borrow::Borrow;
use std::collections::hash_map::{self, Entry};
use std::collections::HashMap;
use std::hash::Hash;
use std::{fmt, iter};

/// Who registered something: the kernel, a plugin of the platform or of the agent side, or a test.
///
/// A plugin of the agent side is trusted for its honesty alone: what it registers is kept to its
/// side by the rules that read its registrar.
#[derive(Debug, Clone, Copy)]
pub enum Registrar {
    Kernel,
    Platform(&'static str),
    AgentSide(&'static str),
    #[cfg(any(test, feature = "test-support"))]
    Test,
}

impl Registrar {
    /// Whether a plugin of the agent side registered it.
    pub fn is_agent_side(self) -> bool {
        matches!(self, Self::AgentSide(_))
    }
}

impl fmt::Display for Registrar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kernel => f.write_str("the kernel"),
            Self::Platform(name) => write!(f, "the plugin {name}"),
            Self::AgentSide(name) => write!(f, "the plugin {name} of the agent side"),
            #[cfg(any(test, feature = "test-support"))]
            Self::Test => f.write_str("the test"),
        }
    }
}

/// What is registered of one sort, each under its key once, with who registered it.
#[derive(Clone)]
pub struct Registrations<K, V> {
    entries: HashMap<K, (V, Registrar)>,
    /// What a key names, for the message of a refusal: "The component kind 'echo'".
    describe: fn(&K) -> String,
}

impl<K: Eq + Hash, V> Registrations<K, V> {
    /// None registered yet; `describe` says what a key names in a refusal.
    pub fn new(describe: fn(&K) -> String) -> Self {
        Self { entries: HashMap::new(), describe }
    }

    /// Registers `value` under `key` as `registrar`'s, unless something is registered under it
    /// already: the first is kept then.
    ///
    /// # Errors
    /// `RegisteredTwice`, naming the key and who registered it each time.
    pub fn insert(
        &mut self,
        key: K,
        value: V,
        registrar: Registrar,
    ) -> Result<(), RegisteredTwice> {
        match self.entries.entry(key) {
            Entry::Occupied(first) => {
                Err(RegisteredTwice::new((self.describe)(first.key()), first.get().1, registrar))
            }
            Entry::Vacant(place) => {
                place.insert((value, registrar));
                Ok(())
            }
        }
    }

    /// What is registered under `key`.
    pub fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.entries.get(key).map(|(value, _)| value)
    }

    /// Whether something is registered under `key`.
    pub fn contains<Q>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.entries.contains_key(key)
    }

    /// Who registered what is registered under `key`.
    pub fn registrar_of<Q>(&self, key: &Q) -> Option<Registrar>
    where
        K: Borrow<Q>,
        Q: Eq + Hash + ?Sized,
    {
        self.entries.get(key).map(|(_, registrar)| *registrar)
    }

    /// Everything registered, with its key and who registered it, in no order.
    pub fn iter(&self) -> impl Iterator<Item = (&K, &V, Registrar)> {
        self.entries.iter().map(|(key, (value, registrar))| (key, value, *registrar))
    }

    /// How many are registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether none is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What is registered, by its key, in no order.
impl<K, V> IntoIterator for Registrations<K, V> {
    type Item = (K, V);
    type IntoIter =
        iter::Map<hash_map::IntoIter<K, (V, Registrar)>, fn((K, (V, Registrar))) -> (K, V)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter().map(|(key, (value, _))| (key, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_registered_again_keeps_the_first_and_names_both_registrants() {
        let mut kinds = Registrations::new(|kind: &String| format!("The kind '{kind}'"));
        kinds.insert("echo".to_string(), 1, Registrar::Kernel).expect("registered once");
        let again = kinds
            .insert("echo".to_string(), 2, Registrar::Platform("loud"))
            .expect_err("registered twice");
        assert_eq!(
            again.to_string(),
            "The kind 'echo' is registered by the kernel and again by the plugin loud"
        );
        assert_eq!(kinds.get("echo"), Some(&1), "the first is kept");
        assert_eq!(kinds.len(), 1);
    }
}
