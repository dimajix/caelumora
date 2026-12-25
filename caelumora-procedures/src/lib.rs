//! The procedures across services: creating a session from a template (`template`), putting a
//! session into a project (`project`), and attaching a workspace to one (`workspace`).
//!
//! They call the services, and no service calls them. A procedure about one subject's own object
//! lies with that subject, whatever goes along with the object
//! (`caelumora_kernel::session::procedure`, `caelumora_kernel::project::procedure`); the steps of
//! the sessions these take are offered there. They are carried out by `Procedures`, which holds the
//! services they act by and the executor of the process, whose locks the kernel's procedures hold
//! too; the plugin (`ProceduresPlugin`) provides it to the frontends.

mod plugin;
pub mod project;
pub mod template;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod workspace;

pub use plugin::ProceduresPlugin;

use caelumora_agents::AgentManager;
use caelumora_kernel::kernel::Kernel;
use caelumora_locks::{Procedure, ProcedureExecutor};
use caelumora_projects::{OwnProject, ProjectManager};
use caelumora_security::Policies;
use caelumora_store::EntityStores;
use caelumora_workspaces::WorkspaceManager;
use std::sync::Arc;

/// The procedures across services: the services they act by, their context, and the executor
/// they are carried out by.
#[derive(Debug)]
pub struct Procedures {
    /// The sessions, and the steps of them the procedures take.
    kernel: Arc<Kernel>,
    agents: Arc<AgentManager>,
    workspaces: Arc<WorkspaceManager>,
    projects: Arc<ProjectManager>,
    /// The own projects of sessions, kept by the lifecycle of projects.
    own_projects: Arc<OwnProject>,
    policies: Policies,
    entity_stores: EntityStores,
    /// The executor of the process, whose locks the kernel's procedures hold too.
    executor: Arc<ProcedureExecutor>,
}

impl Procedures {
    /// Carries `procedure` out, in a task of its own, and answers what it ended with. Dropping
    /// the answer leaves the procedure to go on.
    ///
    /// # Errors
    /// As `ProcedureExecutor::run`.
    pub async fn run<P: Procedure<Context = Procedures>>(
        self: &Arc<Self>,
        procedure: P,
    ) -> Result<P::Output, P::Error> {
        self.executor.run(Arc::clone(self), procedure).await
    }

    /// The kernel, whose sessions the procedures act in.
    fn kernel(&self) -> &Arc<Kernel> {
        &self.kernel
    }

    fn agent_manager(&self) -> &Arc<AgentManager> {
        &self.agents
    }

    fn workspace_manager(&self) -> &Arc<WorkspaceManager> {
        &self.workspaces
    }

    fn project_manager(&self) -> &Arc<ProjectManager> {
        &self.projects
    }

    /// The own projects of sessions: where a session's own is found, and a new one made for a
    /// session whose own was lifted.
    fn own_projects(&self) -> &Arc<OwnProject> {
        &self.own_projects
    }

    /// Who may do what.
    fn policies(&self) -> &Policies {
        &self.policies
    }

    /// The stores of the entities the procedures read.
    fn entity_stores(&self) -> &EntityStores {
        &self.entity_stores
    }
}
