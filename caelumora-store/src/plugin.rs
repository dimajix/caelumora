//! How the stores are joined to a program: as the service `stores` of the microkernel, over the
//! backends the plugins bring.

use crate::memory::MemoryStore;
use crate::{Persistence, PersistenceBackend};
use async_trait::async_trait;
use caelumora_domain::config::{BackendConfig, PersistenceConfig};
use caelumora_factory::type_map::TypeMap;
use caelumora_factory::{BackendFactories, Backends, NoParams, RegisteredTwice};
use caelumora_microkernel::{
    Circle, Opens, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::secret::SecretManager;
use caelumora_security::Policies;
use std::error::Error;
use std::sync::Arc;

/// The service `stores`: the stores the configuration names, over the backends the plugins bring,
/// each store checked by the policies.
///
/// | Service | Uses | Provides | Opens |
/// |---|---|---|---|
/// | `stores` | `Policies`, `SecretManager` | `Persistence` | the backends of the stores |
///
/// Its own backend is `memory`; a backend of the stores may ask for the policies and the secrets.
#[derive(Debug)]
pub struct StorePlugin {
    stores: Stores,
}

/// What the stores of a `StorePlugin` are.
#[derive(Debug, Clone)]
enum Stores {
    /// Made over the backends this configuration names.
    Configured(PersistenceConfig),
    /// Given, by a test.
    #[cfg(any(test, feature = "test-support"))]
    Given(Persistence),
}

impl StorePlugin {
    /// The stores `config` describes.
    pub fn new(config: PersistenceConfig) -> Self {
        Self { stores: Stores::Configured(config) }
    }
}

/// What tests give a program past its configuration.
#[cfg(any(test, feature = "test-support"))]
impl StorePlugin {
    /// The plugin of the stores `persistence`, which leaves the backends the plugins bring unused.
    pub fn over(persistence: Persistence) -> Self {
        Self { stores: Stores::Given(persistence) }
    }
}

impl Plugin for StorePlugin {
    fn name(&self) -> &'static str {
        "stores"
    }

    /// Registers the service `stores`, which gathers the backends of the stores the plugins bring
    /// and opens its stores once every kind is known.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let services = Reach::of(Circle::Platform, &[Role::Service]);
        let service = match self.stores.clone() {
            #[cfg(any(test, feature = "test-support"))]
            Stores::Given(persistence) => {
                ServiceDecl::new("stores", move |_| Ok(opened(persistence.clone())))
            }
            Stores::Configured(config) => {
                ServiceDecl::new("stores", move |wiring| Ok(opened(configured(wiring, &config)?)))
                    .uses::<Policies>()
                    .uses::<SecretManager>()
            }
        };
        // Given stores, too, hold the backends the plugins bring, which they leave unused.
        let service = service.needs::<dyn BackendFactories<dyn PersistenceBackend>>();
        builder.service(service.provides::<Persistence>(services))
    }
}

/// The stores `config` names, over the backends the plugins of `wiring` bring and the memory,
/// checked by the policies the wiring hands, each backend given the policies and the secrets.
///
/// # Errors
/// As `Wiring::get` and `Wiring::all`; if a type of backend is brought twice, a backend cannot be
/// made, or that of the states keeps none.
fn configured(wiring: &Wiring<'_>, config: &PersistenceConfig) -> Result<Persistence, WiringError> {
    let plugins = wiring.all::<dyn BackendFactories<dyn PersistenceBackend>>()?;
    let mut backends = Backends::new();
    in_memory("the stores", &mut backends)
        .and_then(|()| backends.gather(&plugins))
        .map_err(|e| wiring.failed(e))?;
    let (policies, secrets) = (wiring.get::<Policies>()?, wiring.get::<SecretManager>()?);
    let services = TypeMap::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()))
        .with(secrets);
    let backend = |what: &str, name: &str, config: &BackendConfig| {
        backends.make_one(what, name, config, &services).map_err(|e| wiring.failed(e))
    };
    let states = backend("state store", "state_store", &config.state_store)?;
    let entities = backend("entity store", "entity_store", &config.entity_store)?;
    Persistence::new(entities, states, policies.as_ref().clone()).map_err(|e| wiring.failed(e))
}

/// What the service `stores` provides of `persistence`, which it opens.
fn opened(persistence: Persistence) -> Provided {
    let backing = Arc::new(Backing(persistence.clone()));
    Provided::new().with(Arc::new(persistence)).opens(backing)
}

/// Registers the backend of the stores `memory` with `backends`, as `origin`.
fn in_memory(
    origin: &str,
    backends: &mut Backends<dyn PersistenceBackend>,
) -> Result<(), RegisteredTwice> {
    backends.register(origin, "memory", |_, _: NoParams, _| Ok(Arc::new(MemoryStore::new())))
}

/// Opens the backends of the stores, which by then know every kind.
struct Backing(Persistence);

