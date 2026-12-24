//! How the users are joined to a program: as the service `users` of the microkernel, over the
//! backends the plugins bring.

use crate::{accept_any, file, UserBackend, UserManager};
use caelumora_domain::config::UsersConfig;
use caelumora_domain::user::{User, UserProfile};
use caelumora_events::bus::EventBus;
use caelumora_factory::type_map::TypeMap;
use caelumora_factory::{BackendFactories, Backends, RegisteredTwice};
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_secrets::SecretManager;
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The name of the service of the users.
const USERS: &str = "users";

/// The service `users`: the manager of the users the chain of backends the configuration names
/// answers, over the backends the plugins bring beside its own, `file` and `accept_any`.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `users` | `Persistence`, `EventBus`, `Policies`, `SecretManager` | `UserManager` |
///
/// A backend of the users may ask for the policies, the secrets and the store of the users.
#[derive(Debug)]
pub struct UsersPlugin {
    config: UsersConfig,
}

impl UsersPlugin {
    /// The users the chain of backends `config` names answers.
    pub fn new(config: UsersConfig) -> Self {
        Self { config }
    }
}

impl Plugin for UsersPlugin {
    fn name(&self) -> &'static str {
        "users"
    }

    /// Registers the service `users`, which collects the backends of the users the plugins bring.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let config = self.config.clone();
        let service = ServiceDecl::new(USERS, move |wiring| {
            Ok(Provided::new().with(Arc::new(configured(wiring, &config)?)))
        });
        builder.service(
            service
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<SecretManager>()
                .collects::<dyn BackendFactories<dyn UserBackend>>()
                .provides::<UserManager>(Reach::SERVICES),
        )
    }
}

/// The manager of the users the chain `config` names answers, over the backends the plugins of
/// `wiring` bring and the file and the acceptance of anyone, kept in the stores the wiring hands
/// and announced on its event bus, each backend given the policies, the secrets and the store of
/// the users.
///
/// # Errors
/// As `Wiring::get` and `Wiring::collected`; if a type of backend is brought twice, a store of the
/// users cannot be opened, or a backend cannot be made.
fn configured(wiring: &Wiring<'_>, config: &UsersConfig) -> Result<UserManager, WiringError> {
    let plugins = wiring.collected::<dyn BackendFactories<dyn UserBackend>>()?;
    let mut backends = Backends::new();
    register_backends("the users", &mut backends)
        .and_then(|()| backends.collect(&plugins))
        .map_err(|e| wiring.failed(e))?;
    let persistence = wiring.get::<Persistence>()?;
    let users = persistence.entity_store::<User>().map_err(|e| wiring.failed(e))?;
    let profiles = persistence.entity_store::<UserProfile>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let services = TypeMap::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()))
        .with(wiring.get::<SecretManager>()?)
        .with(Arc::clone(&users));
    let chain = backends.make_chain("user backend", &config.backends, &services);
    let chain = chain.map_err(|e| wiring.failed(e))?;
    let events = wiring.get::<EventBus>()?;
    Ok(UserManager::new(chain, users, profiles, events, &policies))
}

