//! How the workspaces are joined to a program: as the service `workspaces` of the microkernel,
//! which makes their manager over the storages the configuration names.

use crate::manager::lifecycle_of_workspaces;
use crate::storage::{register_backends, WorkspaceStorage};
use crate::WorkspaceManager;
use caelumora_domain::config::WorkspacesConfig;
use caelumora_domain::workspace::Workspace;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_entity::scoped::ScopeHolders;
use caelumora_events::bus::EventBus;
use caelumora_factory::type_map::TypeMap;
use caelumora_factory::{BackendFactories, Backends, NamedBackends};
use caelumora_groups::GroupManager;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_secrets::SecretManager;
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The name of the service of the workspaces.
const WORKSPACES: &str = "workspaces";

/// The service `workspaces`: the manager of the workspaces over their lifecycle, which it provides
/// with the storages of workspaces the configuration names, by their names, over the backends the
/// plugins bring beside its own, `local` and `directory`.
///
/// The lifecycle purges a workspace's place, then its controller, and puts a workspace into a scope
/// only while the holders of scopes it binds hold it: the kernel's, which uses the lifecycle in
/// turn, so that what lies in a scope goes with its holder. A backend of the storages may ask for
/// the policies and the secrets.
///
/// | Service | Uses | Binds | Provides |
/// |---|---|---|---|
/// | `workspaces` | `Persistence`, `EventBus`, `Policies`, `SecretManager`, `GroupManager` | `dyn ScopeHolders` | `WorkspaceManager`, `Lifecycle<Workspace>`, `NamedBackends<dyn WorkspaceStorage>` |
#[derive(Debug)]
pub struct WorkspacesPlugin {
    config: WorkspacesConfig,
}

impl WorkspacesPlugin {
    /// The workspaces in the storages `config` names.
    pub fn new(config: WorkspacesConfig) -> Self {
        Self { config }
    }
}

impl Plugin for WorkspacesPlugin {
    fn name(&self) -> &'static str {
        WORKSPACES
    }

    /// Registers the service `workspaces`, which collects the backends of workspaces the plugins
    /// bring.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let config = self.config.clone();
        builder.service(
            ServiceDecl::new(WORKSPACES, move |wiring| made(wiring, &config))
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<SecretManager>()
                .uses::<GroupManager>()
                .collects::<dyn BackendFactories<dyn WorkspaceStorage>>()
                .binds::<dyn ScopeHolders>()
                .provides::<WorkspaceManager>(Reach::SERVICES)
                .provides::<Lifecycle<Workspace>>(Reach::SERVICES)
                .provides::<NamedBackends<dyn WorkspaceStorage>>(Reach::SERVICES),
        )
    }
}

/// The workspaces kept in the stores the wiring hands, in the storages `config` names, by a
/// lifecycle asking its policies and announced on its event bus. The manager asks its groups.
///
/// # Errors
/// As `Wiring::get` and `Wiring::binding`; as `configured`; if the store of workspaces cannot be
/// opened.
fn made(wiring: &Wiring<'_>, config: &WorkspacesConfig) -> Result<Provided, WiringError> {
    let storages = Arc::new(configured(wiring, config)?);
    let persistence = wiring.get::<Persistence>()?;
    let store = persistence.entity_store::<Workspace>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let events = wiring.get::<EventBus>()?;
    let controllers = Arc::new(LiveRegistry::default());
    let holders: Arc<dyn ScopeHolders> = Arc::new(wiring.binding::<dyn ScopeHolders>()?);
    let policy = Arc::clone(policies.access_policy());
    let lifecycle =
        lifecycle_of_workspaces(&store, &events, policy, &controllers, &storages, &holders);
    let lifecycle = Arc::new(lifecycle);
    let groups: Arc<dyn NamedGroups> = wiring.get::<GroupManager>()?;
    let manager = WorkspaceManager::new(
        Arc::clone(&lifecycle),
        controllers,
        Arc::clone(&storages),
        groups,
        events,
        &policies,
    );
    Ok(Provided::new().with(Arc::new(manager)).with(lifecycle).with(storages))
}

