//! How the projects are joined to a program: as the service `projects` of the microkernel, which
//! makes their manager over the lifecycle of projects.

use crate::manager::lifecycle_of_projects;
use crate::ProjectManager;
use caelumora_domain::project::Project;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_events::bus::EventBus;
use caelumora_groups::{GroupManager, ParticipantGroups};
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::Policies;
use caelumora_store::Persistence;
use caelumora_users::UserManager;
use std::sync::Arc;

/// The name of the service of the projects.
const PROJECTS: &str = "projects";

/// The service `projects`: the manager of the projects over their lifecycle, which it provides, so
/// that a project is deleted, restored and purged with what lies in it, and a session's own with
/// the session.
///
/// The lifecycle purges a project's controller and keeps the group of its members as its dependent
/// part.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `projects` | `Persistence`, `EventBus`, `Policies`, `UserManager`, `GroupManager`, `ParticipantGroups` | `ProjectManager`, `Lifecycle<Project>` |
#[derive(Debug)]
pub struct ProjectsPlugin;

impl Plugin for ProjectsPlugin {
    fn name(&self) -> &'static str {
        "projects"
    }

    /// Registers the service `projects`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(PROJECTS, made)
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<UserManager>()
                .uses::<GroupManager>()
                .uses::<ParticipantGroups>()
                .provides::<ProjectManager>(Reach::SERVICES)
                .provides::<Lifecycle<Project>>(Reach::SERVICES),
        )
    }
}

/// The projects kept in the store the wiring hands, by a lifecycle asking its policies and
/// announced on its event bus, with the groups of their members. The manager asks its users and
/// groups.
///
/// # Errors
/// As `Wiring::get`; if the store of projects cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let projects = persistence.entity_store::<Project>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let policy = Arc::clone(policies.access_policy());
    let events = wiring.get::<EventBus>()?;
    let members = wiring.get::<ParticipantGroups>()?;
    let controllers = Arc::new(LiveRegistry::default());
    let lifecycle = lifecycle_of_projects(&projects, &events, policy, &controllers, &members);
    let lifecycle = Arc::new(lifecycle);
    let groups: Arc<dyn NamedGroups> = wiring.get::<GroupManager>()?;
    let users = wiring.get::<UserManager>()?;
    let of_manager = Arc::clone(&lifecycle);
    let manager = ProjectManager::new(of_manager, controllers, users, groups, events, &policies);
    Ok(Provided::new().with(Arc::new(manager)).with(lifecycle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectSpec;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::group::GroupId;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::{MicrokernelBuilder, Sections};
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::SecurityContext;
    use caelumora_store::plugin::StorePlugin;
    use caelumora_store::EntityStores;
    use caelumora_users::plugin::UsersPlugin;
    use std::sync::OnceLock;

    /// What a service is handed of the projects, beside the stores.
    type Handed = (Arc<ProjectManager>, Arc<Lifecycle<Project>>, Arc<Persistence>);

    /// A service that uses the manager and the lifecycle of projects, and keeps them with the
    /// stores it was handed.
    #[derive(Default)]
    struct Probe {
        handed: Arc<OnceLock<Handed>>,
    }

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let handed = Arc::clone(&self.handed);
            let service = ServiceDecl::new("probe", move |wiring| {
                let _ = handed.set((wiring.get()?, wiring.get()?, wiring.get()?));
                Ok(Provided::new())
            });
            let service = service.uses::<ProjectManager>().uses::<Lifecycle<Project>>();
            builder.service(service.uses::<Persistence>())
        }
    }

    /// The manager and the lifecycle the service provides are one: a project the manager makes is
    /// purged by the lifecycle with the group of its members and its controller.
    #[tokio::test]
    async fn the_manager_makes_what_the_lifecycle_it_provides_purges() {
        let config = AppConfig::default();
        let probe = Probe::default();
        let handed = Arc::clone(&probe.handed);
        let platform: Vec<Arc<dyn Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::new(&config)),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(StorePlugin::new(config.persistence.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(ProjectsPlugin),
            Arc::new(probe),
        ];
        let wired = MicrokernelBuilder::new(Sections::default()).with_platform(platform).build();
        let _microkernel = wired.expect("the services are made").open().await.unwrap();
        let (projects, lifecycle, persistence) = handed.get().expect("what the probe was handed");
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: owner });
        let project = projects.create(&ctx, spec).await.unwrap();
        let system = SecurityContext::system();
        let stores = EntityStores::open(persistence).unwrap();
        let members = GroupId::of_project(project.id);
        assert!(stores.groups.get(&system, members).await.is_ok(), "made with its members' group");
        projects.controller(&system, project.id).await.expect("its controller");

        assert!(lifecycle.purge_for_good(project.id).await.unwrap(), "purged");

        assert!(stores.groups.get_deleted(&system, members).await.is_err(), "with its group");
        let gone = projects.controller(&system, project.id).await;
        assert!(matches!(gone, Err(StoreError::NotFound { .. })), "and its controller: {gone:?}");
    }
}
