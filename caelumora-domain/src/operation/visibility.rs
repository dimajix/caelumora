//! Who sees the calls of an operation (`ToolVisibility`, issues 54, 133, 281), as its description
//! declares it (issue 645).

use crate::confidentiality::Visibility;
use serde::{Deserialize, Serialize};

/// Who sees a tool's calls (issues 54, 133, 281): the call itself - that
/// the tool was called -, its arguments, and its result. Neither the
/// arguments nor the result are seen by more than the call. The agent keeps
/// every call in full; what it publishes to its channel is redacted by
/// these flags (`Message::published`). How sensitive a result is, is
/// another question: its classification (`ToolCallResult::classification`,
/// issue 133).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolVisibility {
    pub call: Visibility,
    pub arguments: Visibility,
    pub result: Visibility,
}

impl ToolVisibility {
    /// Call, arguments and result are published to the channel.
    pub const SHOWN: ToolVisibility = ToolVisibility {
        call: Visibility::Channel,
        arguments: Visibility::Channel,
        result: Visibility::Channel,
    };
    /// Others may see that the tool was called and with what, but not what
    /// it returned.
    pub const WITHOUT_RESULT: ToolVisibility = ToolVisibility {
        call: Visibility::Channel,
        arguments: Visibility::Channel,
        result: Visibility::Owner,
    };
    /// Others may see that the tool was called, but not with what or what
    /// it returned.
    pub const CALL_ONLY: ToolVisibility = ToolVisibility {
        call: Visibility::Channel,
        arguments: Visibility::Owner,
        result: Visibility::Owner,
    };
    /// Nothing of the call leaves the agent.
    pub const HIDDEN: ToolVisibility = ToolVisibility {
        call: Visibility::Owner,
        arguments: Visibility::Owner,
        result: Visibility::Owner,
    };

    /// Whether all of the call is published to the channel (`SHOWN`).
    pub fn is_shown(&self) -> bool {
        *self == Self::SHOWN
    }
}

impl Default for ToolVisibility {
    fn default() -> Self {
        Self::SHOWN
    }
}
