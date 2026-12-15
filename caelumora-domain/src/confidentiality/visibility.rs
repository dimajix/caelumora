//! Who sees a part of what an actor produces (issue 133, `Visibility`): an ownership flag beside
//! the classification, not a level of sensitivity.

use crate::query::FieldValue;
use serde::{Deserialize, Serialize};

/// Who sees a part of what an actor produces - an ownership flag beside the
/// classification (issue 133). `Owner` is what is never published to a channel: the actor sees
/// it, and whoever may see what the actor saw - in the context panel, and in the channel
/// (issues 628, 651). The same scale says how far a reader sees (issue 651), as a classification
/// says both what a message is and what a destination may read: a part is shown to a reader who
/// sees at least as far as it is visible (`shown_to`) - of a message, its reasoning, its calls,
/// their arguments and their results (`Message::as_seen_by`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Published to the channel, which may read it as it reads the channel.
    #[default]
    Channel,
    /// Only the actor and its owner.
    Owner,
}

impl Visibility {
    pub fn is_channel(&self) -> bool {
        *self == Visibility::Channel
    }

    /// Whether a part this visible is shown to a reader who sees as far as `reader`.
    pub(crate) fn shown_to(self, reader: Visibility) -> bool {
        self == Visibility::Channel || reader == Visibility::Owner
    }
}

/// A visibility as a query compares it: as serde writes it, `"owner"`.
impl From<Visibility> for FieldValue {
    fn from(visibility: Visibility) -> Self {
        FieldValue::from(match visibility {
            Visibility::Channel => "channel",
            Visibility::Owner => "owner",
        })
    }
}
