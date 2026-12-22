//! The backends of the kernel's services and of its plugins' services: a
//! `caelumora_factory::Backends` for each service, filled with the kernel's backends and those the
//! plugins bring (`Plugin::backends`) before anything is made, and asked once, when the kernel is
//! built, for the backends the configuration names. Who registers a backend is named in a
//! refusal: the kernel, or the plugin that brought it.
//!
//! A backend is no component: it is made once for the process, from the configuration, before any
//! container exists, and its factory is given nothing but its name, its parameters read and the
//! services it may ask for. A component kind declares its parameters instead
//! (`ComponentKind::params`) and its factory reads them itself, since it is given its whole
//! descriptor and is registered waiting or not.

pub use caelumora_factory::NamedBackends;

use crate::plugin::Plugin;
use crate::registration::Origin;
use crate::workspace::storage;
use crate::{content, secret, user};
use caelumora_api::component::{FactoryResult, NoParams, Params, Services};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::config::BackendConfig;
use caelumora_domain::type_map::TypeKey;
use caelumora_factory::BackendError;
use caelumora_store::memory::MemoryStore;
use caelumora_store::PersistenceBackend;
use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

/// The backends there are, by the service they serve and their type: the `Backends` of each
/// service. Filled before anything is made (`with_plugins`), and asked once, when the kernel is
/// built, for the backends the configuration names.
pub struct Backends {
    /// A `caelumora_factory::Backends<T>` for each service `T`, with its key for messages.
    services: HashMap<TypeId, (TypeKey, Box<dyn Any + Send + Sync>)>,
    /// Who registers now (`with_plugins`).
    origin: Origin,
}

/// None registered, the kernel registering.
impl Default for Backends {
    fn default() -> Self {
        Self { services: HashMap::new(), origin: Origin::Kernel }
    }
}

impl fmt::Debug for Backends {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut services: Vec<_> = self.services.values().map(|(key, _)| key.name()).collect();
        services.sort_unstable();
        f.debug_struct("Backends").field("services", &services).finish()
    }
}

impl Backends {
    pub fn new() -> Self {
        Self::default()
    }

    /// The kernel's backends: the stores in memory, the storages of workspaces and of content,
    /// the secrets of a file and of the environment, and the users of a file and `accept_any`. The
    /// stores in JSON files are a plugin's (`caelumora-store-json`).
    ///
    /// # Errors
    /// `RegisteredTwice` if two of the kernel's backends of one service have one type.
    pub fn built_in() -> Result<Self, RegisteredTwice> {
        let mut backends = Self::new();
        backends.register::<dyn PersistenceBackend, _, _>("memory", |_, _: NoParams, _| {
            Ok(Arc::new(MemoryStore::new()))
        })?;
        storage::register_backends(&mut backends)?;
        content::register_backends(&mut backends)?;
        secret::register_backends(&mut backends)?;
        user::register_backends(&mut backends)?;
        Ok(backends)
    }

    /// The kernel's backends and those `plugins` bring, each as the plugin's.
    ///
    /// # Errors
    /// `RegisteredTwice` if a plugin brings a backend of a type the kernel or a plugin before it
    /// registered for the same service.
    pub fn with_plugins(plugins: &[&dyn Plugin]) -> Result<Self, RegisteredTwice> {
        let mut backends = Self::built_in()?;
        for plugin in plugins {
            backends.origin = Origin::Plugin(plugin.name());
            plugin.backends(&mut backends)?;
        }
        backends.origin = Origin::Kernel;
        Ok(backends)
    }

    /// Registers `factory` for the type `kind` of the service `T`, as
    /// `caelumora_factory::Backends::register` does, as who registers now.
    ///
    /// # Errors
    /// `RegisteredTwice` if a factory of the type `kind` is registered for `T` already: the first
    /// is kept.
    pub fn register<T, C, F>(&mut self, kind: &str, factory: F) -> Result<(), RegisteredTwice>
    where
        T: ?Sized + 'static,
        C: Params + 'static,
        F: Fn(&str, C, &Services) -> FactoryResult<Arc<T>> + Send + Sync + 'static,
    {
        let origin = self.origin.to_string();
        let (_, service) = self.services.entry(TypeId::of::<T>()).or_insert_with(|| {
            let backends = caelumora_factory::Backends::<T>::new();
            (TypeKey::of::<T>(), Box::new(backends))
        });
        match service.downcast_mut::<caelumora_factory::Backends<T>>() {
            Some(backends) => backends.register(&origin, kind, factory),
            None => Ok(()),
        }
    }

