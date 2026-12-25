//! How artifacts are joined to a program: as the service `artifacts` of the microkernel, which
//! makes their `ArtifactManager` as its section of the configuration says (`ArtifactsPlugin`).
//!
//! It offers the kernel the manager among its services, what the views and the routes reach it by,
//! the lifecycle of artifacts as a kind the holders of scopes hold, and the `ArtifactPublisher`
//! bound to every piece of work where a storage of content is configured, what the component
//! publishes through.

use crate::artifact::Artifact;
use crate::extension::ArtifactPublisher;
use crate::manager::{lifecycle_of_artifacts, ArtifactManager, ArtifactsConfig};
use crate::ARTIFACTS;
use caelumora_api::component::Services;
use caelumora_content::ContentStorage;
use caelumora_domain::config::sections::{SectionError, Sections};
use caelumora_domain::project::Project;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::scoped::{HeldKind, ScopeHolders};
use caelumora_events::bus::EventBus;
use caelumora_factory::NamedBackends;
use caelumora_groups::GroupManager;
use caelumora_kernel::kernel::WorkExtensions;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The service `artifacts`: the manager of artifacts, in the storages of content its section of
/// the configuration names, over a lifecycle asking its policies, announced on its event bus and
/// guarded by the holders of scopes it binds, the kernel's, which hold the artifacts in turn.
///
/// | Service | Uses | Binds | Provides |
/// |---|---|---|---|
/// | `artifacts` | `Persistence`, `EventBus`, `Policies`, `GroupManager`, `NamedBackends<dyn ContentStorage>` | `dyn ScopeHolders` | `Services`, `dyn HeldKind`, `WorkExtensions` |
///
/// It provides the manager as `Services`, which the kernel offers every kind that is not a
/// library's, the views and the routes.
#[derive(Debug)]
pub struct ArtifactsPlugin {
    config: ArtifactsConfig,
}

impl ArtifactsPlugin {
    /// The plugin as its section of `sections` (`plugins.artifacts`) says, which it claims; left
    /// out, with the default limits and the one storage of content there is.
    ///
    /// # Errors
    /// As `Sections::claim`: if the section was claimed before, or is no section of artifacts.
    pub fn configured(sections: &mut Sections) -> Result<Self, SectionError> {
        let config = sections.claim(ARTIFACTS, ARTIFACTS)?;
        Ok(Self { config })
    }
}

impl Plugin for ArtifactsPlugin {
    fn name(&self) -> &'static str {
        ARTIFACTS
    }

    /// Registers the service `artifacts`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let config = self.config.clone();
        builder.service(
            ServiceDecl::new(ARTIFACTS, move |wiring| made(wiring, &config))
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<GroupManager>()
                .uses::<NamedBackends<dyn ContentStorage>>()
                .binds::<dyn ScopeHolders>()
                .provides::<Services>(Reach::SERVICES)
                .provides::<dyn HeldKind>(Reach::SERVICES)
                .provides::<WorkExtensions>(Reach::SERVICES),
        )
    }
}

/// The manager of the artifacts kept in the stores the wiring hands, in the storages of content
/// `config` names; the lifecycle it keeps them by, purging their content with them; and the
/// publisher bound to the work where a storage is configured.
///
/// # Errors
/// As `Wiring::get` and `Wiring::binding`; if the stores of artifacts or projects cannot be opened,
/// or `config` names no storage of content, or none among several.
fn made(wiring: &Wiring<'_>, config: &ArtifactsConfig) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let store = persistence.entity_store::<Artifact>().map_err(|e| wiring.failed(e))?;
    let projects = persistence.entity_store::<Project>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let storages = wiring.get::<NamedBackends<dyn ContentStorage>>()?;
    let holders: Arc<dyn ScopeHolders> = Arc::new(wiring.binding::<dyn ScopeHolders>()?);
    let events = wiring.get::<EventBus>()?;
    let policy = Arc::clone(policies.access_policy());
    let lifecycle = lifecycle_of_artifacts(&store, &events, policy, &storages, &holders);
    let lifecycle = Arc::new(lifecycle);
    let groups: Arc<dyn NamedGroups> = wiring.get::<GroupManager>()?;
    let manager = ArtifactManager::new(
        Arc::clone(&lifecycle),
        projects,
        groups,
        policies.as_ref().clone(),
        storages,
        config,
    )
    .map_err(|e| wiring.failed(e))?;
    // Bound only where something can be published: a storage of content is configured.
    let configured = manager.is_configured();
    let extensions =
        WorkExtensions::new().writer::<dyn ArtifactPublisher, _, _>(move |session| async move {
            configured.then(|| Arc::new(session.views().clone()) as Arc<dyn ArtifactPublisher>)
        });
    let held: Arc<dyn HeldKind> = lifecycle;
    Ok(Provided::new()
        .with(Arc::new(Services::empty().with(Arc::new(manager))))
        .with(held)
        .with(Arc::new(extensions)))
}
