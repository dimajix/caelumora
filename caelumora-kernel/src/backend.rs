//! Backends (issue 324): what serves a service - a storage of workspaces (`dyn WorkspaceStorage`)
//! or of content (`dyn ContentStorage`, issue 282), a user backend (`dyn UserBackend`), a secret
//! backend (`dyn SecretBackend`), what the stores keep their data in (`dyn PersistenceBackend`,
//! issue 446) and what goes with it (`dyn SessionLocks`, `dyn StoreDirectories`, issue 657), and a
//! service of a plugin - the models of `caelumora-model` (issue 520) - named in
//! the configuration by its type (`BackendConfig`) and made by the factory registered under that
//! type for the service: the kernel's (`Backends::built_in`) or a plugin's (`Plugin::backends`). A
//! type is registered for a service once (issue 635): a second factory is refused, not put in place
//! of the first, so that no plugin replaces the kernel's `local` storage unnoticed.
//!
//! Built to look like the `ComponentRegistry` where the two do the same: a type is a name, its
//! parameters are read by `Params::read` - one it does not take refused, a type that takes none
//! reading `NoParams` -, and what a backend needs of the kernel it asks the services it is given
//! for. Unlike a component, a backend is made once for the process, from the configuration, before
//! any container exists - which is why it is none.
//!
//! Unlike a component's, a backend's factory is given its parameters read (`register`), so that
//! none can leave out the check. A component kind declares its parameters instead
//! (`ComponentKind::params`) and its factory reads them itself: that factory is given its whole
//! descriptor, and is registered waiting or not, so that one given its parameters read would double
//! the ways of registering a component kind (issue 515). A backend's is given nothing but its name
//! and its parameters, and there is one way to register it.

use crate::plugin::Plugin;
use crate::registration::{Origin, Registrations};
use crate::workspace::storage;
use crate::{content, secret, user};
use caelumora_api::component::Services;
use caelumora_api::component::{ComponentError, ComponentResult, NoParams, Params};
use caelumora_api::error::{RegisteredTwice, StorageGone};
use caelumora_domain::config::{BackendConfig, SecretsConfig};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::identifier::Identifier;
use caelumora_security::secret::Vault;
use caelumora_store::memory::MemoryStore;
use caelumora_store::PersistenceBackend;
use serde_json::Value;
use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

/// The backends a section of the configuration names, by their names - the storages of workspaces,
/// the storages of content, a plugin's models -, which what lies there, or what asks a model,
/// refers to its backend by. Shown by their names alone: a backend's parameters may name places of
/// the host.
pub struct NamedBackends<T: ?Sized>(BTreeMap<String, Arc<T>>);

/// Why no backend of a `NamedBackends` could be chosen (`chosen`), as the
/// end of a sentence about the parameter that names it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unchosen {
    #[error("names '{0}', which is not configured")]
    Unknown(String),
    #[error("has to name one where there are several")]
    Unnamed,
}

impl<T: ?Sized> NamedBackends<T> {
    /// The backend `name`, if one is configured.
    pub fn get(&self, name: &str) -> Option<&Arc<T>> {
        self.0.get(name)
    }

    /// The backend `name` that something kept names as where it lies.
    ///
    /// # Errors
    /// `StorageGone` if it is no longer configured.
    pub fn kept_in(&self, name: &str) -> Result<&Arc<T>, StorageGone> {
        self.0.get(name).ok_or_else(|| StorageGone(name.to_string()))
    }

    /// The one to use, with its name: `named`, which has to be one of them, or the one there is -
    /// `None` where none is configured.
    ///
    /// # Errors
    /// `Unknown` if `named` is none of them, `Unnamed` if nothing is named among several.
    pub fn chosen(&self, named: Option<&str>) -> Result<Option<(&str, &Arc<T>)>, Unchosen> {
        let chosen = match named {
            Some(name) => Some(
                self.0.get_key_value(name).ok_or_else(|| Unchosen::Unknown(name.to_string()))?,
            ),
            None if self.0.len() > 1 => return Err(Unchosen::Unnamed),
            None => self.0.iter().next(),
        };
        Ok(chosen.map(|(name, backend)| (name.as_str(), backend)))
    }

    /// Every backend, by its name.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Arc<T>)> {
        self.0.iter().map(|(name, backend)| (name.as_str(), backend))
    }
}

/// None configured.
impl<T: ?Sized> Default for NamedBackends<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<T: ?Sized> fmt::Debug for NamedBackends<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.0.keys()).finish()
    }
}

/// What makes a backend of `T`: given the name it is configured under - its
/// position in a chain -, its parameters and the services made before it.
type BackendFactory<T> =
    Box<dyn Fn(&str, &Value, &Services) -> ComponentResult<Arc<T>> + Send + Sync>;