/// The storages of workspaces `config` names, over the backends the plugins of `wiring` bring and
/// the workspaces' own, each backend given the policies and the secrets the wiring hands.
///
/// # Errors
/// As `Wiring::get` and `Wiring::collected`; if a type of backend is brought twice, or a storage
/// cannot be made.
fn configured(
    wiring: &Wiring<'_>,
    config: &WorkspacesConfig,
) -> Result<NamedBackends<dyn WorkspaceStorage>, WiringError> {
    let plugins = wiring.collected::<dyn BackendFactories<dyn WorkspaceStorage>>()?;
    let mut backends = Backends::new();
    register_backends("the workspaces", &mut backends)
        .and_then(|()| backends.collect(&plugins))
        .map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let services = TypeMap::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()))
        .with(wiring.get::<SecretManager>()?);
    let storages = backends.make_named("storage of workspaces", &config.storage, &services);
    storages.map_err(|e| wiring.failed(e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::ProcessKey;
    use crate::WorkspaceSpec;
    use async_trait::async_trait;
    use caelumora_api::workspace::files::WorkspaceFiles;
    use caelumora_api::workspace::shell::Shell;
    use caelumora_api::workspace::StorageResult;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::config::{AppConfig, BackendConfig};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::{StoreError, StoreResult};
    use caelumora_domain::user::UserId;
    use caelumora_domain::workspace::WorkspaceId;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_factory::{FactoryError, NoParams, RegisteredTwice};
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::{Binding, Microkernel, MicrokernelBuilder};
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::confidentiality::ConfidentialityPolicy;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::{AccessPolicy, SecurityContext};
    use caelumora_store::plugin::StorePlugin;
    use caelumora_users::plugin::UsersPlugin;
    use serde_json::{json, Value};
    use std::error::Error;
    use std::sync::{Mutex, OnceLock};

    /// What the service provides, as a service that uses it is handed it.
    struct Handed {
        manager: Arc<WorkspaceManager>,
        storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    }

    /// A service that provides the workspaces' lifecycle holders of scopes, which hold no session's
    /// scope and note every scope asked of them, and uses what the service provides.
    #[derive(Default)]
    struct Probe {
        asked: Arc<Mutex<Vec<Scope>>>,
        handed: Arc<OnceLock<Handed>>,
    }

    /// Holders of the scopes no session holds, which note the scopes asked of them.
    struct NoSessions(Arc<Mutex<Vec<Scope>>>);

    #[async_trait]
    impl ScopeHolders for NoSessions {
        async fn require_held(&self, _: &SecurityContext, scope: &Scope) -> StoreResult<()> {
            self.0.lock().unwrap().push(scope.clone());
            match scope {
                Scope::SessionScope { .. } => {
                    Err(StoreError::NotFound { entity: "session", id: "held by nobody".into() })
                }
                _ => Ok(()),
            }
        }
    }

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let (asked, handed) = (Arc::clone(&self.asked), Arc::clone(&self.handed));
            let service = ServiceDecl::new("probe", move |wiring| {
                wiring.get::<Lifecycle<Workspace>>()?;
                let manager = wiring.get::<WorkspaceManager>()?;
                let storages = wiring.get::<NamedBackends<dyn WorkspaceStorage>>()?;
                let _ = handed.set(Handed { manager, storages });
                let holders: Arc<dyn ScopeHolders> = Arc::new(NoSessions(Arc::clone(&asked)));
                Ok(Provided::new().with(holders))
            });
            builder.service(
                service
                    .uses::<WorkspaceManager>()
                    .uses::<Lifecycle<Workspace>>()
                    .uses::<NamedBackends<dyn WorkspaceStorage>>()
                    .provides::<dyn ScopeHolders>(Reach::SERVICES),
            )
        }
    }

    /// A plugin that brings backends of workspaces of its name, as `register` registers them.
    struct Brings {
        name: &'static str,
        register: fn(&str, &mut Backends<dyn WorkspaceStorage>) -> Result<(), RegisteredTwice>,
    }

    impl Plugin for Brings {
        fn name(&self) -> &'static str {
            self.name
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let brought = Arc::new(Brings { name: self.name, register: self.register });
            builder.service(
                ServiceDecl::given(self.name)
                    .offers::<dyn BackendFactories<dyn WorkspaceStorage>>(brought, Reach::SERVICES),
            )
        }
    }

    impl BackendFactories<dyn WorkspaceStorage> for Brings {
        fn register(
            &self,
            origin: &str,
            backends: &mut Backends<dyn WorkspaceStorage>,
        ) -> Result<(), RegisteredTwice> {
            (self.register)(origin, backends)
        }
    }

    /// Registers the storage `elsewhere`, made only if it is given the policies and the secrets.
    fn elsewhere(
        origin: &str,
        backends: &mut Backends<dyn WorkspaceStorage>,
    ) -> Result<(), RegisteredTwice> {
        backends.register(origin, "elsewhere", |_, _: NoParams, services| {
            let given = services.get::<dyn AccessPolicy>().is_some()
                && services.get::<dyn ConfidentialityPolicy>().is_some()
                && services.get::<SecretManager>().is_some();
            if !given {
                return Err(FactoryError::InvalidParams("not given".to_string()));
            }
            Ok(Arc::new(Elsewhere))
        })
    }

    /// A storage whose places are made and removed nowhere.
    #[derive(Debug)]
    struct Elsewhere;

    #[async_trait]
    impl WorkspaceStorage for Elsewhere {
        async fn create(&self, _: WorkspaceId) -> StorageResult<()> {
            Ok(())
        }

        async fn remove(&self, _: WorkspaceId) -> StorageResult<()> {
            Ok(())
        }

        async fn files_for(&self, _: WorkspaceId) -> StorageResult<Arc<dyn WorkspaceFiles>> {
            unreachable!("no test reaches the files")
        }

        async fn shell_for(
            &self,
            _: WorkspaceId,
            _: &str,
        ) -> StorageResult<Option<Arc<dyn Shell>>> {
            Ok(None)
        }

        fn has_shell(&self) -> bool {
            false
        }

        fn processes(&self) -> Vec<ProcessKey> {
            Vec::new()
        }

        async fn end_process(&self, _: &ProcessKey) -> StorageResult<()> {
            Ok(())
        }

        fn destination(&self) -> Option<&Classification> {
            None
        }
    }

    /// The microkernel of the service, with the storages `storages` names, each of its name and the
    /// backend of its type and parameters, beside the platform, the probe and `brought`, with what
    /// the probe was handed; or why it could not be made.
    async fn wired(
        storages: &[(&str, &str, Value)],
        brought: Vec<Brings>,
        probe: &Probe,
    ) -> Result<Microkernel, String> {
        let storages = storages.iter().map(|(name, kind, params)| {
            (name.to_string(), BackendConfig::new(kind, params.clone()))
        });
        let workspaces = WorkspacesConfig { storage: storages.collect() };
        let config = AppConfig::default();
        let probe = Probe { asked: Arc::clone(&probe.asked), handed: Arc::clone(&probe.handed) };
        let mut platform: Vec<Arc<dyn Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::over(Policies::permitting_all(), Binding::default())),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(StorePlugin::new(config.persistence.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(WorkspacesPlugin::new(workspaces)),
            Arc::new(probe),
        ];
        platform.extend(brought.into_iter().map(|brings| Arc::new(brings) as Arc<dyn Plugin>));
        let wired = MicrokernelBuilder::new().with_platform(platform).build();
        let wired = wired.map_err(|e| told(&e))?;
        wired.open().await.map_err(|e| told(&e))
    }

    /// `error` and its causes, one after the other.
    fn told(error: &dyn Error) -> String {
        let mut told = error.to_string();
        let mut cause = error.source();
        while let Some(error) = cause {
            told = format!("{told}: {error}");
            cause = error.source();
        }
        told
    }

    /// The storages the configuration names are made of the workspaces' own backends and of those
    /// a plugin brings, which are given the policies and the secrets; the manager makes its
    /// workspaces in them, by a lifecycle that asks the holders of scopes the service binds.
    #[tokio::test]
    async fn the_manager_makes_workspaces_in_the_storages_configured_where_the_holders_hold() {
        let dir = tempfile::tempdir().unwrap();
        let probe = Probe::default();
        let storages = [
            ("main", "local", json!({ "root": dir.path() })),
            ("remote", "elsewhere", json!(null)),
        ];
        let brought = vec![Brings { name: "remote", register: elsewhere }];
        let _microkernel = wired(&storages, brought, &probe).await.unwrap();
        let Handed { manager, storages } = probe.handed.get().expect("what the probe was handed");
        let names: Vec<_> = storages.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["main", "remote"], "the local one and the one brought");
        let kinds: Vec<_> = manager.storages().collect();
        assert_eq!(kinds, [("main", false), ("remote", false)], "the manager's");

        let user = UserId::new();
        let owner = SecurityContext::new(ActorId::User(user));
        let own = Scope::UserScope { user_id: user };
        let made = manager.create(&owner, WorkspaceSpec::new("docs", own.clone(), "main")).await;
        assert!(made.is_ok(), "in the storage configured, where its scope is held: {made:?}");
        let in_a_session = Scope::SessionScope { session_id: SessionId::new() };
        let spec = WorkspaceSpec::new("docs", in_a_session.clone(), "main");
        let refused = manager.create(&owner, spec).await;
        assert!(refused.is_err(), "not where no holder holds its scope: {refused:?}");
        let asked = probe.asked.lock().unwrap().clone();
        let before_and_once_written = [own.clone(), own, in_a_session];
        assert_eq!(asked, before_and_once_written, "asked of the holders, the refused one before");
    }

    /// A storage that cannot be made is refused, naming it and why.
    #[tokio::test]
    async fn a_storage_that_cannot_be_made_is_refused_naming_it() {
        for (kind, params, names) in [
            (
                "nfs",
                json!(null),
                ["the storage of workspaces 'dev' (nfs)", "known are: directory, local"],
            ),
            ("local", json!({ "root": "x", "max_run_secs": 0 }), ["'dev'", "max_run_secs"]),
        ] {
            let refused = wired(&[("dev", kind, params)], Vec::new(), &Probe::default()).await;
            let message = refused.map(drop).expect_err(kind);
            assert!(names.iter().all(|name| message.contains(name)), "{kind} gave: {message}");
        }
    }

    /// A plugin that brings a backend of a type the workspaces bring themselves is refused, naming
    /// both.
    #[tokio::test]
    async fn a_backend_of_a_type_of_the_workspaces_own_is_refused() {
        let twice = Brings { name: "twice", register: register_backends };
        let refused = wired(&[], vec![twice], &Probe::default()).await.map(drop);
        let refused = refused.expect_err("the workspaces' own");
        assert!(
            refused.contains("is registered by the workspaces and again by the plugin twice"),
            "{refused}"
        );
    }
}
