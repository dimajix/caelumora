//! The orchestrator's implementation: each procedure locks what it changes in the process's lock
//! table, asks ahead in the caller's name, takes the steps of the services and keeps their undos,
//! run the last first where a later step fails.

use crate::api::{ProcedureError, Procedures};
use domain::{GroupId, UserId};
use entity::all_or_nothing;
use groups::api::{GroupName, GroupSteps};
use identity::api::UserSteps;
use locks::api::{Busy, LockTable};
use microkernel::{Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError};
use security::api::AccessPolicy;
use security::api::SecurityContext;
use std::{error::Error, sync::Arc};

/// What carries the procedures out, holding the steps, the policy and the lock table it declared.
struct ProcedureService {
    users: Arc<dyn UserSteps>,
    groups: Arc<dyn GroupSteps>,
    policy: Arc<dyn AccessPolicy>,
    locks: Arc<LockTable>,
}

fn busy(busy: Busy) -> ProcedureError {
    ProcedureError::Busy(busy.key)
}

impl Procedures for ProcedureService {
    fn rename_and_found(
        &self,
        context: &SecurityContext,
        user: UserId,
        name: &str,
    ) -> Result<GroupId, ProcedureError> {
        // Locked from the top down; a conflict is answered, for the caller to try again.
        let user_locked = self.locks.exclusive(user).map_err(busy)?;
        let name_locked = self.locks.exclusive(GroupName(name.to_owned())).map_err(busy)?;
        self.policy.require(context, "rename user", Some(user)).map_err(ProcedureError::Refused)?;
        let failed = |error: &dyn Error| ProcedureError::Failed(error.to_string());
        all_or_nothing(|log| {
            let renamed = self.users.rename(&user_locked, user, name).map_err(|e| failed(&e))?;
            log.keep(renamed);
            let founded = self.groups.create(&name_locked, vec![user]).map_err(|e| failed(&e))?;
            Ok(log.keep(founded))
        })
    }
}

/// The procedures as a plugin, of the role `Procedure`.
pub struct ProceduresPlugin;

impl Plugin for ProceduresPlugin {
    fn name(&self) -> &'static str {
        "procedures"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new("procedures", |wiring| {
                let procedures: Arc<dyn Procedures> = Arc::new(ProcedureService {
                    users: wiring.get()?,
                    groups: wiring.get()?,
                    policy: wiring.get()?,
                    locks: wiring.get()?,
                });
                Ok(Provided::new().with(procedures))
            })
            .provides::<dyn Procedures>(Reach::of(Circle::Platform, &[Role::Frontend]))
            .uses::<dyn UserSteps>()
            .uses::<dyn GroupSteps>()
            .uses::<dyn AccessPolicy>()
            .uses::<LockTable>(),
        )
    }
}
