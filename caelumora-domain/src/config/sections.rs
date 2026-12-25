//! The sections of the configuration of what joins a program, the plugins' and the libraries'
//! (`Sections`): each claimed by one of them, and read as it claims it.
//!
//! They are made of the configuration, and each is claimed once, by its name. One check over all
//! of them (`require_all_claimed`), which the program runs once it made what it joins, refuses a
//! section nobody claimed: one written for what the program does not join is an error, not
//! ignored.

use super::AppConfig;
use caelumora_factory::{Origin, RegisteredTwice, Registrations};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;

/// The key of the configuration the plugins' sections lie under.
const PLUGINS: &str = "plugins";

/// The key of the configuration the libraries' sections lie under.
const LIBRARIES: &str = "libraries";

/// What claiming or checking a section of the configuration fails with.
#[derive(Debug, thiserror::Error)]
pub enum SectionError {
    #[error(transparent)]
    ClaimedTwice(#[from] RegisteredTwice),
    #[error("Cannot read the section '{key}.{name}' of the configuration")]
    Unreadable {
        key: &'static str,
        name: String,
        #[source]
        cause: serde_json::Error,
    },
    #[error("The configuration has a section '{key}.{name}' that no {claimant} claims")]
    Unclaimed { key: &'static str, name: String, claimant: &'static str },
}

/// The sections of the configuration of what joins a program: each claimed by one of them, and
/// read as it claims it.
pub struct Sections {
    /// The plugins' sections not claimed yet.
    plugins: BTreeMap<String, Value>,
    /// The libraries' sections, which no library claims yet: each is refused.
    libraries: BTreeMap<String, Value>,
    /// Those claimed, by their keys (`plugins.models`).
    claimed: Registrations<String, ()>,
}

impl Sections {
    /// The sections of `config`, the plugins' (`plugins`) and the libraries' (`libraries`), none
    /// claimed yet.
    pub fn of(config: &AppConfig) -> Self {
        let claimed = Registrations::new(|key| format!("The section '{key}' of the configuration"));
        Self { plugins: config.plugins.clone(), libraries: config.libraries.clone(), claimed }
    }

    /// Claims the plugins' section `name` as the plugin `claimant`'s, and reads it as `C`; left
    /// out, it is `C::default()`.
    ///
    /// # Errors
    /// `ClaimedTwice` if it was claimed before; `Unreadable` if it is not a `C`.
    pub fn claim<C: DeserializeOwned + Default>(
        &mut self,
        name: &str,
        claimant: &'static str,
    ) -> Result<C, SectionError> {
        self.claimed.insert(format!("{PLUGINS}.{name}"), (), Origin::Plugin(claimant))?;
        match self.plugins.remove(name) {
            Some(section) => serde_json::from_value(section).map_err(|cause| {
                SectionError::Unreadable { key: PLUGINS, name: name.to_string(), cause }
            }),
            None => Ok(C::default()),
        }
    }

    /// Requires that every section was claimed: one written for what the program does not join
    /// would be read by nobody.
    ///
    /// # Errors
    /// `Unclaimed`, naming a section none claimed, a plugin's before a library's.
    pub fn require_all_claimed(&self) -> Result<(), SectionError> {
        let unclaimed = |key, claimant, sections: &BTreeMap<String, Value>| {
            sections.keys().next().map(|name| SectionError::Unclaimed {
                key,
                name: name.clone(),
                claimant,
            })
        };
        let plugins = unclaimed(PLUGINS, "plugin", &self.plugins);
        match plugins.or_else(|| unclaimed(LIBRARIES, "library", &self.libraries)) {
            Some(unclaimed) => Err(unclaimed),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    struct Limits {
        max: usize,
    }

    /// Sections of plugins with one section, `subagents`.
    fn sections() -> Sections {
        let mut config = AppConfig::default();
        config.plugins.insert("subagents".into(), json!({ "max": 3 }));
        Sections::of(&config)
    }

    #[test]
    fn a_section_is_read_as_it_is_claimed_and_one_left_out_is_its_default() {
        let mut sections = sections();
        let read: Limits = sections.claim("subagents", "subagents").unwrap();
        assert_eq!(read, Limits { max: 3 }, "the section is read as written");
        let absent: Limits = sections.claim("models", "model").unwrap();
        assert_eq!(absent, Limits::default(), "a section left out is the default");
        sections.require_all_claimed().expect("every section is claimed");
    }

    #[test]
    fn a_section_claimed_twice_or_by_nobody_is_refused() {
        let mut sections = sections();
        sections.require_all_claimed().expect_err("the section is claimed by nobody yet");
        let _: Limits = sections.claim("subagents", "subagents").unwrap();
        let again = sections.claim::<Limits>("subagents", "other");
        let again = again.expect_err("a section is claimed once").to_string();
        assert_eq!(
            again,
            "The section 'plugins.subagents' of the configuration is registered by the plugin \
             subagents and again by the plugin other",
            "the refusal names the section and both claimants"
        );
    }

    #[test]
    fn a_plugin_s_section_is_named_before_a_library_s() {
        let mut config = AppConfig::default();
        config.plugins.insert("modelz".into(), json!({}));
        config.libraries.insert("vault".into(), json!({}));
        let error = Sections::of(&config).require_all_claimed();
        let error = error.expect_err("neither is claimed").to_string();
        assert_eq!(
            error, "The configuration has a section 'plugins.modelz' that no plugin claims",
            "the plugin's section first"
        );
    }

    #[test]
    fn a_section_that_is_not_what_is_claimed_is_refused() {
        let mut sections = sections();
        let error = sections.claim::<Vec<String>>("subagents", "subagents");
        let error = error.expect_err("the section is no list").to_string();
        assert_eq!(error, "Cannot read the section 'plugins.subagents' of the configuration");
    }

    #[test]
    fn a_section_of_a_library_none_claims_is_refused_naming_it() {
        let mut config = AppConfig::default();
        config.libraries.insert("vault".into(), json!({}));
        let error = Sections::of(&config).require_all_claimed();
        let error = error.expect_err("no library claims it").to_string();
        assert_eq!(
            error, "The configuration has a section 'libraries.vault' that no library claims",
            "the refusal names the section and whose it would be"
        );
    }
}
