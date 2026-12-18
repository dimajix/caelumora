//! The vocabulary every crate of the prototype shares: ids, what a refusal says, what it is to be
//! stored (`store`) and what a lock names (`lock`).

pub mod lock;
pub mod store;

use crate::lock::LockKey;
use std::{error::Error, fmt};

/// The id of a user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UserId(pub u32);

/// The id of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub u32);

/// A user locked by the prototype's scenarios: today's Caelumora locks no user - its `Key` holds
/// the graph of a session and the projects -, so the key exercises the mechanism alone.
impl LockKey for UserId {}

impl fmt::Display for UserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "user {}", self.0)
    }
}

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "group {}", self.0)
    }
}

/// What a refusal says: the act refused, not why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The act refused, as the policy was asked it (`rename user`).
    pub act: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "refused: {}", self.act)
    }
}

impl Error for Refused {}
