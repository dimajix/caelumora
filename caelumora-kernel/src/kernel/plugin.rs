//! How the kernel is joined to a program: as services of the microkernel.

use super::{Kernel, KernelBuilder, WorkExtensions};
use crate::backend::brought;
use crate::component::{ComponentFactories, ComponentRegistry};
use crate::plugin::Plugin;
use crate::seed::SeedSection;
use anyhow::Result;
use async_trait::async_trait;
use caelumora_agents::AgentManager;
use caelumora_api::actor::AgentKind;
use caelumora_api::component::Services;
use caelumora_components::ComponentBuilder;
use caelumora_content::ContentStorage;
use caelumora_domain::agent::{Agent, Personality};
use caelumora_domain::channel::Channel;
use caelumora_domain::component::ComponentBundle;
use caelumora_domain::config::sections::Sections;
use caelumora_domain::config::AppConfig;
use caelumora_domain::project::Project;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_domain::template::SessionTemplate;
use caelumora_domain::workspace::Workspace;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::scoped::{HeldKind, ScopeHolders};
use caelumora_events::bus::EventBus;
use caelumora_factory::{BackendError, BackendFactories, Backends, NamedBackends};
use caelumora_groups::{GroupManager, ParticipantGroups};
use caelumora_locks::{ProcedureExecutor, SessionLeases, SessionLocks};
use caelumora_microkernel::{
    Opens, PluginBuilder, Provided, Reach, Role, ServiceDecl, Trust, Wiring, WiringError,
};
use caelumora_projects::ProjectManager;
use caelumora_secrets::SecretManager;
use caelumora_store::directories::StoreDirectories;
use caelumora_store::Persistence;
use caelumora_users::UserManager;
use caelumora_workspaces::storage::WorkspaceStorage;
use caelumora_workspaces::WorkspaceManager;
use std::error::Error;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// The name of the service that makes the kernel.
const KERNEL: &str = "kernel";

/// The name of the service of the locks.
const LOCKS: &str = "locks";

/// The trusts of the providers of the component kinds, the services and the texts the kernel
/// collects: the platform and the agent side.
const BOTH_SIDES: &[Trust] = &[Trust::Platform, Trust::AgentSide];

/// The service `kernel` with those it is made of, as a configuration describes them.
///
/// | Service | Provides | Opens |
/// |---|---|---|
/// | `locks` | `ProcedureExecutor`, `SessionLeases` | |
/// | `kernel` | `Kernel`; `dyn ScopeHolders`, `ComponentRegistry` to the services | the seed |
///
/// The kernel uses the stores (`Persistence`), the secrets (`SecretManager`), the users
/// (`UserManager`), the groups (`GroupManager`, `ParticipantGroups`), the agents (`AgentManager`
/// and the lifecycles of agents and personalities), the projects (`ProjectManager` and the
/// lifecycle of projects), the lifecycle of session templates, the components (`ComponentBuilder`
/// and the lifecycle of component bundles), the workspaces (`WorkspaceManager`, the lifecycle of
/// workspaces and their storages), the storages of content (`NamedBackends<dyn ContentStorage>`)
/// and the `EventBus` beside them, which the plugins of the stores, of the secrets, of the users,
/// of the groups, of the agents, of the projects, of the templates, of the components, of the
/// workspaces, of the content and of the bus provide; it checks by the policies its stores check
/// by.
pub struct KernelPlugin {
    composition: Arc<Composition>,
}

/// What the services of a `KernelPlugin` are made of.
struct Composition {
    config: AppConfig,
    plugin_sections: Sections,
    plugins: Vec<Arc<dyn Plugin>>,
}

impl KernelPlugin {
    /// The plugin of the kernel `config` describes, with the kernel's `plugins`, which claim their
    /// sections of `plugin_sections`: the sections of the plugins of `config` as the plugins of the
    /// microkernel left them, having claimed theirs.
    pub fn new(
        config: AppConfig,
        plugin_sections: Sections,
        plugins: Vec<Arc<dyn Plugin>>,
    ) -> Self {
        let composition = Composition { config, plugin_sections, plugins };
        Self { composition: Arc::new(composition) }
    }
}

