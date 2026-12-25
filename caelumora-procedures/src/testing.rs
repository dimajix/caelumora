//! What the tests of the procedures across services share, and the tests of other crates carry
//! them out by.
//!
//! It is their plugin for a kernel of a test, which hands out what it made, a world with them, and
//! each procedure carried out as a test asks it.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test support: what fails here fails the test that uses it"
)]

use crate::plugin::{made, service};
use crate::project::Move;
use crate::template::Create;
use crate::workspace::{AttachWorkspace, DetachWorkspace};
use crate::Procedures;
use anyhow::Result;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::config::AppConfig;
use caelumora_domain::project::ProjectId;
use caelumora_domain::security::Grant;
use caelumora_domain::session::SessionId;
use caelumora_domain::template::SessionTemplateId;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::lock::testing::{waits, Held};
use caelumora_kernel::session::{SessionError, SessionLoop, SessionSpec};
use caelumora_kernel::testing::{TestKernel, World};
use caelumora_locks::Procedure;
use caelumora_microkernel::{Plugin, PluginBuilder, Provided, WiringError};
use caelumora_security::SecurityContext;
use std::sync::{Arc, Mutex};

/// The plugin of the procedures across services for a kernel of a test, as a plugin of its
/// platform: the service `procedures`, which keeps what it made for the test (`made`).
#[derive(Debug, Default, Clone)]
struct TestProcedures {
    /// What the service made, once the kernel is built.
    made: Arc<Mutex<Option<Arc<Procedures>>>>,
}

impl TestProcedures {
    /// The procedures its service made.
    ///
    /// # Panics
    /// If no kernel was built with it.
    fn made(&self) -> Arc<Procedures> {
        let made = self.made.lock().unwrap();
        Arc::clone(made.as_ref().expect("a kernel is built with the procedures"))
    }
}

impl Plugin for TestProcedures {
    fn name(&self) -> &'static str {
        "test procedures"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kept = Arc::clone(&self.made);
        builder.service(service(move |wiring| {
            let procedures = Arc::new(made(wiring)?);
            *kept.lock().unwrap() = Some(Arc::clone(&procedures));
            Ok(Provided::new().with(procedures))
        }))
    }
}

/// `kernel` built with the procedures across services beside it.
pub fn built(mut kernel: TestKernel) -> (Arc<Kernel>, Arc<Procedures>) {
    let procedures = TestProcedures::default();
    kernel.platform.push(Arc::new(procedures.clone()));
    (kernel.build(), procedures.made())
}

/// The world `World::new` makes, with the procedures across services.
pub async fn world() -> (World, Arc<Procedures>) {
    world_with(Vec::new(), Vec::new(), |_| Ok(())).await
}

/// The world `World::with` makes, with the procedures across services.
pub async fn world_with(
    platform: Vec<Arc<dyn Plugin>>,
    agent_side: Vec<Arc<dyn Plugin>>,
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
) -> (World, Arc<Procedures>) {
    configured(platform, agent_side, register, |_| {}).await
}

/// The world `World::configured` makes, with the procedures across services as a plugin of its
/// platform beside `platform`.
pub async fn configured(
    mut platform: Vec<Arc<dyn Plugin>>,
    agent_side: Vec<Arc<dyn Plugin>>,
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
    configure: impl FnOnce(&mut AppConfig),
) -> (World, Arc<Procedures>) {
    let procedures = TestProcedures::default();
    platform.push(Arc::new(procedures.clone()));
    let world = World::configured(platform, agent_side, register, configure).await;
    (world, procedures.made())
}

/// Carries `procedure` out through `procedures` as `waits` holds it: it waits for `held`.
pub async fn waits_for<P: Procedure<Context = Procedures>>(
    held: Held,
    procedures: &Arc<Procedures>,
    procedure: P,
) -> Result<P::Output, P::Error> {
    let procedures = Arc::clone(procedures);
    waits(held, tokio::spawn(async move { procedures.run(procedure).await })).await
}

/// What the tests do with sessions as the entry points do: each a procedure across services,
/// carried out by `run`, so that an act that comes to be carried out otherwise changes the tests
/// here alone. Each fails as the kernel's helpers of the tests do (`SessionError::untyped`).
impl Procedures {
    /// Creates a session from the template `template_id` as `spec` asks, on behalf of `context`
    /// (`Create::from_template`).
    ///
    /// # Errors
    /// As `Create`.
    pub async fn create_session_from_template(
        self: &Arc<Self>,
        context: &SecurityContext,
        template_id: SessionTemplateId,
        spec: SessionSpec,
    ) -> Result<Arc<SessionLoop>> {
        let creating = Create::from_template(context, template_id, spec);
        self.run(creating).await.map_err(SessionError::untyped)
    }

    /// Puts session `id` into `project` on behalf of `context`, or into its own with `None`
    /// (`Move`).
    ///
    /// # Errors
    /// As `Move`.
    pub async fn move_session(
        self: &Arc<Self>,
        context: &SecurityContext,
        id: SessionId,
        project: Option<ProjectId>,
    ) -> Result<()> {
        self.run(Move::new(context, id, project)).await.map_err(SessionError::untyped)
    }

    /// Attaches `workspace` to session `id` on behalf of `context`, shared as `share` says
    /// (`AttachWorkspace`).
    ///
    /// # Errors
    /// As `AttachWorkspace`.
    pub async fn attach_workspace(
        self: &Arc<Self>,
        context: &SecurityContext,
        id: SessionId,
        workspace: WorkspaceId,
        share: Option<Grant>,
    ) -> Result<()> {
        let attaching = AttachWorkspace::new(context, id, workspace, share);
        self.run(attaching).await.map_err(SessionError::untyped)
    }

    /// Takes the workspace attached to session `id` away on behalf of `context`
    /// (`DetachWorkspace`).
    ///
    /// # Errors
    /// As `DetachWorkspace`.
    pub async fn detach_workspace(
        self: &Arc<Self>,
        context: &SecurityContext,
        id: SessionId,
    ) -> Result<()> {
        self.run(DetachWorkspace::new(context, id)).await.map_err(SessionError::untyped)
    }
}
