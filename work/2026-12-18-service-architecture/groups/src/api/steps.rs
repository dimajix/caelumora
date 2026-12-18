//! The steps a procedure takes on groups, as part of a change across services.

use crate::api::GroupError;
use domain::{GroupId, UserId, lock::LockKey};
use entity::Compensated;
use locks::api::Locked;
use std::fmt;

/// The name of a group as a lock holds it: a group that is yet to be made has no id, and two
/// changes making groups of one name exclude each other by it. Today's Caelumora locks no group -
/// its `Key` holds the graph of a session and the projects -, so the key exercises the mechanism
/// alone.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GroupName(pub String);

impl LockKey for GroupName {}

impl fmt::Display for GroupName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "group named {:?}", self.0)
    }
}

/// What a procedure changes of groups, step by step: each step enforces what a group is, locks
/// nothing and asks nobody - the caller holds the lock and asked ahead -, is whole or nothing by
/// itself and returns how it is taken back.
pub trait GroupSteps: Send + Sync {
    /// Makes a group of the name `locked` covers, with the members; a name taken is refused.
    /// Taken back, the group is removed.
    ///
    /// # Errors
    /// `Exists` where a group of the name exists.
    fn create(
        &self,
        locked: &Locked<'_, GroupName>,
        members: Vec<UserId>,
    ) -> Result<Compensated<GroupId>, GroupError>;
}
