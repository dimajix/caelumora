//! The steps a procedure takes on users, as part of a change across services.
//!
//! A step asks for the proof that what it changes is locked, and returns how it is taken back;
//! called without the proof, it does not compile:
//!
//! ```compile_fail,E0061
//! use identity::api::UserSteps;
//! use domain::UserId;
//!
//! fn unlocked(steps: &dyn UserSteps) {
//!     let _ = steps.rename(UserId(1), "ada");
//! }
//! ```

use crate::api::IdentityError;
use domain::UserId;
use entity::Compensated;
use locks::api::Locked;

/// What a procedure changes of a user, step by step: each step enforces what a user is, locks
/// nothing and asks nobody - the caller holds the lock and asked ahead -, is whole or nothing by
/// itself and returns how it is taken back.
pub trait UserSteps: Send + Sync {
    /// Renames the user `locked` covers; taken back, the name before is restored.
    ///
    /// # Errors
    /// `NotHeld` where `locked` does not cover the user; `Invalid` for a name that is none;
    /// `NotFound` where there is no such user.
    fn rename(
        &self,
        locked: &Locked<'_, UserId>,
        id: UserId,
        name: &str,
    ) -> Result<Compensated<()>, IdentityError>;

    /// Deletes the user `locked` covers; taken back, the user is as they were.
    ///
    /// # Errors
    /// `NotHeld` where `locked` does not cover the user; `NotFound` where there is no such user.
    fn delete(
        &self,
        locked: &Locked<'_, UserId>,
        id: UserId,
    ) -> Result<Compensated<()>, IdentityError>;
}
