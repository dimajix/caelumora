//! Who sees a part of what an actor produces (issue 133, `Visibility`): an ownership flag beside
//! the classification, not a level of sensitivity.

use serde::{Deserialize, Serialize};

/// Who sees a part of what an actor produces - an ownership flag beside the
/// classification (issue 133). `Owner` is what is never published to a channel: the actor sees
/// it, and whoever may see what the actor saw - in the context panel, and reasoning as it streams
/// (issue 628).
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
}
