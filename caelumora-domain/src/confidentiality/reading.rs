//! How far a reader reads what lies at a place (issues 133, 134, 421): the places a copy goes
//! between (`Place`) and the bound of a reading (`Reading`).

use super::{Classification, Clearances, Compartments};
use crate::channel::{Channel, ChannelId};
use crate::privacy::SessionPrivacy;
use std::fmt;

/// One side of a copy (`ConfidentialityQuestions::may_copy_information`): a channel, the
/// classification of what is read there or of the channel that reads, and
/// the session it belongs to as privacy sees it (issue 134). Whether two
/// places are one channel, or in one session, is told by their ids.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub channel: ChannelId,
    pub classification: Classification,
    pub session: SessionPrivacy,
}

impl Place {
    /// Where `channel` lies, in a session that privacy sees as `session`, classified as the
    /// channel is: what is read when the channel is read.
    pub fn of(channel: &Channel, session: SessionPrivacy) -> Self {
        Self { channel: channel.id, classification: channel.classification.clone(), session }
    }
}

/// How far a reader reads what lies at a place (issues 133, 421, 655): the whole, what was released
/// to it - each entry classified so that it flows into the reader's bound (`Clearances`) -, or
/// nothing. A reader's relation to a channel: the bound is the reader's - an agent's its place's
/// classification, a person's their clearances -, the channel decides whether it holds at all (its
/// session's consent) or is not needed (it flows whole). Asked of a `ConfidentialityPolicy` as
/// what of a channel may be copied into a place, or how far someone is cleared, once; data rather
/// than a decision for each entry, so that a store reads only what may be read (`HistoryField`).
/// How far, not who reads - that is `history::Reader`, whom a store gives which entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Whole,
    Released(Clearances),
    Nothing,
}

impl Reading {
    /// Whether the reader reads what is classified `classification`, with
    /// the configured `compartments`.
    pub fn admits(&self, classification: &Classification, compartments: &Compartments) -> bool {
        match self {
            Reading::Whole => true,
            Reading::Released(bound) => bound.admits(classification, compartments),
            Reading::Nothing => false,
        }
    }

    /// What both this reading and `limit` let read: the whole yields to the other, nothing to
    /// nothing, and two releases to their clearances within each other (`Clearances::within`).
    pub fn within(&self, limit: &Reading) -> Reading {
        match (self, limit) {
            (Reading::Nothing, _) | (_, Reading::Nothing) => Reading::Nothing,
            (Reading::Whole, other) | (other, Reading::Whole) => other.clone(),
            (Reading::Released(own), Reading::Released(other)) => {
                Reading::Released(own.within(other))
            }
        }
    }
}

/// `whole`, `nothing`, or the bound of what was released (`Clearances`).
impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Reading::Whole => f.write_str("whole"),
            Reading::Released(bound) => write!(f, "{bound}"),
            Reading::Nothing => f.write_str("nothing"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confidentiality::testing::{classified, organisation};
    use crate::confidentiality::Confidentiality::*;

    #[test]
    fn a_reading_within_a_limit_reads_what_both_read() {
        let compartments = organisation();
        let hr = Reading::Released(Clearances::up_to(classified(Confidential, &["hr"])));
        let internal = Reading::Released(Clearances::up_to(Classification::general(Internal)));
        let readings = [Reading::Whole, Reading::Nothing, hr, internal];
        let samples = [
            Classification::PUBLIC,
            Classification::general(Internal),
            Classification::general(Confidential),
            classified(Internal, &["hr"]),
            classified(Confidential, &["finance"]),
        ];
        for own in &readings {
            for limit in &readings {
                let within = own.within(limit);
                for classification in &samples {
                    assert_eq!(
                        within.admits(classification, &compartments),
                        own.admits(classification, &compartments)
                            && limit.admits(classification, &compartments),
                        "{classification} within {own:?} and {limit:?}"
                    );
                }
            }
        }
        assert_eq!(Reading::Whole.within(&Reading::Whole), Reading::Whole, "the whole stays");
    }
}
