//! Who may see what (issue 133): a clearance a role grants (`Clearance`), and the bound of a
//! reader - what flows into one of a set of classifications (`Clearances`, issues 654, 655).

use super::{Classification, ClassificationError, Compartment, Compartments, Confidentiality};
use serde::{Deserialize, Serialize};
use std::fmt;

/// What someone may see (issue 133): what may flow into what is classified `level`, in
/// `compartment` if it has one (issue 654) - what is general up to `level`, and with a
/// compartment what is published to one it reads. Whoever is cleared for a compartment sees what
/// is general of its level, which every channel of the compartment may be given anyway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ClearanceFields")]
pub struct Clearance {
    pub level: Confidentiality,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compartment: Option<Compartment>,
}

/// A clearance as it is written down, checked when it is read: as a classification is
/// (`Classification::new`), since it is read as one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearanceFields {
    level: Confidentiality,
    #[serde(default)]
    compartment: Option<Compartment>,
}

impl TryFrom<ClearanceFields> for Clearance {
    type Error = ClassificationError;

    fn try_from(fields: ClearanceFields) -> Result<Self, Self::Error> {
        let ClearanceFields { level, compartment } = fields;
        Classification::new(level, compartment.clone())?;
        Ok(Self { level, compartment })
    }
}

impl Clearance {
    /// What this clearance is read as (issue 654): what flows into it is what it sees. `None` for
    /// `public` with a compartment, which is no classification, and refused when a clearance is
    /// read; one built so in code sees nothing but what is public, which everybody sees.
    fn classification(&self) -> Option<Classification> {
        Classification::new(self.level, self.compartment.clone()).ok()
    }
}

/// What a reader may read up to (issues 133, 655): what flows into one of these classifications
/// (`Classification::flows_to`) - `public` always among them, which everybody sees. A person's
/// from the clearances of all their roles, each read as a classification (`Roles::clearances_of`);
/// an agent's, reading from its place, from the place's classification (`up_to`). One scale for
/// both, so that what is released to a reader is told alike, whoever reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clearances(Vec<Classification>);

impl Clearances {
    /// What the clearances `clearances` see, each read as a classification.
    pub(crate) fn new(clearances: Vec<Clearance>) -> Self {
        Self::of(clearances.iter().filter_map(Clearance::classification))
    }

    /// What flows into `classification`: the bound of a reader at a place so classified.
    pub fn up_to(classification: Classification) -> Self {
        Self::of([classification])
    }

    /// What both these and `limit` admit: for each pair of their classifications the one into
    /// which flows what flows into both (`Classification::fitted_into`) - the bound of a caller
    /// limited to roles, by those of its owner and by those of its limit.
    pub fn within(&self, limit: &Clearances) -> Self {
        Self::of(self.0.iter().flat_map(|own| limit.0.iter().map(|other| own.fitted_into(other))))
    }

    /// Whether what is classified `classification` flows into one of these, with the configured
    /// `compartments`.
    pub fn admits(&self, classification: &Classification, compartments: &Compartments) -> bool {
        self.0.iter().any(|into| classification.flows_to(into, compartments))
    }

    /// The classifications into one of which what these admit flows, `public` among them.
    pub(crate) fn classifications(&self) -> &[Classification] {
        &self.0
    }

    /// What flows into one of `classifications`, or is public: each once.
    fn of(classifications: impl IntoIterator<Item = Classification>) -> Self {
        let mut bound = vec![Classification::PUBLIC];
        for classification in classifications {
            if !bound.contains(&classification) {
                bound.push(classification);
            }
        }
        Self(bound)
    }
}