impl fmt::Debug for KernelPlugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plugins: Vec<_> = self.composition.plugins.iter().map(|plugin| plugin.name()).collect();
        f.debug_struct("KernelPlugin").field("plugins", &plugins).finish_non_exhaustive()
    }
}

impl caelumora_microkernel::Plugin for KernelPlugin {
    fn name(&self) -> &'static str {
        "kernel"
    }

    /// Registers the services, each collecting the backends of what it serves.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(locks(&self.composition.config))?;
        builder.service(kernel(&self.composition))
    }
}

/// The service `locks` of the kernel `config` describes: the executor of the procedures, leasing
/// the sessions they lock by what the plugins bring beside the entity store, where its type has it.
pub(crate) fn locks(config: &AppConfig) -> ServiceDecl {
    let config = config.clone();
    ServiceDecl::new(LOCKS, move |wiring| {
        let backends = brought::<dyn SessionLocks>(wiring)?;
        let leases = session_leases(&backends, &config);
        let leases = Arc::new(leases.map_err(|e| wiring.failed(e))?);
        let executor = Arc::new(ProcedureExecutor::new(Arc::clone(&leases)));
        Ok(Provided::new().with(executor).with(leases))
    })
    .collects::<dyn BackendFactories<dyn SessionLocks>>(&[Trust::Platform])
    .provides::<ProcedureExecutor>(Reach::SERVICES)
    .provides::<SessionLeases>(Reach::SERVICES)
}

/// The leases of sessions by what `backends` makes beside the entity store `config` names, where
/// its type has it: what holds the sessions against the other processes that share the stores.
/// It is asked for no service.
///
/// # Errors
/// `BackendError` if its type has it and it cannot be made.
fn session_leases(
    backends: &Backends<dyn SessionLocks>,
    config: &AppConfig,
) -> Result<SessionLeases, BackendError> {
    let entity_store = &config.persistence.entity_store;
    let locks = backends
        .knows(&entity_store.kind)
        .then(|| {
            backends.make_one("session locks", "entity_store", entity_store, &Services::empty())
        })
        .transpose()?;
    Ok(SessionLeases::new(locks))
}

/// The service `kernel`, which loads its seed as it opens.
fn kernel(composition: &Arc<Composition>) -> ServiceDecl {
    let composition = Arc::clone(composition);
    kernel_service(move |wiring| {
        let mut builder =
            KernelBuilder::new(&composition.config, composition.plugin_sections.clone(), wiring)
                .map_err(|e| wiring.failed(e))?;
        composition.register(&mut builder).map_err(|e| wiring.failed(e))?;
        let provisions = Provided::new().with(Arc::clone(builder.scope_holders()));
        let kernel = builder.build().map_err(|e| wiring.failed(e))?;
        let provisions = provisions.with(Arc::clone(kernel.component_registry()));
        let files = composition.config.seed.clone();
        let seed = Arc::new(Seeding { kernel: Arc::clone(&kernel), files });
        Ok(provisions.with(kernel).opens(seed))
    })
    .provides::<Kernel>(Reach::of(Trust::Platform, &[Role::Frontend]))
}

