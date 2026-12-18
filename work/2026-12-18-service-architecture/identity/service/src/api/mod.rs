//! The interfaces of the identity service that the platform is handed: the users, read and
//! changed in someone's name, the steps a procedure takes on them, and what goes with a user,
//! which other services provide.

mod companion;
mod steps;
mod users;

pub use companion::UserCompanion;
pub use steps::UserSteps;
pub use users::{IdentityError, User, Users};
