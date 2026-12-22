//! How the kernel is joined to a program: as services of the microkernel.

use super::{Kernel, KernelBuilder};
use crate::backend::{brought, gathered};
use crate::content::ContentStorage;
use crate::plugin::Plugin;
use crate::secret;
use crate::user::UserBackend;
use crate::workspace::storage::WorkspaceStorage;
use anyhow::{Context, Result};
use async_trait::async_trait;
use caelumora_api::component::{NoParams, Services};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::library::Library;
use caelumora_domain::config::{AppConfig, BackendConfig};
use caelumora_events::bus::EventBus;
use caelumora_factory::{BackendError, BackendFactories, Backends};
use caelumora_locks::{ProcedureExecutor, SessionLeases, SessionLocks};
use caelumora_microkernel::{
    Circle, Opens, PluginBuilder, Provided, Reach, Role, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::secret::{SecretBackend, SecretManager};
use caelumora_security::Policies;
use caelumora_store::directories::StoreDirectories;
use caelumora_store::memberships::StoreMemberships;
use caelumora_store::memory::MemoryStore;
use caelumora_store::{Persistence, PersistenceBackend};
use std::error::Error;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// Reaches the services of the platform.
const SERVICES: Reach = Reach::of(Circle::Platform, &[Role::Service]);

/// The service `kernel` with those it is made of, as a configuration describes them.
///
/// | Service | Provides | Opens |
/// |---|---|---|
/// | `policies` | `Policies` | |
/// | `locks` | `ProcedureExecutor`, `SessionLeases` | |
/// | `secrets` | `SecretManager` | |
/// | `stores` | `Persistence` | the backends of the stores |
/// | `kernel` | `Kernel` | the seed |
///
/// The kernel uses the `EventBus` beside them, which the plugin of the bus provides.
pub struct KernelPlugin {
    composition: Arc<Composition>,
}

/// What the services of a `KernelPlugin` are made of.
struct Composition {
    config: AppConfig,
    plugins: Vec<Arc<dyn Plugin>>,
    libraries: Vec<Arc<dyn Library>>,
    /// The stores and the policies, where they are not made as `config` describes them.
    given: Option<(Persistence, Policies)>,
}

impl KernelPlugin {
    /// The plugin of the kernel `config` describes, with the kernel's `plugins` and `libraries`.
    pub fn new(
        config: AppConfig,
        plugins: Vec<Arc<dyn Plugin>>,
        libraries: Vec<Arc<dyn Library>>,
    ) -> Self {
        Self { composition: Arc::new(Composition { config, plugins, libraries, given: None }) }
    }
}

/// What tests give a kernel past its configuration: the stores and the policies.
#[cfg(any(test, feature = "test-support"))]
impl KernelPlugin {
    /// The plugin of a kernel over the stores `persistence` and the policies `policies`, the rest
    /// as `new`.
    pub fn over(
        config: AppConfig,
        plugins: Vec<Arc<dyn Plugin>>,
        libraries: Vec<Arc<dyn Library>>,
        persistence: Persistence,
        policies: Policies,
    ) -> Self {
        let given = Some((persistence, policies));
        Self { composition: Arc::new(Composition { config, plugins, libraries, given }) }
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

    /// Registers the services, each gathering the backends of what it serves.
    ///
    /// The configured policies learn who belongs to a group from the store they guard, which the
    /// kernel binds once it has opened it; it binds it over given policies too, where nobody reads
    /// it.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let memberships = Arc::new(StoreMemberships::new());
        builder.service(policies(&self.composition, &memberships))?;
        builder.service(locks(&self.composition.config))?;
        builder.service(secrets(&self.composition))?;
        builder.service(stores(&self.composition))?;
        builder.service(kernel(&self.composition, &memberships))
    }
}

/// The service `policies`, which learn who belongs to a group from `memberships`.
fn policies(composition: &Arc<Composition>, memberships: &Arc<StoreMemberships>) -> ServiceDecl {
    let (composition, memberships) = (Arc::clone(composition), Arc::clone(memberships));
    ServiceDecl::new("policies", move |_| {
        Ok(Provided::new().with(Arc::new(composition.policies(&memberships))))
    })
    .provides::<Policies>(SERVICES)
}

/// The service `locks` of the kernel `config` describes: the executor of the procedures, leasing
/// the sessions they lock by what the plugins bring beside the entity store, where its type has it.
pub(crate) fn locks(config: &AppConfig) -> ServiceDecl {
    let config = config.clone();
    ServiceDecl::new("locks", move |wiring| {
        let backends = brought::<dyn SessionLocks>(wiring)?;
        let leases = session_leases(&backends, &config);
        let leases = Arc::new(leases.map_err(|e| wiring.failed(e))?);
        let executor = Arc::new(ProcedureExecutor::new(Arc::clone(&leases)));
        Ok(Provided::new().with(executor).with(leases))
    })
    .needs::<dyn BackendFactories<dyn SessionLocks>>()
    .provides::<ProcedureExecutor>(SERVICES)
    .provides::<SessionLeases>(SERVICES)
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

/// The service `secrets`, its vaults over the kernel's backends of secrets and the plugins'.
fn secrets(composition: &Arc<Composition>) -> ServiceDecl {
    let composition = Arc::clone(composition);
    ServiceDecl::new("secrets", move |wiring| {
        let backends = gathered(wiring, secret::register_backends)?;
        let policies = wiring.get::<Policies>()?;
        let secrets = composition.secrets(&backends, &policies);
        Ok(Provided::new().with(Arc::new(secrets.map_err(|e| wiring.failed(e))?)))
    })
    .uses::<Policies>()
    .needs::<dyn BackendFactories<dyn SecretBackend>>()
    .provides::<SecretManager>(SERVICES)
}

/// The service `stores`, over the kernel's backends of the stores or the plugins', which it opens.
fn stores(composition: &Arc<Composition>) -> ServiceDecl {
    let composition = Arc::clone(composition);
    ServiceDecl::new("stores", move |wiring| {
        let backends = gathered(wiring, in_memory)?;
        let (policies, secrets) = (wiring.get::<Policies>()?, wiring.get::<SecretManager>()?);
        let stores = composition.stores(&backends, &policies, secrets);
        let stores = stores.map_err(|e| wiring.failed(e))?;
        Ok(Provided::new().with(Arc::new(stores.clone())).opens(Arc::new(Backing(stores))))
    })
    .uses::<Policies>()
    .uses::<SecretManager>()
    .needs::<dyn BackendFactories<dyn PersistenceBackend>>()
    .provides::<Persistence>(SERVICES)
}

/// Registers the kernel's backend of the stores, `memory`, with `backends`.
///
/// # Errors
/// `RegisteredTwice` if it is registered already.
fn in_memory(
    origin: &str,
    backends: &mut Backends<dyn PersistenceBackend>,
) -> Result<(), RegisteredTwice> {
    backends.register(origin, "memory", |_, _: NoParams, _| Ok(Arc::new(MemoryStore::new())))
}

/// The service `kernel`, which binds `memberships` to its store of groups and loads its seed as it
/// opens.
fn kernel(composition: &Arc<Composition>, memberships: &Arc<StoreMemberships>) -> ServiceDecl {
    let plugins = composition.plugins.clone();
    let (composition, memberships) = (Arc::clone(composition), Arc::clone(memberships));
    kernel_service(&plugins, move |wiring| {
        let kernel = kernel_builder(wiring, &composition.config).and_then(|builder| {
            memberships.bind(&builder.entity_stores().groups);
            composition.kernel(builder)
        });
        let kernel = kernel.map_err(|e| wiring.failed(e))?;
        let files = composition.config.seed.clone();
        let seed = Arc::new(Seeding { kernel: Arc::clone(&kernel), files });
        Ok(Provided::new().with(kernel).opens(seed))
    })
    .provides::<Kernel>(Reach::of(Circle::Platform, &[Role::Frontend]))
}

/// The service `kernel`, made by `factory`, with what it uses and needs: the services the kernel
/// is made of, the backends of what it serves, and what `plugins` declare beside them.
pub(crate) fn kernel_service(
    plugins: &[Arc<dyn Plugin>],
    factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
) -> ServiceDecl {
    let kernel = ServiceDecl::new("kernel", factory)
        .uses::<Persistence>()
        .uses::<SecretManager>()
        .uses::<Policies>()
        .uses::<EventBus>()
        .uses::<ProcedureExecutor>()
        .uses::<SessionLeases>()
        .needs::<dyn BackendFactories<dyn WorkspaceStorage>>()
        .needs::<dyn BackendFactories<dyn ContentStorage>>()
        .needs::<dyn BackendFactories<dyn UserBackend>>()
        .needs::<dyn BackendFactories<dyn StoreDirectories>>();
    plugins.iter().fold(kernel, |kernel, plugin| plugin.wired(kernel))
}

/// The builder of the kernel `config` describes, of the services `wiring` hands the service
/// `kernel`.
///
/// # Errors
/// As `Wiring::get` and `KernelBuilder::new`.
pub(crate) fn kernel_builder<'w>(
    wiring: &'w Wiring<'w>,
    config: &AppConfig,
) -> Result<KernelBuilder<'w>> {
    KernelBuilder::new(
        wiring.get::<Persistence>()?.as_ref().clone(),
        wiring.get::<SecretManager>()?,
        wiring.get::<Policies>()?.as_ref().clone(),
        wiring.get::<EventBus>()?,
        wiring.get::<ProcedureExecutor>()?,
        wiring.get::<SessionLeases>()?,
        config,
        wiring,
    )
}