#[async_trait]
impl Opens for Backing {
    async fn open(&self) -> Result<(), Box<dyn Error + Send + Sync>> {
        Ok(self.0.open().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::User;
    use caelumora_microkernel::MicrokernelBuilder;
    use caelumora_security::SecurityContext;
    use serde_json::{json, Value};
    use std::sync::Mutex;

    /// The services the stores use, `policies` and `secrets`; backends of the stores two plugins
    /// bring, `noting` and `noted`; and a service that uses the stores, which keeps them in `used`.
    struct Platform {
        policies: Policies,
        used: Arc<Mutex<Option<Persistence>>>,
    }

    impl Plugin for Platform {
        fn name(&self) -> &'static str {
            "platform"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let services = Reach::of(Circle::Platform, &[Role::Service]);
            let policies = self.policies.clone();
            let secrets =
                Arc::new(SecretManager::without_vaults(Arc::clone(policies.access_policy())));
            builder.service(
                ServiceDecl::new("policies", move |_| {
                    Ok(Provided::new().with(Arc::new(policies.clone())))
                })
                .provides::<Policies>(services),
            )?;
            builder.service(
                ServiceDecl::new(
                    "secrets",
                    move |_| Ok(Provided::new().with(Arc::clone(&secrets))),
                )
                .provides::<SecretManager>(services),
            )?;
            for name in ["noting", "noted"] {
                builder.service(
                    ServiceDecl::new(name, move |_| {
                        Ok(Provided::new().with::<dyn BackendFactories<dyn PersistenceBackend>>(
                            Arc::new(Noting(name)),
                        ))
                    })
                    .provides::<dyn BackendFactories<dyn PersistenceBackend>>(services),
                )?;
            }
            let used = Arc::clone(&self.used);
            builder.service(
                ServiceDecl::new("user", move |wiring| {
                    *used.lock().unwrap() = Some(wiring.get::<Persistence>()?.as_ref().clone());
                    Ok(Provided::new())
                })
                .uses::<Persistence>(),
            )
        }
    }

    /// Brings a backend of the name it holds, kept in memory.
    struct Noting(&'static str);

    impl BackendFactories<dyn PersistenceBackend> for Noting {
        fn register(
            &self,
            origin: &str,
            backends: &mut Backends<dyn PersistenceBackend>,
        ) -> Result<(), RegisteredTwice> {
            backends.register(origin, self.0, |_, _: NoParams, _| Ok(Arc::new(MemoryStore::new())))
        }
    }

    /// The stores `stores` provide beside the platform, checked by `policies`, or why they could
    /// not be made.
    async fn provided(stores: StorePlugin, policies: &Policies) -> Result<Persistence, String> {
        let used = Arc::new(Mutex::new(None));
        let platform = Platform { policies: policies.clone(), used: Arc::clone(&used) };
        let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(platform), Arc::new(stores)];
        let wired = MicrokernelBuilder::new().with_platform(plugins).build();
        let wired = wired.map_err(|e| told(&e))?;
        wired.open().await.map_err(|e| told(&e))?;
        let persistence = used.lock().unwrap().take();
        Ok(persistence.expect("the stores are used once the services are made"))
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

    /// The stores of `entity_store` and the memory for the states.
    fn configured_as(kind: &str, params: Value) -> StorePlugin {
        let entity_store = BackendConfig::new(kind, params);
        StorePlugin::new(PersistenceConfig { entity_store, ..PersistenceConfig::default() })
    }

    /// The stores the configuration names keep their data in memory unless a plugin brings another
    /// backend, and check by the policies the wiring hands.
    #[tokio::test]
    async fn the_stores_configured_are_made_of_the_backends_brought_checked_by_the_policies() {
        let policies = Policies::permitting_all();
        for kind in ["memory", "noting", "noted"] {
            let stores = provided(configured_as(kind, json!(null)), &policies).await.unwrap();
            assert!(
                Arc::ptr_eq(stores.policies().access_policy(), policies.access_policy()),
                "checked by the policies handed"
            );
            stores.entity_store::<User>().expect("any kind is kept");
        }
    }

    /// A store that cannot be made is refused naming it: a parameter its type does not take, a
    /// type nobody brings.
    #[tokio::test]
    async fn a_store_that_cannot_be_made_is_refused_naming_it() {
        let policies = Policies::permitting_all();
        let refused = provided(configured_as("memory", json!({ "path": "x" })), &policies).await;
        let refused = refused.expect_err("memory takes no parameter");
        assert!(
            refused.contains("the entity store (memory)") && refused.contains("path"),
            "{refused}"
        );
        let refused = provided(configured_as("json", json!({ "path": "x" })), &policies).await;
        let refused = refused.expect_err("nobody brings json");
        assert!(
            refused.contains("the entity store (json)") && refused.contains("known are: memory"),
            "without its plugin: {refused}"
        );
    }

    /// Given stores are provided as they are, beside plugins that bring backends of the stores,
    /// which they leave unused.
    #[tokio::test]
    async fn given_stores_are_provided_beside_the_backends_brought() {
        let policies = Policies::permitting_all();
        let given = Persistence::in_memory(policies.clone());
        let mut user = make_user("alice");
        let users = given.entity_store::<User>().unwrap();
        users.create(&SecurityContext::system(), &mut user).await.unwrap();
        let stores = provided(StorePlugin::over(given), &policies).await.unwrap();
        let system = SecurityContext::system();
        assert!(
            stores.entity_store::<User>().unwrap().get(&system, user.id).await.is_ok(),
            "the stores given"
        );
    }
}
