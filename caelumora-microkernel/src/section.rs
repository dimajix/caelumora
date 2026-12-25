//! The sections of a program's configuration (`Sections`): those of each trust, each claimed by the
//! plugin of its name as it registers, and read as it claims it (`Claims`).
//!
//! The program gives them as it makes its `MicrokernelBuilder`, so that none is built without. A
//! plugin claims its own section among those of its own trust alone, so that the agent side reads
//! nothing of the platform's. Once every plugin registered, a section none claimed is refused: one
//! written for what the program does not join is an error, not ignored.

use crate::error::WiringError;
use crate::reach::Trust;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;

/// The sections of a program's configuration, by the trust of the plugins that claim them, each by
/// the name of its plugin; `Sections::default()` for none.
#[derive(Debug, Default)]
pub struct Sections {
    /// The sections of the plugins of the platform, which lie under `plugins`.
    pub platform: BTreeMap<String, Value>,
    /// The sections of the plugins of the agent side, which lie under `libraries`.
    pub agent_side: BTreeMap<String, Value>,
}

/// The key of the configuration the sections of `trust` lie under, as messages name them.
const fn key_of(trust: Trust) -> &'static str {
    match trust {
        Trust::Platform => "plugins",
        Trust::AgentSide => "libraries",
    }
}

/// The sections of a program as they are claimed: those not claimed yet, and who claimed which.
pub(crate) struct Claims {
    unclaimed: Sections,
    /// The claimant of each section claimed, by its key (`plugins.model`).
    claimants: BTreeMap<String, String>,
}

impl Claims {
    /// The claims of `sections`, none made yet.
    pub fn of(sections: Sections) -> Self {
        Self { unclaimed: sections, claimants: BTreeMap::new() }
    }

    /// Claims the section `name` of `trust` as `claimant`'s, and reads it as `C`; left out, it is
    /// `C::default()`.
    ///
    /// # Errors
    /// `RegisteredTwice` naming both claimants if it was claimed before; `SectionUnreadable` if it
    /// is not a `C`.
    pub fn claim<C: DeserializeOwned + Default>(
        &mut self,
        trust: Trust,
        name: &str,
        claimant: String,
    ) -> Result<C, WiringError> {
        let section = format!("{}.{name}", key_of(trust));
        if let Some(first) = self.claimants.get(&section) {
            let what = format!("the section '{section}' of the configuration");
            let first = first.clone();
            return Err(WiringError::RegisteredTwice { what, first, again: claimant });
        }
        self.claimants.insert(section.clone(), claimant);
        match self.unclaimed_of(trust).remove(name) {
            Some(value) => serde_json::from_value(value)
                .map_err(|source| WiringError::SectionUnreadable { section, source }),
            None => Ok(C::default()),
        }
    }

    /// Requires that every section was claimed: one written for what the program does not join
    /// would be read by nobody.
    ///
    /// # Errors
    /// `SectionUnclaimed`, naming a section none claimed, the platform's before the agent side's.
    pub fn require_all_claimed(&self) -> Result<(), WiringError> {
        let Sections { platform, agent_side } = &self.unclaimed;
        let first = |trust, sections: &BTreeMap<String, Value>| {
            sections.keys().next().map(|name| format!("{}.{name}", key_of(trust)))
        };
        let unclaimed =
            first(Trust::Platform, platform).or_else(|| first(Trust::AgentSide, agent_side));
        match unclaimed {
            Some(section) => Err(WiringError::SectionUnclaimed { section }),
            None => Ok(()),
        }
    }

    /// The sections of `trust` not claimed yet.
    fn unclaimed_of(&mut self, trust: Trust) -> &mut BTreeMap<String, Value> {
        match trust {
            Trust::Platform => &mut self.unclaimed.platform,
            Trust::AgentSide => &mut self.unclaimed.agent_side,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;
    use std::error::Error;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    struct Limits {
        max: usize,
    }

    /// Claims of the sections of the platform with one section, `subagents`.
    fn claims() -> Claims {
        let platform = BTreeMap::from([("subagents".to_string(), json!({ "max": 3 }))]);
        Claims::of(Sections { platform, ..Sections::default() })
    }

    #[test]
    fn a_section_is_read_as_it_is_claimed_and_one_left_out_is_its_default() {
        let mut claims = claims();
        let read: Limits = claims.claim(Trust::Platform, "subagents", "a".into()).unwrap();
        assert_eq!(read, Limits { max: 3 }, "the section is read as written");
        let absent: Limits = claims.claim(Trust::Platform, "model", "b".into()).unwrap();
        assert_eq!(absent, Limits::default(), "a section left out is the default");
        claims.require_all_claimed().expect("every section is claimed");
    }

    #[test]
    fn a_section_claimed_twice_or_by_nobody_is_refused() {
        let mut claims = claims();
        let unclaimed = claims.require_all_claimed().expect_err("claimed by nobody yet");
        assert_eq!(
            unclaimed.to_string(),
            "the configuration has a section 'plugins.subagents' that nobody claims",
            "the refusal names the section"
        );
        let claimant = "the plugin subagents".to_string();
        let _: Limits = claims.claim(Trust::Platform, "subagents", claimant).unwrap();
        let again = claims.claim::<Limits>(Trust::Platform, "subagents", "the plugin x".into());
        assert_eq!(
            again.expect_err("a section is claimed once").to_string(),
            "the section 'plugins.subagents' of the configuration is registered by the plugin \
             subagents and again by the plugin x",
            "the refusal names the section and both claimants"
        );
    }

    #[test]
    fn a_trust_claims_among_its_own_sections_alone() {
        let agent_side = BTreeMap::from([("vault".to_string(), json!({ "max": 1 }))]);
        let platform = BTreeMap::from([("subagents".to_string(), json!({ "max": 3 }))]);
        let mut claims = Claims::of(Sections { platform, agent_side });
        let other: Limits = claims.claim(Trust::AgentSide, "subagents", "a".into()).unwrap();
        assert_eq!(other, Limits::default(), "the platform's section is not the agent side's");
        let _: Limits = claims.claim(Trust::Platform, "subagents", "b".into()).unwrap();
        let unclaimed = claims.require_all_claimed().expect_err("the agent side's is not");
        assert_eq!(
            unclaimed.to_string(),
            "the configuration has a section 'libraries.vault' that nobody claims",
            "the agent side's section is claimed among its own"
        );
    }

    #[test]
    fn the_platform_s_section_is_named_before_the_agent_side_s() {
        let agent_side = BTreeMap::from([("vault".to_string(), json!({}))]);
        let platform = BTreeMap::from([("subagents".to_string(), json!({}))]);
        let error = Claims::of(Sections { platform, agent_side }).require_all_claimed();
        assert_eq!(
            error.expect_err("neither is claimed").to_string(),
            "the configuration has a section 'plugins.subagents' that nobody claims",
            "the platform's section first"
        );
    }

    #[test]
    fn a_section_that_is_not_what_is_claimed_is_refused_naming_it() {
        let mut claims = claims();
        let error = claims.claim::<Vec<String>>(Trust::Platform, "subagents", "a".into());
        let error = error.expect_err("the section is no list");
        assert_eq!(
            error.to_string(),
            "cannot read the section 'plugins.subagents' of the configuration",
            "the refusal names the section"
        );
        assert!(error.source().is_some(), "with what serde found wrong");
    }
}