/// The factories of the backends of one service, by type.
type Factories<T> = Registrations<String, BackendFactory<T>>;

/// The backends there are, by the service they serve and their type. Filled before anything is made
/// (`with_plugins`), and asked once, when the kernel is built, for the backends the configuration
/// names.
pub struct Backends {
    /// A `Factories<T>` for each service `T`, with its key for messages.
    factories: HashMap<TypeId, (TypeKey, Box<dyn Any + Send + Sync>)>,
    /// Who registers now (`with_plugins`).
    origin: Origin,
}

/// None registered, the kernel registering.
impl Default for Backends {
    fn default() -> Self {
        Self { factories: HashMap::new(), origin: Origin::Kernel }
    }
}

impl fmt::Debug for Backends {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut services: Vec<_> = self.factories.values().map(|(key, _)| key.name()).collect();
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
    /// stores in JSON files are a plugin's (`caelumora-store-json`, issue 446).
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

    /// Registers `factory` as what makes the backends of the type `kind` for the service `T`, from
    /// its parameters `C` (`Params`) - `NoParams` for one that takes none. The parameters are read
    /// and checked with `Params::read` before `factory` is called.
    ///
    /// # Errors
    /// `RegisteredTwice` if a factory of the type `kind` is registered for `T` already: the first
    /// is kept.
    pub fn register<T, C, F>(&mut self, kind: &str, factory: F) -> Result<(), RegisteredTwice>
    where
        T: ?Sized + 'static,
        C: Params + 'static,
        F: Fn(&str, C, &Services) -> ComponentResult<Arc<T>> + Send + Sync + 'static,
    {
        let factory: BackendFactory<T> =
            Box::new(move |name, params, services| factory(name, C::read(params)?, services));
        let (_, factories) = self.factories.entry(TypeId::of::<T>()).or_insert_with(|| {
            let factories: Factories<T> = Registrations::new(|kind| {
                format!("The backend '{kind}' of {}", TypeKey::of::<T>().name())
            });
            (TypeKey::of::<T>(), Box::new(factories))
        });
        match factories.downcast_mut::<Factories<T>>() {
            Some(factories) => factories.insert(kind.to_string(), factory, self.origin),
            None => Ok(()),
        }
    }

