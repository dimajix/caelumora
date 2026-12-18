//! What goes with a user: the extension point other services implement for what they keep of a
//! user, taken by the identity service under the user's lock as part of its own act.
//!
//! The dependency runs the other way round than a call: the identity service defines the trait
//! and takes every provider registered for it (`ServiceDecl::needs`), without linking any of
//! their crates; a service that keeps something of users implements it and registers it. The
//! identity service names none of them:
//!
//! ```compile_fail,E0433
//! fn of_groups(_: &dyn groups::api::Groups) {}
//! ```

use crate::api::IdentityError;
use domain::UserId;
use entity::Compensated;
use locks::api::Locked;

/// What a service keeps of a user that goes with them: a step of the identity service's own
/// change, given the proof of the user's lock, whole or nothing, returning how it is taken back.
///
/// Its provider must not use the identity service: the identity service is built of its
/// companions, and a companion built of the identity service would make a cycle the microkernel
/// refuses.
pub trait UserCompanion: Send + Sync {
    /// Lets the user `locked` covers go from what the service keeps; taken back, it is as it was.
    ///
    /// # Errors
    /// `NotHeld` where `locked` does not cover the user; `Companion` where it could not let them
    /// go, having taken back what it did.
    fn delete(
        &self,
        locked: &Locked<'_, UserId>,
        id: UserId,
    ) -> Result<Compensated<()>, IdentityError>;
}
