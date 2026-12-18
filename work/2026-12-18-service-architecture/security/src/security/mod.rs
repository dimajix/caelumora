//! The access policy of the prototype, and its registration with the microkernel: the system may
//! do everything, a user what is their own.

use crate::api::AccessPolicy;
use crate::api::SecurityContext;
use domain::{Refused, UserId};
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use std::sync::Arc;

/// The system may do everything, a user only what they own.
struct OwnPolicy;

impl AccessPolicy for OwnPolicy {
    fn require(
        &self,
        context: &SecurityContext,
        act: &str,
        owner: Option<UserId>,
    ) -> Result<(), Refused> {
        match context {
            SecurityContext::System => Ok(()),
            SecurityContext::User(user) if owner == Some(*user) => Ok(()),
            SecurityContext::User(_) => Err(Refused { act: act.to_owned() }),
        }
    }
}

/// The security service as a plugin.
pub struct SecurityPlugin;

impl Plugin for SecurityPlugin {
    fn name(&self) -> &'static str {
        "security"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("security", |_| {
                let policy: Arc<dyn AccessPolicy> = Arc::new(OwnPolicy);
                Ok(Provided::new().with(policy))
            })
            .provides::<dyn AccessPolicy>(Reach::of(
                Circle::Platform,
                &[Role::Procedure, Role::Service],
            )),
        )
    }
}