    /// Whether a factory is registered for the type `kind` of the service `T`.
    pub fn knows<T: ?Sized + 'static>(&self, kind: &str) -> bool {
        self.of::<T, _>(|backends| backends.knows(kind))
    }

    /// The one backend of `T` that `config` names, as `caelumora_factory::Backends::make_one`.
    ///
    /// # Errors
    /// `BackendError` naming it if it cannot be made.
    pub fn make_one<T: ?Sized + 'static>(
        &self,
        what: &str,
        name: &str,
        config: &BackendConfig,
        services: &Services,
    ) -> Result<Arc<T>, BackendError> {
        self.of::<T, _>(|backends| backends.make_one(what, name, config, services))
    }

    /// The backends of `T` that `configs` names, by their names, as
    /// `caelumora_factory::Backends::make_named`.
    ///
    /// # Errors
    /// `BackendError` naming the first that cannot be made.
    pub fn make_named<T: ?Sized + 'static>(
        &self,
        what: &str,
        configs: &BTreeMap<String, BackendConfig>,
        services: &Services,
    ) -> Result<NamedBackends<T>, BackendError> {
        self.of::<T, _>(|backends| backends.make_named(what, configs, services))
    }

    /// The chain of backends of `T` that `configs` names, in its order, as
    /// `caelumora_factory::Backends::make_chain`.
    ///
    /// # Errors
    /// `BackendError` naming the first that cannot be made.
    pub fn make_chain<T: ?Sized + 'static>(
        &self,
        what: &str,
        configs: &[BackendConfig],
        services: &Services,
    ) -> Result<Vec<Arc<T>>, BackendError> {
        self.of::<T, _>(|backends| backends.make_chain(what, configs, services))
    }

    /// What `ask` answers of the backends of `T`, none if none is registered.
    fn of<T: ?Sized + 'static, R>(
        &self,
        ask: impl FnOnce(&caelumora_factory::Backends<T>) -> R,
    ) -> R {
        let registered = self
            .services
            .get(&TypeId::of::<T>())
            .and_then(|(_, service)| service.downcast_ref::<caelumora_factory::Backends<T>>());
        match registered {
            Some(backends) => ask(backends),
            None => ask(&caelumora_factory::Backends::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelBuilder;
    use crate::user::{Credential, UserBackend, UserManager};
    use crate::workspace::storage::WorkspaceStorage;
    use caelumora_domain::role::{RoleId, Roles};
    use caelumora_domain::user::{User, UserId};
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};
    use serde_json::json;
    use std::fs;

    /// A service of a plugin's, with a backend of its own.
    trait Greeter: Send + Sync {}

    struct Fixed;

    impl Greeter for Fixed {}

    /// A plugin that brings a backend of a type registered for its service already, by the kernel
    /// or a plugin before it, is refused, naming both; the same type for another service is
    /// another backend, and a type is a backend of the service it is registered for alone.
    #[test]
    fn a_backend_of_a_type_registered_already_is_refused() {
        /// Brings a storage of workspaces `local`, as the kernel does.
        struct Shadows;
        impl Plugin for Shadows {
            fn name(&self) -> &'static str {
                "twice"
            }
            fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
                backends.register::<dyn WorkspaceStorage, _, _>("local", |_, _: NoParams, _| {
                    unreachable!("never registered")
                })
            }
            fn register(&self, _: &mut KernelBuilder) -> anyhow::Result<()> {
                Ok(())
            }
        }
        /// Brings a greeter `local`.
        struct Greets(&'static str);
        impl Plugin for Greets {
            fn name(&self) -> &'static str {
                self.0
            }
            fn backends(&self, backends: &mut Backends) -> Result<(), RegisteredTwice> {
                backends.register::<dyn Greeter, _, _>("local", |_, _: NoParams, _| {
                    Ok(Arc::new(Fixed) as Arc<dyn Greeter>)
                })
            }
            fn register(&self, _: &mut KernelBuilder) -> anyhow::Result<()> {
                Ok(())
            }
        }
        let refused = Backends::with_plugins(&[&Shadows]).map(drop);
        assert_eq!(
            refused.expect_err("the kernel's").to_string(),
            "The backend 'local' of WorkspaceStorage is registered by the kernel and again by the \
             plugin twice"
        );
        let (first, second) = (Greets("first"), Greets("second"));
        let refused = Backends::with_plugins(&[&first, &second]).map(drop);
        assert_eq!(
            refused.expect_err("the first plugin's").to_string(),
            "The backend 'local' of Greeter is registered by the plugin first and again by the \
             plugin second"
        );
        let none = Backends::built_in()
            .unwrap()
            .make_one::<dyn Greeter>(
                "greeter",
                "front",
                &BackendConfig::new("local", json!({})),
                &Services::empty(),
            )
            .map(drop)
            .unwrap_err()
            .to_string();
        assert!(
            none.contains("no backend of this type is known"),
            "a service none brings a backend of: {none}"
        );
        let backends = Backends::with_plugins(&[&first]).expect("another service's type");
        assert!(backends.knows::<dyn Greeter>("local"), "the plugin's");
        let other_service = backends
            .make_chain::<dyn Greeter>(
                "greeter",
                &[BackendConfig::new("env", json!({}))],
                &Services::empty(),
            )
            .map(drop)
            .unwrap_err()
            .to_string();
        assert!(
            other_service.contains("no backend of this type is known; known are: local"),
            "the types of another service are not its: {other_service}"
        );
    }

    /// The stores keep their data in memory unless a plugin brings another
    /// backend (issue 446); a store that cannot be made is refused naming
    /// it.
    #[tokio::test]
    async fn the_stores_keep_their_data_in_memory() {
        let memory = BackendConfig::new("memory", json!(null));
        let kept = Backends::built_in()
            .unwrap()
            .make_one::<dyn PersistenceBackend>(
                "entity store",
                "entity_store",
                &memory,
                &Services::empty(),
            )
            .unwrap();
        let stores = Persistence::over(kept).expect("its states, too");
        stores.entity_store::<User>(&Policies::permitting_all()).expect("any kind is kept");

        let with_params = BackendConfig::new("memory", json!({ "path": "x" }));
        let refused = Backends::built_in()
            .unwrap()
            .make_one::<dyn PersistenceBackend>(
                "entity store",
                "entity_store",
                &with_params,
                &Services::empty(),
            )
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the entity store (memory)") && refused.contains("path"),
            "{refused}"
        );
        let unknown = BackendConfig::new("json", json!({ "path": "x" }));
        let refused = Backends::built_in()
            .unwrap()
            .make_one::<dyn PersistenceBackend>(
                "state store",
                "state_store",
                &unknown,
                &Services::empty(),
            )
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the state store (json)") && refused.contains("known are: memory"),
            "without its plugin: {refused}"
        );
    }

    #[tokio::test]
    async fn the_users_of_a_file_log_in_with_the_roles_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("users.yaml");
        let alice = UserId::new();
        // The hash of "wonderland", made cheaply.
        let hash = "$argon2id$v=19$m=8,t=1,p=1$Y2FlbHVtb3JhLXRlc3RzIQ$O5O4BCrndw3DwlDMCkis9v7MtqH5yH38HhXnJ6aRr2M";
        fs::write(&file, format!("users:\n  - id: {alice}\n    username: alice\n    roles: [hr]\n    password_hash: \"{hash}\"\n")).unwrap();
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let users = Arc::clone(&stores.users);
        let hr = RoleId::new();
        let roles = Roles::new([(hr, "hr".to_string(), vec![])]).unwrap();
        let confidentiality: Arc<dyn ConfidentialityPolicy> =
            Arc::new(ConfidentialityRules::default().with_roles(roles));
        let services = Services::empty().with(users).with(confidentiality);
        let configs = [BackendConfig::new("file", json!({ "path": file }))];
        let backends = Backends::built_in()
            .unwrap()
            .make_chain::<dyn UserBackend>("user backend", &configs, &services)
            .unwrap();
        let manager = UserManager::permitting(backends, &stores, Arc::new(()));
        let found = manager
            .authenticate("alice", &Credential::Password("wonderland"))
            .await
            .expect("her password");
        assert_eq!((found.id, found.roles), (alice, vec![hr]));

        let missing =
            [BackendConfig::new("file", json!({ "path": dir.path().join("nobody.yaml") }))];
        let refused = Backends::built_in()
            .unwrap()
            .make_chain::<dyn UserBackend>("user backend", &missing, &services)
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the user backend 1 (file)"),
            "a file that is not there is refused at startup: {refused}"
        );
    }

    #[tokio::test]
    async fn accept_any_gives_the_configured_roles_and_refuses_others() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let users = Arc::clone(&stores.users);
        let hr = RoleId::new();
        let roles = Roles::new([(hr, "hr".to_string(), vec![])]).unwrap();
        let confidentiality: Arc<dyn ConfidentialityPolicy> =
            Arc::new(ConfidentialityRules::default().with_roles(roles));
        let services = Services::empty().with(users).with(confidentiality);
        let configs = [BackendConfig::new("accept_any", json!({ "default_roles": ["hr"] }))];
        let backends = Backends::built_in()
            .unwrap()
            .make_chain::<dyn UserBackend>("user backend", &configs, &services)
            .unwrap();
        let manager = UserManager::permitting(backends, &stores, Arc::new(()));
        let alice =
            manager.authenticate("alice", &Credential::Password("x")).await.expect("accepted");
        assert_eq!(alice.roles, [hr]);

        let unknown = [BackendConfig::new("accept_any", json!({ "default_roles": ["staff"] }))];
        let refused = Backends::built_in()
            .unwrap()
            .make_chain::<dyn UserBackend>("user backend", &unknown, &services)
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the user backend 1 (accept_any)") && refused.contains("staff"),
            "{refused}"
        );
    }
}
