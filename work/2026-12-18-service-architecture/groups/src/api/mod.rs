//! The interfaces of the groups service: the views of the groups and the steps a procedure takes
//! on them.

mod steps;

pub use steps::{GroupName, GroupSteps};

use domain::{GroupId, UserId};
use security::api::SecurityContext;
use std::{error::Error, fmt};

/// A group of users: the kind the groups service keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// Its id.
    pub id: GroupId,
    /// Its name, which no other group has.
    pub name: String,
    /// The users it has, in the order it was made with.
    pub members: Vec<UserId>,
}

/// How an act on groups fails.
#[derive(Debug, PartialEq, Eq)]
pub enum GroupError {
    /// No such group - or none the caller may see, which is told alike.
    NotFound(GroupId),
    /// A group of the name exists already.
    Exists(String),
}

impl fmt::Display for GroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GroupError::NotFound(id) => write!(f, "no {id}"),
            GroupError::Exists(name) => write!(f, "a group {name:?} exists"),
        }
    }
}

impl Error for GroupError {}

/// The groups, read in someone's name: the service's views.
pub trait Groups: Send + Sync {
    /// The group, if the caller may read it; one it may not is not found.
    ///
    /// # Errors
    /// `NotFound` where there is no such group, or none the caller may read.
    fn load(&self, context: &SecurityContext, id: GroupId) -> Result<Group, GroupError>;

    /// The names of the group's members the caller may read, in their order.
    ///
    /// # Errors
    /// `NotFound` where there is no such group, or none the caller may read.
    fn members_named(
        &self,
        context: &SecurityContext,
        id: GroupId,
    ) -> Result<Vec<String>, GroupError>;
}