/// The service `kernel`, made by `factory`, with what it uses, collects and provides: the services
/// the kernel is made of, the backends of what it serves, the component kinds, the services, the
/// texts the plugins of the platform and the libraries bring, the kinds of agent the libraries
/// bring, the extensions of the work, the kinds held in scopes, the sections of the seed and the
/// dependents of channels the plugins of the platform bring, what its builder provides to the
/// services beside the kernel (`KernelBuilder::scope_holders`), and the registry of the kinds of
/// components, which the kernel provides once it is built.
pub(crate) fn kernel_service(
    factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
) -> ServiceDecl {
    ServiceDecl::new(KERNEL, factory)
        .uses::<Persistence>()
        .uses::<SecretManager>()
        .uses::<UserManager>()
        .uses::<GroupManager>()
        .uses::<ParticipantGroups>()
        .uses::<AgentManager>()
        .uses::<Lifecycle<Agent>>()
        .uses::<Lifecycle<Personality>>()
        .uses::<ProjectManager>()
        .uses::<Lifecycle<Project>>()
        .uses::<Lifecycle<SessionTemplate>>()
        .uses::<ComponentBuilder>()
        .uses::<Lifecycle<ComponentBundle>>()
        .uses::<WorkspaceManager>()
        .uses::<Lifecycle<Workspace>>()
        .uses::<NamedBackends<dyn WorkspaceStorage>>()
        .uses::<EventBus>()
        .uses::<ProcedureExecutor>()
        .uses::<SessionLeases>()
        .uses::<NamedBackends<dyn ContentStorage>>()
        .collects::<dyn BackendFactories<dyn StoreDirectories>>(&[Trust::Platform])
        .collects::<dyn ComponentFactories>(BOTH_SIDES)
        .collects::<Services>(BOTH_SIDES)
        .collects::<NamespaceTexts>(BOTH_SIDES)
        .collects::<AgentKind>(&[Trust::AgentSide])
        .collects::<WorkExtensions>(&[Trust::Platform])
        .collects::<dyn HeldKind>(&[Trust::Platform])
        .collects::<dyn SeedSection>(&[Trust::Platform])
        .collects::<dyn Dependent<Channel>>(&[Trust::Platform])
        .provides::<dyn ScopeHolders>(Reach::SERVICES)
        .provides::<ComponentRegistry>(Reach::SERVICES)
}

impl Composition {
    /// Registers the plugins with `builder`.
    ///
    /// # Errors
    /// As `KernelBuilder::plugin`.
    fn register(&self, builder: &mut KernelBuilder) -> Result<()> {
        for plugin in &self.plugins {
            builder.plugin(plugin.as_ref())?;
        }
        Ok(())
    }
}

/// Loads the seed `files` into the stores of `kernel`.
struct Seeding {
    kernel: Arc<Kernel>,
    files: Vec<PathBuf>,
}