/// The classifications of the bound but `public`, which every bound holds, as one of them:
/// `internal or confidential {hr}`; `public` where there are none.
impl fmt::Display for Clearances {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let beyond: Vec<String> = self
            .0
            .iter()
            .filter(|classification| **classification != Classification::PUBLIC)
            .map(Classification::to_string)
            .collect();
        match beyond.is_empty() {
            true => write!(f, "{}", Classification::PUBLIC),
            false => f.write_str(&beyond.join(" or ")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confidentiality::testing::{classified, compartment, organisation};
    use std::iter;
    use Confidentiality::*;

    fn compartment_named(name: &str) -> Compartment {
        compartment(name)
    }

    #[test]
    fn a_clearance_sees_per_compartment_up_to_its_own_level() {
        let compartments = organisation();
        let clearance = |level, compartment: Option<&str>| Clearance {
            level,
            compartment: compartment.map(compartment_named),
        };
        // Alice: internal of sales, confidential of HR - and with it what is general up to
        // confidential -, and what is general up to internal.
        let alice = Clearances::new(vec![
            clearance(Internal, Some("sales")),
            clearance(Confidential, Some("hr")),
            clearance(Internal, None),
        ]);
        assert!(alice.admits(&classified(Confidential, &["hr"]), &compartments));
        assert!(
            !alice.admits(&classified(Confidential, &["sales"]), &compartments),
            "only internal of sales"
        );
        assert!(alice.admits(&classified(Internal, &["sales"]), &compartments));
        assert!(
            alice.admits(&classified(Confidential, &["finance"]), &compartments),
            "HR reads finance"
        );
        assert!(
            alice.admits(&classified(Confidential, &["hr", "sales"]), &compartments),
            "published to HR too"
        );
        assert!(
            !alice.admits(&classified(Internal, &["hr_management"]), &compartments),
            "not hers"
        );
        assert!(alice.admits(&Classification::general(Internal), &compartments));
        assert!(
            alice.admits(&Classification::general(Confidential), &compartments),
            "what is general flows into HR's channels: cleared for them, she sees it (issue 654)"
        );
        let hr_only = Clearances::new(vec![clearance(Internal, Some("hr"))]);
        assert!(
            hr_only.admits(&Classification::general(Internal), &compartments),
            "a compartment alone sees what is general of its level"
        );
        assert!(
            !hr_only.admits(&Classification::general(Confidential), &compartments),
            "but not above it"
        );
        assert!(
            !Clearances::new(vec![clearance(Confidential, None)])
                .admits(&classified(Internal, &["hr"]), &compartments),
            "what is published to a compartment, only whoever is cleared for one reading it"
        );
        assert!(
            Clearances::new(vec![]).admits(&Classification::general(Public), &compartments),
            "public is public"
        );
        assert!(
            !Clearances::new(vec![]).admits(&Classification::general(Internal), &compartments),
            "without a clearance only that"
        );
        let management = Clearances::new(vec![clearance(Internal, Some("hr_management"))]);
        assert!(
            management.admits(&classified(Internal, &["finance"]), &compartments),
            "through what it reads"
        );
    }

    /// Every classification of the organisation's compartments: public, and each other level with
    /// each set of them.
    fn every_classification() -> Vec<Classification> {
        let names = ["hr_management", "hr", "finance", "sales"];
        let named = |set: usize| (0..names.len()).filter(move |i| set & 1 << i != 0);
        let sets: Vec<Vec<&str>> =
            (0..1 << names.len()).map(|set| named(set).map(|i| names[i]).collect()).collect();
        let levels = [Internal, Confidential, StrictlyConfidential];
        let classified_so = levels.iter().flat_map(|l| sets.iter().map(|s| classified(*l, s)));
        iter::once(Classification::PUBLIC).chain(classified_so).collect()
    }

    #[test]
    fn clearances_within_a_limit_admit_exactly_what_both_admit() {
        let compartments = organisation();
        let every = every_classification();
        let clearance = |level, compartment: Option<&str>| Clearance {
            level,
            compartment: compartment.map(compartment_named),
        };
        let bounds: Vec<Clearances> = every
            .iter()
            .cloned()
            .map(Clearances::up_to)
            .chain([
                Clearances::new(vec![]),
                Clearances::new(vec![
                    clearance(Internal, Some("sales")),
                    clearance(Confidential, Some("hr")),
                    clearance(Internal, None),
                ]),
                Clearances::new(vec![
                    clearance(Confidential, None),
                    clearance(Internal, Some("hr")),
                ]),
            ])
            .collect();
        for own in &bounds {
            for limit in &bounds {
                let within = own.within(limit);
                for classification in &every {
                    assert_eq!(
                        within.admits(classification, &compartments),
                        own.admits(classification, &compartments)
                            && limit.admits(classification, &compartments),
                        "{classification} within {own:?} and {limit:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_clearance_is_read_as_a_classification_is() {
        let read = |json| serde_json::from_value::<Clearance>(json);
        assert!(
            read(serde_json::json!({"level": "public", "compartment": "hr"})).is_err(),
            "public takes no compartment"
        );
        assert!(read(serde_json::json!({"level": "confidential", "compartment": "hr"})).is_ok());
        assert!(read(serde_json::json!({"level": "internal", "colour": "red"})).is_err());
        let cleared = Clearance { level: Internal, compartment: Some(compartment_named("hr")) };
        let written = serde_json::to_value(&cleared).unwrap();
        assert_eq!(written, serde_json::json!({"level": "internal", "compartment": "hr"}));
        assert_eq!(read(written).unwrap(), cleared, "as it was written");
    }
}
