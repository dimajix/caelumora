//! What the agent side is shown of the users: the interface the identity service offers the
//! circle `Agent`.

use domain::UserId;

/// The names users are shown by.
pub trait Directory: Send + Sync {
    /// The name the user is shown by, if there is such a user.
    fn name_of(&self, id: UserId) -> Option<String>;
}
