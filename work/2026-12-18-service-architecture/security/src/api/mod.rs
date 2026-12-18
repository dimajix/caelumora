//! The interface of the security service that the procedures and other services are handed.

use domain::{Refused, UserId};
use microkernel::{Circle, Reach, Role};

/// In whose name an act is asked: the system's, or a user's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecurityContext {
    /// The system's own, which every act is allowed.
    System,
    /// The user's, of the id.
    User(UserId),
}

/// In whose name an owner's components act later - an agent's model, say: a handle the owner
/// provides its container (`OwnerProvided`), which makes the context of each act as it is made,
/// never a context kept. It reaches the platform's components alone (`REACH`); the agent side,
/// which links no crate of the platform, cannot name it.
pub trait Acting: Send + Sync {
    /// The context of an act made now.
    fn context(&self) -> SecurityContext;
}

impl dyn Acting {
    /// Whom an `Acting` reaches, declared once beside it for every owner that provides one: the
    /// components of the platform alone.
    pub const REACH: Reach = Reach::of(Circle::Platform, &[Role::Component]);
}

/// Who may do what: asked by a service in the name of the caller of its act.
pub trait AccessPolicy: Send + Sync {
    /// Refuses the act unless the caller may carry it out on what the owner owns.
    ///
    /// # Errors
    /// `Refused`, naming the act, where the caller may not.
    fn require(
        &self,
        context: &SecurityContext,
        act: &str,
        owner: Option<UserId>,
    ) -> Result<(), Refused>;
}
