//! How the procedures across services are joined to a program: as the service `procedures` of the
//! microkernel, which holds the services they act by and provides them to the frontends.

use crate::Procedures;
use caelumora_agents::AgentManager;
use caelumora_domain::project::Project;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_kernel::kernel::Kernel;
use caelumora_locks::ProcedureExecutor;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, Trust, Wiring, WiringError,
};
use caelumora_projects::{OwnProject, ProjectManager};
use caelumora_security::Policies;
use caelumora_store::{EntityStores, Persistence};
use caelumora_workspaces::WorkspaceManager;
use std::sync::Arc;

/// The name of the service of the procedures across services.
const PROCEDURES: &str = "procedures";

/// The service `procedures`: the procedures across services (`Procedures`), carried out by the
/// executor of the process, which it provides to the frontends.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `procedures` | `Kernel`, `AgentManager`, `WorkspaceManager`, `ProjectManager`, `Lifecycle<Project>`, `Policies`, `Persistence`, `ProcedureExecutor` | `Procedures` |
#[derive(Debug)]
pub struct ProceduresPlugin;

impl Plugin for ProceduresPlugin {
    fn name(&self) -> &'static str {
        PROCEDURES
    }

    /// Registers the service `procedures`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(service(|wiring| Ok(Provided::new().with(Arc::new(made(wiring)?)))))
    }
}

/// The service `procedures`, made by `factory`, with what it uses and provides.
pub(crate) fn service(
    factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
) -> ServiceDecl {
    ServiceDecl::new(PROCEDURES, factory)
        .uses::<Kernel>()
        .uses::<AgentManager>()
        .uses::<WorkspaceManager>()
        .uses::<ProjectManager>()
        .uses::<Lifecycle<Project>>()
        .uses::<Policies>()
        .uses::<Persistence>()
        .uses::<ProcedureExecutor>()
        .provides::<Procedures>(Reach::of(Trust::Platform, &[Role::Frontend]))
}

/// The procedures across services, of the services `wiring` hands.
///
/// # Errors
/// As `Wiring::get`; if the stores of the entities cannot be opened.
pub(crate) fn made(wiring: &Wiring<'_>) -> Result<Procedures, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let entity_stores = EntityStores::open(&persistence).map_err(|e| wiring.failed(e))?;
    Ok(Procedures {
        kernel: wiring.get::<Kernel>()?,
        agents: wiring.get::<AgentManager>()?,
        workspaces: wiring.get::<WorkspaceManager>()?,
        projects: wiring.get::<ProjectManager>()?,
        own_projects: Arc::new(OwnProject::new(&wiring.get::<Lifecycle<Project>>()?)),
        policies: wiring.get::<Policies>()?.as_ref().clone(),
        entity_stores,
        executor: wiring.get::<ProcedureExecutor>()?,
    })
}