impl Composition {
    /// The policies given, or those configured, learning who belongs to a group from
    /// `memberships`.
    fn policies(&self, memberships: &Arc<StoreMemberships>) -> Policies {
        match &self.given {
            Some((_, policies)) => policies.clone(),
            None => Policies::configured(&self.config, Arc::<StoreMemberships>::clone(memberships)),
        }
    }

    /// The secrets of the vaults configured, under `policies`.
    ///
    /// # Errors
    /// If a vault cannot be made, or the vaults cannot be used together.
    fn secrets(
        &self,
        backends: &Backends<dyn SecretBackend>,
        policies: &Policies,
    ) -> Result<SecretManager> {
        let vaults = secret::vaults(backends, &self.config.secrets, &offered(policies))?;
        SecretManager::new(vaults, Arc::clone(policies.access_policy()))
            .context("Cannot make the vaults of secrets")
    }

    /// The stores given, or those over the backends configured, which may ask for `secrets`.
    ///
    /// # Errors
    /// If a backend cannot be made, or that of the states keeps none.
    fn stores(
        &self,
        backends: &Backends<dyn PersistenceBackend>,
        policies: &Policies,
        secrets: Arc<SecretManager>,
    ) -> Result<Persistence> {
        if let Some((persistence, _)) = &self.given {
            return Ok(persistence.clone());
        }
        let services = offered(policies).with(secrets);
        let backend = |what: &str, name: &str, config: &BackendConfig| {
            backends.make_one(what, name, config, &services)
        };
        let config = &self.config.persistence;
        let states = backend("state store", "state_store", &config.state_store)?;
        let entities = backend("entity store", "entity_store", &config.entity_store)?;
        Persistence::new(entities, states).context("Cannot make the state store")
    }