    /// The backends of `T` that `configs` names, by their names; `what`
    /// names one of them in messages - "storage of workspaces".
    ///
    /// # Errors
    /// `ComponentError::Backend` naming the first that cannot be made.
    pub fn make_named<T: ?Sized + 'static>(
        &self,
        what: &str,
        configs: &BTreeMap<String, BackendConfig>,
        services: &Services,
    ) -> ComponentResult<NamedBackends<T>> {
        configs
            .iter()
            .map(|(name, config)| {
                Ok((
                    name.clone(),
                    self.make(&format!("the {what} '{name}'"), name, config, services)?,
                ))
            })
            .collect::<ComponentResult<_>>()
            .map(NamedBackends)
    }

    /// The chain of backends of `T` that `configs` names, in its order; `what` names one of them in
    /// messages - "user backend".
    ///
    /// # Errors
    /// `ComponentError::Backend` naming the first that cannot be made.
    pub fn make_chain<T: ?Sized + 'static>(
        &self,
        what: &str,
        configs: &[BackendConfig],
        services: &Services,
    ) -> ComponentResult<Vec<Arc<T>>> {
        configs
            .iter()
            .enumerate()
            .map(|(at, config)| {
                let position = (at + 1).to_string();
                self.make(&format!("the {what} {position}"), &position, config, services)
            })
            .collect()
    }

    /// The vaults of secrets `config` names (issue 310), each over the backend of its type
    /// (`dyn SecretBackend`), with what the configuration gives it beside the backend.
    ///
    /// # Errors
    /// `ComponentError::Backend` naming the first whose backend cannot be made.
    pub fn make_vaults(
        &self,
        config: &SecretsConfig,
        services: &Services,
    ) -> ComponentResult<BTreeMap<Identifier, Vault>> {
        config
            .vaults
            .iter()
            .map(|(name, vault)| {
                let what = format!("the vault of secrets '{name}'");
                let backend = self.make(&what, name.as_str(), &vault.backend, services)?;
                Ok((name.clone(), Vault::new(backend, vault)))
            })
            .collect()
    }

    /// The one backend of `T` that `config` names, configured as `name`;
    /// `what` names it in messages - "entity store".
    ///
    /// # Errors
    /// `ComponentError::Backend` naming it if it cannot be made.
    pub fn make_one<T: ?Sized + 'static>(
        &self,
        what: &str,
        name: &str,
        config: &BackendConfig,
        services: &Services,
    ) -> ComponentResult<Arc<T>> {
        self.make(&format!("the {what}"), name, config, services)
    }

    /// The backend of `T` of the type `config` names, configured as `name`, if that type has one
    /// for `T`: what serves beside the backend of another service configured so - what holds the
    /// sessions and tells the directories beside the entity store (issue 657). `what` names it in
    /// messages - "session locks".
    ///
    /// # Errors
    /// `ComponentError::Backend` naming it if its type has one and it cannot be made.
    pub fn make_beside<T: ?Sized + 'static>(
        &self,
        what: &str,
        name: &str,
        config: &BackendConfig,
        services: &Services,
    ) -> ComponentResult<Option<Arc<T>>> {
        let known =
            self.factories::<T>().is_some_and(|factories| factories.get(&config.kind).is_some());
        if !known {
            return Ok(None);
        }
        self.make(&format!("the {what}"), name, config, services).map(Some)
    }

    /// The factories of the backends of `T`, if any is registered.
    fn factories<T: ?Sized + 'static>(&self) -> Option<&Factories<T>> {
        let (_, factories) = self.factories.get(&TypeId::of::<T>())?;
        factories.downcast_ref::<Factories<T>>()
    }

    /// The backend `config` names, configured as `name`, described as
    /// `backend` in messages.
    fn make<T: ?Sized + 'static>(
        &self,
        backend: &str,
        name: &str,
        config: &BackendConfig,
        services: &Services,
    ) -> ComponentResult<Arc<T>> {
        let factories = self.factories::<T>();
        let made = match factories.and_then(|factories| factories.get(&config.kind)) {
            Some(factory) => factory(name, &Value::Object(config.params.clone()), services),
            None => {
                let mut known: Vec<_> = factories
                    .into_iter()
                    .flat_map(|factories| factories.iter().map(|(kind, _, _)| kind.as_str()))
                    .collect();
                known.sort_unstable();
                Err(ComponentError::InvalidConfig(format!(
                    "no backend of this type is known; known are: {}",
                    known.join(", ")
                )))
            }
        };
        made.map_err(|cause| ComponentError::Backend {
            backend: backend.to_string(),
            kind: config.kind.clone(),
            cause: Box::new(cause),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelBuilder;
    use crate::user::{Credential, UserBackend, UserManager};
    use crate::workspace::storage::WorkspaceStorage;
    use caelumora_domain::config::VaultConfig;
    use caelumora_domain::role::{RoleId, Roles};
    use caelumora_domain::user::{User, UserId};
    use caelumora_domain::value::identifier::Identifier;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_security::secret::SecretManager;
    use caelumora_security::{AllowAllPolicy, Policies, SecurityContext};
    use caelumora_store::{EntityStores, Persistence};
    use serde::Deserialize;
    use serde_json::json;
    use std::env;
    use std::fs;

    /// A service of a plugin's, with a backend of its own.
    trait Greeter: Send + Sync {
        fn greet(&self) -> String;
    }

    struct Fixed(String);

    impl Greeter for Fixed {
        fn greet(&self) -> String {
            self.0.clone()
        }
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FixedConfig {
        greeting: String,
    }

    impl Params for FixedConfig {}

    fn greeters() -> Backends {
        let mut backends = Backends::new();
        backends
            .register::<dyn Greeter, _, _>("fixed", |name, config: FixedConfig, _| {
                Ok(Arc::new(Fixed(format!("{} from {name}", config.greeting))))
            })
            .expect("registered once");
        backends
    }

    #[test]
    fn a_backend_is_made_by_the_factory_of_its_type_from_its_parameters() {
        let configs =
            [("front".to_string(), BackendConfig::new("fixed", json!({ "greeting": "hello" })))]
                .into();
        let made =
            greeters().make_named::<dyn Greeter>("greeter", &configs, &Services::empty()).unwrap();
        assert_eq!(
            made.get("front").unwrap().greet(),
            "hello from front",
            "given its name and its parameters"
        );
        let chain = greeters()
            .make_chain::<dyn Greeter>(
                "greeter",
                &[BackendConfig::new("fixed", json!({ "greeting": "hi" }))],
                &Services::empty(),
            )
            .unwrap();
        assert_eq!(chain[0].greet(), "hi from 1", "in a chain, named by its position");
    }

    #[test]
    fn of_the_backends_by_name_the_one_named_is_chosen_or_the_one_there_is() {
        let named = |names: &[&str]| {
            let configs = names
                .iter()
                .map(|name| {
                    (name.to_string(), BackendConfig::new("fixed", json!({ "greeting": "hi" })))
                })
                .collect();
            greeters().make_named::<dyn Greeter>("greeter", &configs, &Services::empty()).unwrap()
        };
        let front = named(&["front"]);
        let (name, greeter) = front.chosen(None).unwrap().expect("the one there is");
        assert_eq!(
            (name, greeter.greet().as_str()),
            ("front", "hi from front"),
            "with the backend itself"
        );
        assert!(named(&[]).chosen(None).unwrap().is_none(), "none configured");
        let several = named(&["a", "b"]);
        assert_eq!(
            several.chosen(None).err(),
            Some(Unchosen::Unnamed),
            "which one, among several, must be said"
        );
        assert_eq!(several.chosen(Some("b")).unwrap().map(|(name, _)| name), Some("b"));
        assert_eq!(
            several.chosen(Some("c")).err(),
            Some(Unchosen::Unknown("c".to_string())),
            "not one that is not there"
        );
        assert_eq!(several.iter().map(|(name, _)| name).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(format!("{several:?}"), r#"["a", "b"]"#, "shown by their names alone");
    }

    /// Issue 635: a plugin that brings a backend of a type registered for its service already - by
    /// the kernel or a plugin before it - is refused, naming both, and the first kept; the same
    /// type for another service is another backend.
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
                    Ok(Arc::new(Fixed("hello".to_string())) as Arc<dyn Greeter>)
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
        Backends::with_plugins(&[&first]).expect("another service's type");

        let mut backends = Backends::new();
        let greeting = |greeting: &'static str| {
            move |_: &str, _: NoParams, _: &Services| {
                Ok(Arc::new(Fixed(greeting.to_string())) as Arc<dyn Greeter>)
            }
        };
        backends.register::<dyn Greeter, _, _>("local", greeting("hello")).unwrap();
        backends.register::<dyn Greeter, _, _>("local", greeting("again")).expect_err("taken");
        let config = BackendConfig::new("local", json!({}));
        let made =
            backends.make_one::<dyn Greeter>("greeter", "front", &config, &Services::empty());
        assert_eq!(made.unwrap().greet(), "hello", "the first kept");
    }

    #[test]
    fn an_unknown_type_or_wrong_parameters_are_refused_naming_the_backend() {
        let unknown = [("front".to_string(), BackendConfig::new("loud", json!({})))].into();
        let refused = greeters()
            .make_named::<dyn Greeter>("greeter", &unknown, &Services::empty())
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the greeter 'front' (loud)") && refused.contains("known are: fixed"),
            "{refused}"
        );
        let wrong = [BackendConfig::new("fixed", json!({ "greting": "hello" }))];
        let refused = greeters()
            .make_chain::<dyn Greeter>("greeter", &wrong, &Services::empty())
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("the greeter 1 (fixed)") && refused.contains("greting"),
            "{refused}"
        );
        let other_service = Backends::built_in()
            .unwrap()
            .make_chain::<dyn Greeter>(
                "greeter",
                &[BackendConfig::new("env", json!({}))],
                &Services::empty(),
            )
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            other_service.contains("no backend of this type is known"),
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
    async fn the_secrets_come_from_a_file_and_from_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secrets.json");
        fs::write(&file, r#"{"CAELUMORA_TEST_BACKEND_FILE": "from-file"}"#).unwrap();
        env::set_var("CAELUMORA_TEST_BACKEND_ENV", "from-env");
        let config = SecretsConfig {
            vaults: [
                ("file", BackendConfig::new("file", json!({ "path": file }))),
                ("env", BackendConfig::new("env", json!(null))),
            ]
            .into_iter()
            .map(|(name, backend)| (Identifier::new(name).unwrap(), VaultConfig::new(backend)))
            .collect(),
        };
        let vaults =
            Backends::built_in().unwrap().make_vaults(&config, &Services::empty()).unwrap();
        let secrets = SecretManager::new(vaults, Arc::new(AllowAllPolicy::new())).unwrap();
        let read = |text: &str| {
            let secret = SecretRef::new(text).unwrap();
            let secrets = &secrets;
            let context = SecurityContext::default();
            async move { secrets.resolve(&context, &secret, None).await.unwrap() }
        };
        assert_eq!(read("file/CAELUMORA_TEST_BACKEND_FILE").await, "from-file");
        assert_eq!(read("env/CAELUMORA_TEST_BACKEND_ENV").await, "from-env");
        env::remove_var("CAELUMORA_TEST_BACKEND_ENV");
        let env = VaultConfig::new(BackendConfig::new("env", json!({ "prefix": "X" })));
        let misspelt = SecretsConfig { vaults: [(Identifier::new("env").unwrap(), env)].into() };
        let refused = Backends::built_in().unwrap().make_vaults(&misspelt, &Services::empty());
        let message = refused.map(drop).unwrap_err().to_string();
        assert!(message.contains("the vault of secrets 'env' (env)"), "named: {message}");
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
