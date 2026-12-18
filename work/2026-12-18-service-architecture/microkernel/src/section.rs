//! The sections of the configuration: one tree, read by the program from its file, each of whose
//! sections one plugin claims by its name as it registers - the program its own -, the agent side
//! under `agents` alone.

use crate::{error::WiringError, reach::Circle};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;

/// The section under which the agent side's plugins claim theirs: no plugin of the platform reaches
/// it, none of the agent side reaches past it.
const AGENTS: &str = "agents";

/// The configuration's tree, and who claimed which of its sections.
pub(crate) struct Sections {
    tree: Value,
    /// The claimant of each section claimed, by its key (`identity`, `agents.greeter`).
    claimed: BTreeMap<String, String>,
}

impl Sections {
    /// The sections of the tree, none claimed yet.
    pub(crate) fn of(tree: Value) -> Sections {
        Sections { tree, claimed: BTreeMap::new() }
    }

    /// Claims the section `name` as `claimant`'s, of the circle it claims for - under `agents` for
    /// the agent side - and reads it as `C`; left out, it is `C::default()`.
    ///
    /// # Errors
    /// `SectionReserved` if a name has a dot or a claimant of the platform names `agents`;
    /// `RegisteredTwice` if it was claimed before; `SectionUnreadable` if it is not a `C`.
    pub(crate) fn claim<C: DeserializeOwned + Default>(
        &mut self,
        name: &str,
        claimant: String,
        circle: Circle,
    ) -> Result<C, WiringError> {
        if name.contains('.') || (circle == Circle::Platform && name == AGENTS) {
            return Err(WiringError::SectionReserved { section: name.to_owned(), claimant });
        }
        let (key, section) = match circle {
            Circle::Agent => {
                let section = self.tree.get(AGENTS).and_then(|agents| agents.get(name));
                (format!("{AGENTS}.{name}"), section)
            }
            Circle::Platform => (name.to_owned(), self.tree.get(name)),
        };
        let section = section.cloned();
        if let Some(first) = self.claimed.get(&key) {
            let first = first.clone();
            return Err(WiringError::RegisteredTwice {
                what: format!("section {key}"),
                first,
                second: claimant,
            });
        }
        self.claimed.insert(key.clone(), claimant);
        match section {
            None => Ok(C::default()),
            Some(section) => serde_json::from_value(section).map_err(|error| {
                WiringError::SectionUnreadable { section: key, message: error.to_string() }
            }),
        }
    }

    /// Refuses a section none claimed, at the top or under `agents`, naming its key.
    ///
    /// # Errors
    /// `SectionUnclaimed`; `SectionUnreadable` if the tree or `agents` is no table of sections.
    pub(crate) fn all_claimed(&self) -> Result<(), WiringError> {
        let unreadable = |section: &str| WiringError::SectionUnreadable {
            section: section.to_owned(),
            message: "is no table of sections".into(),
        };
        let top = match &self.tree {
            Value::Null => return Ok(()),
            Value::Object(top) => top,
            _ => return Err(unreadable("the configuration")),
        };
        let mut keys: Vec<String> =
            top.keys().filter(|key| *key != AGENTS).map(String::clone).collect();
        match top.get(AGENTS) {
            None => {}
            Some(Value::Object(agents)) => {
                keys.extend(agents.keys().map(|key| format!("{AGENTS}.{key}")));
            }
            Some(_) => return Err(unreadable(AGENTS)),
        }
        match keys.into_iter().find(|key| !self.claimed.contains_key(key)) {
            Some(section) => Err(WiringError::SectionUnclaimed { section }),
            None => Ok(()),
        }
    }
}
