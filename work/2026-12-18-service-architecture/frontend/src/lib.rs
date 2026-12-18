//! The stand-in of a frontend: what the REST server would be handed, resolved once as it starts.
//!
//! It reads through the services' views and the events, and changes by the procedures. It links the
//! services' crates whole, and could name their steps; it declares what it uses
//! (`Frontend::declared`), and the microkernel builds it of that alone, refusing a declaration
//! whose reach does not admit a frontend.

use bus::api::Events;
use domain::{GroupId, UserId};
use groups::api::{GroupError, Groups};
use identity::api::{IdentityError, Users};
use microkernel::FrontendDecl;
use procedures::api::{ProcedureError, Procedures};
use security::api::SecurityContext;
use std::sync::Arc;

/// The frontend, holding what it was handed.
pub struct Frontend {
    users: Arc<dyn Users>,
    groups: Arc<dyn Groups>,
    procedures: Arc<dyn Procedures>,
    events: Arc<dyn Events>,
}

impl Frontend {
    /// The frontend as the program has the microkernel build it: what it uses, and how.
    pub fn declared() -> FrontendDecl<Frontend> {
        FrontendDecl::new("rest", |wiring| {
            Ok(Frontend {
                users: wiring.get()?,
                groups: wiring.get()?,
                procedures: wiring.get()?,
                events: wiring.get()?,
            })
        })
        .uses::<dyn Users>()
        .uses::<dyn Groups>()
        .uses::<dyn Procedures>()
        .uses::<dyn Events>()
    }

    /// The name of the user, as the caller may read it.
    ///
    /// # Errors
    /// What the identity's `Users::load` returns.
    pub fn user_name(
        &self,
        context: &SecurityContext,
        id: UserId,
    ) -> Result<String, IdentityError> {
        Ok(self.users.load(context, id)?.name)
    }

    /// The names of a group's members, as the caller may read them.
    ///
    /// # Errors
    /// What the groups' `Groups::members_named` returns.
    pub fn members(
        &self,
        context: &SecurityContext,
        id: GroupId,
    ) -> Result<Vec<String>, GroupError> {
        self.groups.members_named(context, id)
    }

    /// Renames the user and founds a group of the name, by the procedure.
    ///
    /// # Errors
    /// What the orchestrator's `Procedures::rename_and_found` returns.
    pub fn rename_and_found(
        &self,
        context: &SecurityContext,
        user: UserId,
        name: &str,
    ) -> Result<GroupId, ProcedureError> {
        self.procedures.rename_and_found(context, user, name)
    }

    /// What changed, as a stream of server-sent events would tell it.
    pub fn changes(&self) -> Vec<String> {
        self.events.announced()
    }
}