/// Registers the users' own backends with `backends`, `file` and `accept_any`, as `origin`.
fn register_backends(
    origin: &str,
    backends: &mut Backends<dyn UserBackend>,
) -> Result<(), RegisteredTwice> {
    file::register_backend(origin, backends)?;
    accept_any::register_backend(origin, backends)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AuthError, AuthResult, Credential};
    use async_trait::async_trait;
    use caelumora_domain::config::BackendConfig;
    use caelumora_domain::role::{RoleId, Roles};
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_factory::NoParams;
    use caelumora_microkernel::MicrokernelBuilder;
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_store::plugin::StorePlugin;
    use caelumora_store::EntityStores;
    use serde_json::{json, Value};
    use std::error::Error;
    use std::fs;
    use std::sync::Mutex;

    /// The policies and the secrets the users use, and a service that uses the users, which keeps
    /// them in `used`.
    struct Platform {
        policies: Policies,
        used: Arc<Mutex<Option<Arc<UserManager>>>>,
    }

    impl Plugin for Platform {
        fn name(&self) -> &'static str {
            "platform"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let policies = Arc::new(self.policies.clone());
            let secrets = SecretManager::without_vaults(Arc::clone(policies.access_policy()));
            builder.service(ServiceDecl::given("policies").offers(policies, Reach::SERVICES))?;
            let secrets = ServiceDecl::given("secrets").offers(Arc::new(secrets), Reach::SERVICES);
            builder.service(secrets)?;
            let used = Arc::clone(&self.used);
            builder.service(
                ServiceDecl::new("user", move |wiring| {
                    *used.lock().unwrap() = Some(wiring.get::<UserManager>()?);
                    Ok(Provided::new())
                })
                .uses::<UserManager>(),
            )
        }
    }

    /// A plugin that brings the backend of the users of its name, as `Known`.
    struct Brings(&'static str);

    impl Plugin for Brings {
        fn name(&self) -> &'static str {
            self.0
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let service = ServiceDecl::given(self.0);
            builder.service(service.offers::<dyn BackendFactories<dyn UserBackend>>(
                Arc::new(Known(self.0)),
                Reach::SERVICES,
            ))
        }
    }

    /// Brings backends of the users of the name it holds, each knowing the one user of that name.
    struct Known(&'static str);

    impl BackendFactories<dyn UserBackend> for Known {
        fn register(
            &self,
            origin: &str,
            backends: &mut Backends<dyn UserBackend>,
        ) -> Result<(), RegisteredTwice> {
            let name = self.0;
            backends.register(origin, name, move |_, _: NoParams, _| {
                Ok(Arc::new(KnownUser(make_user(name))))
            })
        }
    }

    /// A backend that knows one user, whoever presents a credential for them.
    #[derive(Debug)]
    struct KnownUser(User);

    #[async_trait]
    impl UserBackend for KnownUser {
        async fn find_user(&self, username: &str) -> AuthResult<Option<User>> {
            Ok((self.0.username == username).then(|| self.0.clone()))
        }

        async fn get_user(&self, id: UserId) -> AuthResult<Option<User>> {
            Ok((self.0.id == id).then(|| self.0.clone()))
        }

        async fn authenticate(
            &self,
            username: &str,
            _credential: &Credential<'_>,
        ) -> AuthResult<Option<User>> {
            self.find_user(username).await
        }
    }

    /// The users `config` names provide beside the platform, the event bus, the stores in memory
    /// and the plugins that bring a backend of each of `brought`, or why they could not be made.
    async fn provided(
        config: UsersConfig,
        brought: &[&'static str],
    ) -> Result<Arc<UserManager>, String> {
        let used = Arc::new(Mutex::new(None));
        let policies = Policies::permitting_all();
        let platform = Platform { policies: policies.clone(), used: Arc::clone(&used) };
        let stores = StorePlugin::over(Persistence::in_memory(policies));
        let mut plugins: Vec<Arc<dyn Plugin>> =
            vec![Arc::new(platform), Arc::new(EventsPlugin), Arc::new(stores)];
        plugins.extend(brought.iter().map(|name| Arc::new(Brings(name)) as Arc<dyn Plugin>));
        plugins.push(Arc::new(UsersPlugin::new(config)));
        let wired = MicrokernelBuilder::new().with_platform(plugins).build();
        let wired = wired.map_err(|e| told(&e))?;
        wired.open().await.map_err(|e| told(&e))?;
        let users = used.lock().unwrap().take();
        Ok(users.expect("the users are used once the services are made"))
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

    /// The chain of the backends of `kinds` and their parameters, in their order.
    fn chain_of(kinds: &[(&str, Value)]) -> UsersConfig {
        let backends = kinds.iter().map(|(kind, params)| BackendConfig::new(kind, params.clone()));
        UsersConfig { backends: backends.collect() }
    }

    /// The chain the configuration names is made of the users' own backends and of those the
    /// plugins bring, and the manager the wiring hands answers by it.
    #[tokio::test]
    async fn the_chain_configured_is_made_of_the_backends_brought() {
        let config = chain_of(&[("alice", json!(null)), ("bob", json!(null))]);
        let users = provided(config, &["alice", "bob"]).await.unwrap();
        for name in ["alice", "bob"] {
            let user = users.authenticate(name, &Credential::Trusted).await;
            assert_eq!(user.unwrap().username, name, "known to the backend of {name}");
        }
        let nobody = users.authenticate("carol", &Credential::Trusted).await;
        assert!(matches!(nobody, Err(AuthError::InvalidCredentials)), "{nobody:?}");
        let own = provided(chain_of(&[("accept_any", json!(null))]), &[]).await.unwrap();
        assert!(!own.is_empty(), "the users' own backend");
    }

    /// A backend that cannot be made is refused naming it: a parameter its type does not take, a
    /// type nobody brings, which is told the types there are.
    #[tokio::test]
    async fn a_backend_that_cannot_be_made_is_refused_naming_it() {
        let config = chain_of(&[("accept_any", json!({ "default_roles": ["staff"] }))]);
        let refused = provided(config, &[]).await.expect_err("no role staff is configured");
        assert!(
            refused.starts_with(&format!("the service {USERS} failed: "))
                && refused.contains("the user backend 1 (accept_any)")
                && refused.contains("staff"),
            "{refused}"
        );
        let refused = provided(chain_of(&[("ldap", json!(null))]), &[]).await;
        let refused = refused.expect_err("nobody brings it");
        assert!(
            refused.contains("the user backend 1 (ldap)")
                && refused.contains("known are: accept_any, file"),
            "{refused}"
        );
    }

    /// A plugin that brings a backend of a type the users have of their own is refused, naming
    /// both.
    #[tokio::test]
    async fn a_backend_of_a_type_of_the_users_own_is_refused() {
        let refused = provided(chain_of(&[]), &["file"]).await.expect_err("the users' own");
        assert!(
            refused.contains("is registered by the users and again by the plugin file"),
            "{refused}"
        );
    }

    /// The stores of a test, and what the user backends are made with: the store of the users and
    /// the confidentiality policy that knows the role `hr`.
    fn made_with() -> (EntityStores, TypeMap, RoleId) {
        let stores =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap();
        let hr = RoleId::new();
        let roles = Roles::new([(hr, "hr".to_string(), vec![])]).unwrap();
        let confidentiality: Arc<dyn ConfidentialityPolicy> =
            Arc::new(ConfidentialityRules::default().with_roles(roles));
        let services = TypeMap::empty().with(Arc::clone(&stores.users)).with(confidentiality);
        (stores, services, hr)
    }

    /// The chain of the users' own backends that `configs` configure.
    fn chain(
        configs: &[BackendConfig],
        services: &TypeMap,
    ) -> anyhow::Result<Vec<Arc<dyn UserBackend>>> {
        let mut backends = Backends::new();
        register_backends("the users", &mut backends).unwrap();
        Ok(backends.make_chain("user backend", configs, services)?)
    }

    #[tokio::test]
    async fn the_users_of_a_file_log_in_with_the_roles_it_names() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("users.yaml");
        let alice = UserId::new();
        // The hash of "wonderland", made cheaply.
        let hash = "$argon2id$v=19$m=8,t=1,p=1$Y2FlbHVtb3JhLXRlc3RzIQ$O5O4BCrndw3DwlDMCkis9v7MtqH5yH38HhXnJ6aRr2M";
        fs::write(&file, format!("users:\n  - id: {alice}\n    username: alice\n    roles: [hr]\n    password_hash: \"{hash}\"\n")).unwrap();
        let (stores, services, hr) = made_with();
        let configs = [BackendConfig::new("file", json!({ "path": file }))];
        let backends = chain(&configs, &services).unwrap();
        let manager = UserManager::permitting(backends, &stores, Arc::new(()));
        let found = manager
            .authenticate("alice", &Credential::Password("wonderland"))
            .await
            .expect("her password");
        assert_eq!((found.id, found.roles), (alice, vec![hr]));

        let missing =
            [BackendConfig::new("file", json!({ "path": dir.path().join("nobody.yaml") }))];
        let refused = chain(&missing, &services).map(drop).unwrap_err().to_string();
        assert!(
            refused.contains("the user backend 1 (file)"),
            "a file that is not there is refused at startup: {refused}"
        );
    }

    #[tokio::test]
    async fn accept_any_gives_the_configured_roles_and_refuses_others() {
        let (stores, services, hr) = made_with();
        let configs = [BackendConfig::new("accept_any", json!({ "default_roles": ["hr"] }))];
        let backends = chain(&configs, &services).unwrap();
        let manager = UserManager::permitting(backends, &stores, Arc::new(()));
        let alice =
            manager.authenticate("alice", &Credential::Password("x")).await.expect("accepted");
        assert_eq!(alice.roles, [hr]);

        let unknown = [BackendConfig::new("accept_any", json!({ "default_roles": ["staff"] }))];
        let refused = chain(&unknown, &services).map(drop).unwrap_err().to_string();
        assert!(
            refused.contains("the user backend 1 (accept_any)") && refused.contains("staff"),
            "{refused}"
        );
    }
}
