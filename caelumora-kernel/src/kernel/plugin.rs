//! How the kernel is joined to a program: as services of the microkernel.

use super::{Kernel, KernelBuilder};
use crate::backend::Backends;
use crate::plugin::Plugin;
use crate::secret;
use anyhow::{Context, Result};
use async_trait::async_trait;
use caelumora_api::component::Services;
use caelumora_api::library::Library;
use caelumora_domain::config::{AppConfig, BackendConfig};
use caelumora_events::bus::EventBus;
use caelumora_factory::BackendError;
use caelumora_locks::{ProcedureExecutor, SessionLeases, SessionLocks};
use caelumora_microkernel::{
    Circle, Opens, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use caelumora_security::secret::SecretManager;
use caelumora_security::Policies;
use caelumora_store::memberships::StoreMemberships;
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

    /// Registers the services.
    ///
    /// The backends are gathered once, since what makes the backends of a plugin may share state,
    /// such as the connections to a database. The configured policies learn who belongs to a group
    /// from the store they guard, which the kernel binds once it has opened it; it binds it over
    /// given policies too, where nobody reads it.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let backends = self.composition.backends().map_err(|e| builder.failed(e))?;
        let backends = Arc::new(backends);
        let memberships = Arc::new(StoreMemberships::new());
        builder.service(policies(&self.composition, &memberships))?;
        builder.service(locks(&self.composition, &backends))?;
        builder.service(secrets(&self.composition, &backends))?;
        builder.service(stores(&self.composition, &backends))?;
        builder.service(kernel(&self.composition, &backends, &memberships))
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

/// The service `locks`: the executor of the procedures, leasing the sessions they lock by what
/// `backends` makes beside the entity store, where its type has it.
fn locks(composition: &Arc<Composition>, backends: &Arc<Backends>) -> ServiceDecl {
    let (composition, backends) = (Arc::clone(composition), Arc::clone(backends));
    ServiceDecl::new("locks", move |wiring| {
        let leases = session_leases(&backends, &composition.config);
        let leases = Arc::new(leases.map_err(|e| wiring.failed(e))?);
        let executor = Arc::new(ProcedureExecutor::new(Arc::clone(&leases)));
        Ok(Provided::new().with(executor).with(leases))
    })
    .provides::<ProcedureExecutor>(SERVICES)
    .provides::<SessionLeases>(SERVICES)
}

/// The leases of sessions by what `backends` makes beside the entity store `config` names, where
/// its type has it: what holds the sessions against the other processes that share the stores.
/// It is asked for no service.
///
/// # Errors
/// `BackendError` if its type has it and it cannot be made.
pub(crate) fn session_leases(
    backends: &Backends,
    config: &AppConfig,
) -> Result<SessionLeases, BackendError> {
    let entity_store = &config.persistence.entity_store;
    let locks = backends
        .knows::<dyn SessionLocks>(&entity_store.kind)
        .then(|| {
            backends.make_one::<dyn SessionLocks>(
                "session locks",
                "entity_store",
                entity_store,
                &Services::empty(),
            )
        })
        .transpose()?;
    Ok(SessionLeases::new(locks))
}

/// The service `secrets`, its vaults made by `backends`.
fn secrets(composition: &Arc<Composition>, backends: &Arc<Backends>) -> ServiceDecl {
    let (composition, backends) = (Arc::clone(composition), Arc::clone(backends));
    ServiceDecl::new("secrets", move |wiring| {
        let policies = wiring.get::<Policies>()?;
        let secrets = composition.secrets(&backends, &policies);
        Ok(Provided::new().with(Arc::new(secrets.map_err(|e| wiring.failed(e))?)))
    })
    .uses::<Policies>()
    .provides::<SecretManager>(SERVICES)
}

/// The service `stores`, over backends made by `backends`, which it opens.
fn stores(composition: &Arc<Composition>, backends: &Arc<Backends>) -> ServiceDecl {
    let (composition, backends) = (Arc::clone(composition), Arc::clone(backends));
    ServiceDecl::new("stores", move |wiring| {
        let (policies, secrets) = (wiring.get::<Policies>()?, wiring.get::<SecretManager>()?);
        let stores = composition.stores(&backends, &policies, secrets);
        let stores = stores.map_err(|e| wiring.failed(e))?;
        Ok(Provided::new().with(Arc::new(stores.clone())).opens(Arc::new(Backing(stores))))
    })
    .uses::<Policies>()
    .uses::<SecretManager>()
    .provides::<Persistence>(SERVICES)
}

/// The service `kernel`, which binds `memberships` to its store of groups and loads its seed as it
/// opens.
fn kernel(
    composition: &Arc<Composition>,
    backends: &Arc<Backends>,
    memberships: &Arc<StoreMemberships>,
) -> ServiceDecl {
    let composition = Arc::clone(composition);
    let (backends, memberships) = (Arc::clone(backends), Arc::clone(memberships));
    ServiceDecl::new("kernel", move |wiring| {
        let builder = KernelBuilder::new(
            wiring.get::<Persistence>()?.as_ref().clone(),
            wiring.get::<SecretManager>()?,
            wiring.get::<Policies>()?.as_ref().clone(),
            wiring.get::<EventBus>()?,
            wiring.get::<ProcedureExecutor>()?,
            wiring.get::<SessionLeases>()?,
            &composition.config,
            Arc::clone(&backends),
        );
        let kernel = builder.and_then(|builder| {
            memberships.bind(&builder.entity_stores().groups);
            composition.kernel(builder)
        });
        let kernel = kernel.map_err(|e| wiring.failed(e))?;
        let files = composition.config.seed.clone();
        let seed = Arc::new(Seeding { kernel: Arc::clone(&kernel), files });
        Ok(Provided::new().with(kernel).opens(seed))
    })
    .uses::<Persistence>()
    .uses::<SecretManager>()
    .uses::<Policies>()
    .uses::<EventBus>()
    .uses::<ProcedureExecutor>()
    .uses::<SessionLeases>()
    .provides::<Kernel>(Reach::of(Circle::Platform, &[Role::Frontend]))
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

    /// The kernel's backends and those of its plugins.
    ///
    /// # Errors
    /// As `Backends::with_plugins`.
    fn backends(&self) -> Result<Backends> {
        let plugins: Vec<&dyn Plugin> = self.plugins.iter().map(Arc::as_ref).collect();
        Ok(Backends::with_plugins(&plugins)?)
    }

    /// The secrets of the vaults configured, under `policies`.
    ///
    /// # Errors
    /// If a vault cannot be made, or the vaults cannot be used together.
    fn secrets(&self, backends: &Backends, policies: &Policies) -> Result<SecretManager> {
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
        backends: &Backends,
        policies: &Policies,
        secrets: Arc<SecretManager>,
    ) -> Result<Persistence> {
        if let Some((persistence, _)) = &self.given {
            return Ok(persistence.clone());
        }
        let services = offered(policies).with(secrets);
        let backend = |what: &str, name: &str, config: &BackendConfig| {
            backends.make_one::<dyn PersistenceBackend>(what, name, config, &services)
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
    use crate::testing::kernel_of;
    use caelumora_api::component::NoParams;
    use caelumora_api::error::RegisteredTwice;
    use caelumora_domain::lock::Key;
    use caelumora_domain::query::Query;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::{EntityKind, StoreResult};
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_microkernel::{FrontendDecl, MicrokernelBuilder};
    use caelumora_security::SecurityContext;
    use caelumora_store::documents::{DocumentOf, DocumentStorage};
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::StateStore;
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

    /// Brings the backend `noting` and the seed section `noted`, both noting in its log.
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

        fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
            let log = Arc::clone(&self.0);
            backends.register::<dyn PersistenceBackend, _, _>("noting", move |_, _: NoParams, _| {
                let memory = Arc::new(MemoryStore::new());
                Ok(Arc::new(Noting { log: Arc::clone(&log), memory }))
            })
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

        let wired =
            MicrokernelBuilder::new().platform(&EventsPlugin).platform(&plugin).build().unwrap();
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
        let refused =
            kernel_of(AppConfig::from_yaml(yaml).unwrap(), Vec::new()).await.map(drop).unwrap_err();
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
        let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::<SharedStore>::clone(&shared)];
        let (persistence, policies) = (Persistence::in_memory(), Policies::permitting_all());
        let plugin = KernelPlugin::over(config, plugins, Vec::new(), persistence, policies);
        let wired =
            MicrokernelBuilder::new().platform(&EventsPlugin).platform(&plugin).build().unwrap();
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
}
