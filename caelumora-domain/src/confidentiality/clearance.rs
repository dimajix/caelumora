//! Who may see what (issue 133): the clearances of all of someone's roles (`Clearance`,
//! `Clearances`), judged by the flow rule (issue 654).

use super::{Classification, ClassificationError, Compartment, Compartments, Confidentiality};
use serde::{Deserialize, Serialize};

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
    /// Whether this clearance sees what is classified `classification`: what may flow into what
    /// it is cleared for, read as a classification (`Classification::flows_to`, issue 654) - what
    /// is general of at most its level, and what has compartments of at most its level if its
    /// compartment reads one of them.
    fn sees(&self, classification: &Classification, compartments: &Compartments) -> bool {
        // `public` with a compartment is no classification, and refused when a clearance is read;
        // one built so in code sees nothing but what is public, which everybody sees
        // (`Clearances::admits`).
        Classification::new(self.level, self.compartment.clone())
            .is_ok_and(|cleared| classification.flows_to(&cleared, compartments))
    }
}

/// Everything someone is cleared for: the clearances of all their roles
/// (issue 133). Empty: only what is public.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clearances(Vec<Clearance>);

impl Clearances {
    /// These clearances.
    pub(crate) fn new(clearances: Vec<Clearance>) -> Self {
        Self(clearances)
    }

    /// Whether what is classified `classification` may be seen - by one of
    /// the clearances, or because it is public.
    pub fn admits(&self, classification: &Classification, compartments: &Compartments) -> bool {
        classification.level() == Confidentiality::Public
            || self.0.iter().any(|c| c.sees(classification, compartments))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confidentiality::testing::{classified, compartment, organisation};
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
            Clearances::default().admits(&Classification::general(Public), &compartments),
            "public is public"
        );
        assert!(
            !Clearances::default().admits(&Classification::general(Internal), &compartments),
            "without a clearance only that"
        );
        let management = Clearances::new(vec![clearance(Internal, Some("hr_management"))]);
        assert!(
            management.admits(&classified(Internal, &["finance"]), &compartments),
            "through what it reads"
        );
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