#[async_trait]
impl Opens for Seeding {
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>> {
        Ok(self.kernel.seed(&self.files).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock::testing::Held;
    use crate::session::testing::SharedStore;
    use crate::testing::{kernel_of, BackendPlugin};
    use caelumora_agents::plugin::AgentsPlugin;
    use caelumora_api::component::service_of;
    use caelumora_api::component::NoParams;
    use caelumora_components::plugin::ComponentsPlugin;
    use caelumora_content::plugin::ContentPlugin;
    use caelumora_domain::lock::Key;
    use caelumora_domain::query::Query;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::store::{EntityKind, StoreResult};
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::{Binding, FrontendDecl, MicrokernelBuilder};
    use caelumora_projects::plugin::ProjectsPlugin;
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::{Policies, SecurityContext};
    use caelumora_store::documents::{DocumentOf, DocumentStorage};
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::plugin::{StorePlugin, STORES};
    use caelumora_store::{PersistenceBackend, StateStore};
    use caelumora_templates::plugin::TemplatesPlugin;
    use caelumora_users::plugin::UsersPlugin;
    use caelumora_workspaces::plugin::WorkspacesPlugin;
    use serde_json::Value;
    use std::fs;
    use std::sync::Mutex;

    /// What happened to the stores and the seed, in order.
    #[derive(Debug, Default)]
    struct Log(Mutex<Vec<String>>);

    impl Log {
        fn note(&self, what: impl Into<String>) {
            self.0.lock().unwrap().push(what.into());
        }

        fn noted(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    /// A backend of the stores in memory that notes the kinds asked of it and its opening.
    #[derive(Debug)]
    struct Noting {
        log: Arc<Log>,
        memory: Arc<MemoryStore>,
    }

    #[async_trait]
    impl PersistenceBackend for Noting {
        fn documents(
            &self,
            kind: EntityKind,
            document_of: DocumentOf,
        ) -> StoreResult<Arc<dyn DocumentStorage>> {
            self.log.note(format!("kind {kind}"));
            self.memory.documents(kind, document_of)
        }

        fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>> {
            Arc::clone(&self.memory).state_store()
        }

        async fn open(&self) -> StoreResult<()> {
            self.log.note("opened");
            Ok(())
        }
    }

    /// Brings the seed section `noted`, noting in its log.
    #[derive(Debug)]
    struct Notes(Arc<Log>);

    #[async_trait]
    impl SeedSection for Notes {
        fn name(&self) -> &str {
            "noted"
        }

        async fn seed(&self, _section: Value) -> Result<()> {
            self.0.note("seeded");
            Ok(())
        }
    }

    impl caelumora_microkernel::Plugin for Notes {
        fn name(&self) -> &'static str {
            "notes"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let section: Arc<dyn SeedSection> = Arc::new(Notes(Arc::clone(&self.0)));
            builder.service(
                ServiceDecl::given("notes").offers::<dyn SeedSection>(section, Reach::SERVICES),
            )
        }
    }

    /// The stores are opened once every service is made, so knowing every kind, and before the seed
    /// is loaded; the frontend that declared the kernel is handed the one they belong to.
    #[tokio::test]
    async fn the_stores_are_opened_with_every_kind_before_the_seed_is_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let seed = dir.path().join("seed.yaml");
        fs::write(&seed, "noted: []\n").unwrap();
        let stores = "  entity_store:\n    type: noting\n  state_store:\n    type: noting\n";
        let yaml = format!("persistence:\n{stores}seed:\n- \"{}\"\n", seed.display());
        let log = Arc::new(Log::default());
        let config = AppConfig::from_yaml(&yaml).unwrap();
        let policies = Arc::new(PoliciesPlugin::new(&config));
        let secrets = Arc::new(SecretsPlugin::new(config.secrets.clone()));
        let users = Arc::new(UsersPlugin::new(config.users.clone()));
        let groups = Arc::new(GroupsPlugin);
        let workspaces = config.workspaces.clone();
        let content = Arc::new(ContentPlugin::new(config.content.clone()));
        let stores = Arc::new(StorePlugin::new(config.persistence.clone()));
        let sections = Sections::of_plugins(&config);
        let plugin = Arc::new(KernelPlugin::new(config, sections, vec![]));
        let noted = Arc::clone(&log);
        let noting = Arc::new(BackendPlugin::<dyn PersistenceBackend>::new(
            "noting",
            move |origin, backends| {
                let log = Arc::clone(&noted);
                backends.register(origin, "noting", move |_, _: NoParams, _| {
                    let memory = Arc::new(MemoryStore::new());
                    Ok(Arc::new(Noting { log: Arc::clone(&log), memory }))
                })
            },
        ));

        let platform: Vec<Arc<dyn caelumora_microkernel::Plugin>> = vec![
            Arc::new(EventsPlugin),
            noting,
            policies,
            secrets,
            users,
            groups,
            Arc::new(AgentsPlugin),
            Arc::new(ProjectsPlugin),
            Arc::new(TemplatesPlugin),
            Arc::new(ComponentsPlugin),
            Arc::new(WorkspacesPlugin::new(workspaces)),
            content,
            stores,
            Arc::new(Notes(Arc::clone(&log))),
            plugin,
        ];
        let wired = MicrokernelBuilder::new().with_platform(platform).build().unwrap();
        let made = log.noted();
        assert!(made.iter().all(|what| what.starts_with("kind ")), "nothing opened: {made:?}");
        for kind in ["kind group", "kind session"] {
            assert!(made.iter().any(|what| what == kind), "{kind} asked: {made:?}");
        }

        let microkernel = wired.open().await.unwrap();
        let opened = log.noted().split_off(made.len());
        assert_eq!(opened, ["opened", "opened", "seeded"], "the two backends, then the seed");
        let frontend = FrontendDecl::new("test", |wiring| wiring.get::<Kernel>());
        let kernel = microkernel.frontend(frontend.uses::<Kernel>()).unwrap();
        let system = SecurityContext::system();
        let groups = kernel.entity_stores().groups.list(&system, &Query::all()).await;
        assert!(groups.is_ok(), "the kernel over the stores opened: {groups:?}");
    }

    /// What fails as the services are made is told as theirs, with the cause behind it.
    #[tokio::test]
    async fn a_service_that_cannot_be_made_is_named() {
        let yaml = "persistence:\n  entity_store:\n    type: nowhere\n";
        let refused = kernel_of(AppConfig::from_yaml(yaml).unwrap(), Vec::new(), |_| Vec::new())
            .await
            .map(drop)
            .unwrap_err();
        let message = format!("{refused:#}");
        assert!(message.starts_with(&format!("the service {STORES} failed: ")), "{message}");
        assert!(message.contains("nowhere"), "{message}");
    }

    /// A section of a library none claims is refused by its name, as the programs refuse it.
    #[tokio::test]
    async fn a_section_of_a_library_none_claims_is_refused() {
        let config = AppConfig::from_yaml("libraries:\n  x: {}\n").unwrap();
        let refused = kernel_of(config, Vec::new(), |_| Vec::new()).await.map(drop).unwrap_err();
        assert_eq!(
            format!("{refused:#}"),
            "The configuration has a section 'libraries.x' that no library claims",
            "{refused:#}"
        );
    }

    /// The service `locks` leases the sessions the procedures lock by the backend made beside the
    /// entity store, and the kernel's sessions share its leases: a session a procedure holds is
    /// leased here once, not refused as held elsewhere.
    #[tokio::test]
    async fn the_procedures_and_the_sessions_share_the_leases_of_the_service_locks() {
        let shared = Arc::new(SharedStore::default());
        let mut config = AppConfig::default();
        SharedStore::configure(&mut config);
        let stores = Persistence::in_memory(Policies::permitting_all());
        let policies = stores.policies().clone();
        let sections = Sections::of_plugins(&config);
        let platform: Vec<Arc<dyn caelumora_microkernel::Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::over(policies, Binding::default())),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(AgentsPlugin),
            Arc::new(ProjectsPlugin),
            Arc::new(TemplatesPlugin),
            Arc::new(ComponentsPlugin),
            Arc::new(WorkspacesPlugin::new(config.workspaces.clone())),
            Arc::new(ContentPlugin::new(config.content.clone())),
            Arc::new(StorePlugin::over(stores)),
            Arc::<SharedStore>::clone(&shared),
            Arc::new(KernelPlugin::new(config, sections, Vec::new())),
        ];
        let wired = MicrokernelBuilder::new().with_platform(platform).build().unwrap();
        let frontend = FrontendDecl::new("test", |wiring| wiring.get::<Kernel>());
        let microkernel = wired.open().await.unwrap();
        let kernel = microkernel.frontend(frontend.uses::<Kernel>()).unwrap();

        let id = SessionId::new();
        let held = Held::key(kernel.procedures(), Key::Session(id), true).await;
        assert!(shared.locks.holds(id), "held by the backend beside the entity store");
        let leased = kernel.session_register().leases().lease(id);
        assert!(leased.is_ok_and(|lease| lease.is_some()), "the procedure's lease, shared");
        held.release().await;
        assert!(!shared.locks.holds(id), "let go once nobody keeps it");
    }