    /// The kernel `builder` builds once the plugins, then the libraries, have registered.
    ///
    /// # Errors
    /// As `KernelBuilder::plugin`, `library` and `build`.
    fn kernel(&self, mut builder: KernelBuilder) -> Result<Arc<Kernel>> {
        for plugin in &self.plugins {
            builder.plugin(plugin.as_ref())?;
        }
        for library in &self.libraries {
            builder.library(library.as_ref())?;
        }
        builder.build()
    }
}

/// What the backends of the secrets and of the stores may ask for: each of `policies`.
fn offered(policies: &Policies) -> Services {
    Services::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()))
}

/// Opens the backends of the stores, which by then know every kind.
struct Backing(Persistence);

#[async_trait]
impl Opens for Backing {
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>> {
        Ok(self.0.open().await?)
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
    use crate::seed::SeedSection;
    use crate::session::testing::SharedStore;
    use crate::testing::{kernel_of, BackendPlugin};
    use crate::workspace::storage::WorkspaceStorage;
    use caelumora_api::component::NoParams;
    use caelumora_api::component::{service_of, Params, Services};
    use caelumora_domain::config::BackendConfig;
    use caelumora_domain::lock::Key;
    use caelumora_domain::query::Query;
    use caelumora_domain::secret::SecretResult;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::store::{EntityKind, StoreResult};
    use caelumora_domain::user::User;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_microkernel::{FrontendDecl, MicrokernelBuilder};
    use caelumora_security::SecurityContext;
    use caelumora_store::documents::{DocumentOf, DocumentStorage};
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::StateStore;
    use serde::Deserialize;
    use serde_json::json;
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
        async fn seed(&self, _section: Value) -> Result<()> {
            self.0.note("seeded");
            Ok(())
        }
    }

