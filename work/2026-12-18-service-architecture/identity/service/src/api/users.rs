//! The users as the frontends, the procedures and other services read and make them.

use domain::store::Stored;
use domain::{Refused, UserId};
use security::api::SecurityContext;
use std::{error::Error, fmt};

/// A user: the kind the identity service keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    /// Its id.
    pub id: UserId,
    /// Its name, trimmed, never empty.
    pub name: String,
}

impl Stored for User {
    type Id = UserId;

    fn id(&self) -> UserId {
        self.id
    }
}

/// How an act on users fails.
#[derive(Debug, PartialEq, Eq)]
pub enum IdentityError {
    /// No such user - or none the caller may see, which is told alike.
    NotFound(UserId),
    /// The caller may not carry the act out.
    Refused(Refused),
    /// A name that is no name.
    Invalid(String),
    /// Another change holds the user.
    Busy(String),
    /// A step was called with a lock that does not cover the user.
    NotHeld(UserId),
    /// What goes with the user could not go: the companion's failure, told.
    Companion(String),
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IdentityError::NotFound(id) => write!(f, "no {id}"),
            IdentityError::Refused(refused) => refused.fmt(f),
            IdentityError::Invalid(name) => write!(f, "{name:?} is no name"),
            IdentityError::Busy(key) => write!(f, "{key} is held by another change"),
            IdentityError::NotHeld(id) => write!(f, "{id} is not locked by the caller"),
            IdentityError::Companion(message) => write!(f, "what goes with the user: {message}"),
        }
    }
}

impl Error for IdentityError {}

/// The users, read and changed in someone's name: the service's views and acts, each whole by
/// itself.
pub trait Users: Send + Sync {
    /// The user, if the caller may read them; one it may not is not found.
    ///
    /// # Errors
    /// `NotFound` where there is no such user, or none the caller may read.
    fn load(&self, context: &SecurityContext, id: UserId) -> Result<User, IdentityError>;

    /// Makes a user of the name, in the system's name only.
    ///
    /// # Errors
    /// `Refused` but in the system's name; `Invalid` for a name that is none.
    fn create(&self, context: &SecurityContext, name: &str) -> Result<UserId, IdentityError>;

    /// Renames the user, if the caller may: locked and carried out by the service's own step.
    ///
    /// # Errors
    /// `Refused` where the caller may not; `Busy` where another change holds the user; `Invalid`
    /// for a name that is none; `NotFound` where there is no such user.
    fn rename(
        &self,
        context: &SecurityContext,
        id: UserId,
        name: &str,
    ) -> Result<(), IdentityError>;

    /// Deletes the user, if the caller may, and what goes with them in every service that keeps
    /// something of users (`UserCompanion`): locked and carried out whole or not at all by the
    /// service's own step and its companions'.
    ///
    /// # Errors
    /// `Refused` where the caller may not; `Busy` where another change holds the user; `NotFound`
    /// where there is no such user; `Companion` where what goes with them could not go, and
    /// nothing is deleted.
    fn delete(&self, context: &SecurityContext, id: UserId) -> Result<(), IdentityError>;
}