    /// The backends of the stores are made with the secrets at hand, which are made before them:
    /// `probe`, kept in memory, can be made only with them, as a database that connects by one.
    #[tokio::test]
    async fn a_backend_of_the_stores_is_given_the_secrets() {
        let probe = BackendPlugin::<dyn PersistenceBackend>::new("probe", |origin, backends| {
            backends.register(origin, "probe", |_, _: NoParams, services| {
                service_of::<SecretManager>(services)?;
                Ok(Arc::new(MemoryStore::new()))
            })
        });
        let config = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: probe\n  state_store:\n    type: probe\n",
        )
        .unwrap();
        kernel_of(config, Vec::new(), |_| vec![Arc::new(probe)])
            .await
            .expect("made with the secrets");
    }

    /// A backend of the stores that keeps the entities alone, as a database of the entities
    /// before it keeps the states.
    #[derive(Debug)]
    struct EntitiesAlone(MemoryStore);

    impl PersistenceBackend for EntitiesAlone {
        fn documents(
            &self,
            kind: EntityKind,
            document_of: DocumentOf,
        ) -> StoreResult<Arc<dyn DocumentStorage>> {
            self.0.documents(kind, document_of)
        }

        fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>> {
            Err(StoreError::Backend("the ledger keeps no states".to_string()))
        }
    }

    /// A backend that keeps the entities alone is the entity store beside another of the states and
    /// fails the start as the state store, naming it.
    #[tokio::test]
    async fn a_backend_of_the_entities_alone_is_no_state_store() {
        let ledger = || {
            let ledger =
                BackendPlugin::<dyn PersistenceBackend>::new("ledger", |origin, backends| {
                    backends.register(origin, "ledger", |_, _: NoParams, _| {
                        Ok(Arc::new(EntitiesAlone(MemoryStore::new())))
                    })
                });
            vec![Arc::new(ledger) as Arc<dyn caelumora_microkernel::Plugin>]
        };
        let beside = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: ledger\n  state_store:\n    type: memory\n",
        )
        .unwrap();
        kernel_of(beside, Vec::new(), |_| ledger()).await.expect("the states kept in memory");
        let alone = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: ledger\n  state_store:\n    type: ledger\n",
        )
        .unwrap();
        let refused = kernel_of(alone, Vec::new(), |_| ledger())
            .await
            .map(drop)
            .expect_err("it keeps no states");
        assert!(
            format!("{refused:#}").contains(&format!(
                "the service {STORES} failed: backend: the ledger keeps no states"
            )),
            "{refused:#}"
        );
    }

    /// A service a plugin of the platform offers the kernel, as the models' manager is.
    trait Greeter: Send + Sync {}

    #[derive(Debug)]
    struct Hello;

    impl Greeter for Hello {}

    /// Offers the kernel a `Greeter` as the plugin of its name.
    struct Greets(&'static str);

    impl caelumora_microkernel::Plugin for Greets {
        fn name(&self) -> &'static str {
            self.0
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let offered = Services::empty().with::<dyn Greeter>(Arc::new(Hello));
            builder.service(
                ServiceDecl::given(self.0).offers::<Services>(Arc::new(offered), Reach::SERVICES),
            )
        }
    }

    /// The services a plugin of the platform offers are the kernel's to offer; one offered twice
    /// keeps the kernel from being built, naming the plugin that did.
    #[tokio::test]
    async fn the_services_a_plugin_of_the_platform_offers_are_offered_by_the_kernel() {
        let greets = |names: &[&'static str]| {
            let plugins = names.iter().map(|name| Arc::new(Greets(name)) as _);
            plugins.collect::<Vec<Arc<dyn caelumora_microkernel::Plugin>>>()
        };
        let kernel = kernel_of(AppConfig::default(), Vec::new(), |_| greets(&["hello"]))
            .await
            .expect("offered once");
        assert!(kernel.services().get::<dyn Greeter>().is_some(), "the kernel offers it");
        let refused = kernel_of(AppConfig::default(), Vec::new(), |_| greets(&["hello", "again"]))
            .await
            .map(drop)
            .expect_err("offered twice");
        let message = format!("{refused:#}");
        assert!(message.contains("Greeter") && message.contains("again"), "{message}");
    }
}