    impl Plugin for Notes {
        fn name(&self) -> &'static str {
            "notes"
        }

        fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
            Ok(kernel.seed_section("noted", Arc::new(Notes(Arc::clone(&self.0))))?)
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
        let notes: Arc<dyn Plugin> = Arc::new(Notes(Arc::clone(&log)));
        let plugin = KernelPlugin::new(AppConfig::from_yaml(&yaml).unwrap(), vec![notes], vec![]);
        let noted = Arc::clone(&log);
        let noting =
            BackendPlugin::<dyn PersistenceBackend>::new("noting", move |origin, backends| {
                let log = Arc::clone(&noted);
                backends.register(origin, "noting", move |_, _: NoParams, _| {
                    let memory = Arc::new(MemoryStore::new());
                    Ok(Arc::new(Noting { log: Arc::clone(&log), memory }))
                })
            });

        let microkernel = MicrokernelBuilder::new().platform(&EventsPlugin).platform(&noting);
        let wired = microkernel.platform(&plugin).build().unwrap();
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
        let refused = kernel_of(AppConfig::from_yaml(yaml).unwrap(), Vec::new(), Vec::new())
            .await
            .map(drop)
            .unwrap_err();
        let message = format!("{refused:#}");
        assert!(message.starts_with("the service stores failed: "), "{message}");
        assert!(message.contains("nowhere"), "{message}");
    }

    /// The service `locks` leases the sessions the procedures lock by the backend made beside the
    /// entity store, and the kernel's sessions share its leases: a session a procedure holds is
    /// leased here once, not refused as held elsewhere.
    #[tokio::test]
    async fn the_procedures_and_the_sessions_share_the_leases_of_the_service_locks() {
        let shared = Arc::new(SharedStore::default());
        let mut config = AppConfig::default();
        SharedStore::configure(&mut config);
        let (persistence, policies) = (Persistence::in_memory(), Policies::permitting_all());
        let plugin = KernelPlugin::over(config, Vec::new(), Vec::new(), persistence, policies);
        let microkernel = MicrokernelBuilder::new().platform(&EventsPlugin);
        let wired = microkernel.platform(shared.as_ref()).platform(&plugin).build().unwrap();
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

    /// Brings vaults of secrets `vault`, each telling the one secret it is configured with.
    fn vault() -> Arc<dyn caelumora_microkernel::Plugin> {
        Arc::new(BackendPlugin::<dyn SecretBackend>::new("vault", |origin, backends| {
            backends.register(origin, "vault", |_, config: VaultConfig, _| {
                Ok(Arc::new(VaultSecrets(config.secret)))
            })
        }))
    }

    #[derive(Debug)]
    struct VaultSecrets(String);

    #[async_trait]
    impl SecretBackend for VaultSecrets {
        async fn get_secret(&self, _key: &str) -> SecretResult<Option<String>> {
            Ok(Some(self.0.clone()))
        }
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct VaultConfig {
        secret: String,
    }

    impl Params for VaultConfig {}

    /// A plugin of the platform brings a backend of a service of the kernel; without it, the
    /// configuration that names its type is refused, naming what could not be made.
    #[tokio::test]
    async fn a_plugin_of_the_platform_brings_a_backend_of_a_service_of_the_kernel() {
        let config = AppConfig::from_yaml(
            "secrets:\n  vaults:\n    remote:\n      type: vault\n      secret: s3cr3t\n",
        )
        .unwrap();
        let kernel = kernel_of(config.clone(), Vec::new(), vec![vault()]).await.unwrap();
        let remote = SecretRef::new("remote/ANY").unwrap();
        let secrets = kernel.secret_manager();
        let told = secrets.resolve(&SecurityContext::system(), &remote, None).await;
        assert_eq!(told.unwrap(), "s3cr3t", "made by the plugin's factory");
        let without = kernel_of(config, Vec::new(), Vec::new())
            .await
            .map(drop)
            .expect_err("nobody brings it");
        assert!(
            format!("{without:#}").contains("the vault of secrets 'remote' (vault)"),
            "{without:#}"
        );
    }

    /// A plugin that brings a backend of a type the kernel registered for the service already is
    /// refused, naming both.
    #[tokio::test]
    async fn a_backend_of_a_type_the_kernel_registered_already_is_refused() {
        let twice = BackendPlugin::<dyn WorkspaceStorage>::new("twice", |origin, backends| {
            backends.register(origin, "local", |_, _: NoParams, _| unreachable!("never registered"))
        });
        let refused = kernel_of(AppConfig::default(), Vec::new(), vec![Arc::new(twice)])
            .await
            .map(drop)
            .expect_err("the kernel's");
        assert!(
            format!("{refused:#}").contains(
                "The backend 'local' of WorkspaceStorage is registered by the kernel and again by \
                 the plugin twice"
            ),
            "{refused:#}"
        );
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
        kernel_of(config, Vec::new(), vec![Arc::new(probe)]).await.expect("made with the secrets");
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
        kernel_of(beside, Vec::new(), ledger()).await.expect("the states kept in memory");
        let alone = AppConfig::from_yaml(
            "persistence:\n  entity_store:\n    type: ledger\n  state_store:\n    type: ledger\n",
        )
        .unwrap();
        let refused =
            kernel_of(alone, Vec::new(), ledger()).await.map(drop).expect_err("it keeps no states");
        assert!(
            format!("{refused:#}")
                .contains("Cannot make the state store: backend: the ledger keeps no states"),
            "{refused:#}"
        );
    }

    /// The stores keep their data in memory unless a plugin brings another backend; a store that
    /// cannot be made is refused naming it.
    #[test]
    fn the_stores_keep_their_data_in_memory() {
        let mut backends = Backends::new();
        in_memory("the kernel", &mut backends).unwrap();
        let make = |name, key, params| {
            let config = BackendConfig::new(name, params);
            backends.make_one("entity store", key, &config, &Services::empty())
        };
        let kept = make("memory", "entity_store", json!(null)).unwrap();
        let stores = Persistence::over(kept).expect("its states, too");
        stores.entity_store::<User>(&Policies::permitting_all()).expect("any kind is kept");

        let refused = make("memory", "entity_store", json!({ "path": "x" }));
        let refused = refused.map(drop).unwrap_err().to_string();
        assert!(
            refused.contains("the entity store (memory)") && refused.contains("path"),
            "{refused}"
        );
        let refused = make("json", "entity_store", json!({ "path": "x" }));
        let refused = refused.map(drop).unwrap_err().to_string();
        assert!(
            refused.contains("the entity store (json)") && refused.contains("known are: memory"),
            "without its plugin: {refused}"
        );
    }

    /// A service a plugin's backends serve, as the models are.
    trait Greeter: Send + Sync {}

    #[derive(Debug)]
    struct Hello;

    impl Greeter for Hello {}

    /// Makes the greeters its section names, having declared that the kernel needs them, if
    /// `declared`.
    struct Greets {
        declared: bool,
    }

    impl Plugin for Greets {
        fn name(&self) -> &'static str {
            "greets"
        }

        fn wired(&self, kernel: ServiceDecl) -> ServiceDecl {
            match self.declared {
                true => kernel.needs::<dyn BackendFactories<dyn Greeter>>(),
                false => kernel,
            }
        }

        fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
            let configs = [("front".to_string(), BackendConfig::new("hello", json!(null)))];
            let greeters = kernel.make_named::<dyn Greeter>("greeter", &configs.into())?;
            assert!(greeters.get("front").is_some(), "made by the plugin of the platform");
            Ok(())
        }
    }

    /// A plugin is given the backends of its service the plugins of the platform bring, if it
    /// declared that the kernel needs them, and refused them otherwise.
    #[tokio::test]
    async fn a_plugin_is_given_the_backends_it_declared_it_needs() {
        let hello = || {
            let hello = BackendPlugin::<dyn Greeter>::new("hello", |origin, backends| {
                backends.register(origin, "hello", |_, _: NoParams, _| Ok(Arc::new(Hello)))
            });
            vec![Arc::new(hello) as Arc<dyn caelumora_microkernel::Plugin>]
        };
        let greets = |declared| vec![Arc::new(Greets { declared }) as Arc<dyn Plugin>];
        kernel_of(AppConfig::default(), greets(true), hello()).await.expect("declared");
        let refused = kernel_of(AppConfig::default(), greets(false), hello())
            .await
            .map(drop)
            .expect_err("not declared");
        let message = format!("{refused:#}");
        assert!(
            message.contains("did not declare that it needs") && message.contains("Greeter"),
            "{message}"
        );
    }
}
