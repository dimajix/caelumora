//! How the secrets are joined to a program: as the service `secrets` of the microkernel, over the
//! backends the plugins bring.

use crate::{env, file, SecretBackend, SecretManager, Vault};
use caelumora_domain::config::SecretsConfig;
use caelumora_factory::type_map::TypeMap;
use caelumora_factory::{BackendError, BackendFactories, Backends, RegisteredTwice};
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::Policies;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The name of the service of the secrets.
const SECRETS: &str = "secrets";

/// The service `secrets`: the vaults the configuration names, over the backends the plugins bring,
/// each use of a vault asked of the access policy.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `secrets` | `Policies` | `SecretManager` |
///
/// Its own backends are `env` and `file`; a backend of the secrets may ask for the policies.
#[derive(Debug)]
pub struct SecretsPlugin {
    vaults: Vaults,
}

/// What the vaults of a `SecretsPlugin` are.
#[derive(Debug)]
enum Vaults {
    /// Made over the backends this configuration names.
    Configured(SecretsConfig),
    /// Given, by a test, with the manager that reads them.
    #[cfg(any(test, feature = "test-support"))]
    Given(Arc<SecretManager>),
}

impl SecretsPlugin {
    /// The vaults `config` names.
    pub fn new(config: SecretsConfig) -> Self {
        Self { vaults: Vaults::Configured(config) }
    }
}

/// What tests give a program past its configuration.
#[cfg(any(test, feature = "test-support"))]
impl SecretsPlugin {
    /// The plugin of the secrets `secrets`, which leaves the backends the plugins bring unused.
    pub fn over(secrets: SecretManager) -> Self {
        Self { vaults: Vaults::Given(Arc::new(secrets)) }
    }
}

impl Plugin for SecretsPlugin {
    fn name(&self) -> &'static str {
        "secrets"
    }

    /// Registers the service `secrets`, which collects the backends of the secrets the plugins
    /// bring.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let service = match &self.vaults {
            #[cfg(any(test, feature = "test-support"))]
            Vaults::Given(secrets) => {
                ServiceDecl::given(SECRETS).offers(Arc::clone(secrets), Reach::SERVICES)
            }
            Vaults::Configured(config) => {
                let config = config.clone();
                ServiceDecl::new(SECRETS, move |wiring| {
                    Ok(Provided::new().with(Arc::new(configured(wiring, &config)?)))
                })
                .uses::<Policies>()
                .provides::<SecretManager>(Reach::SERVICES)
            }
        };
        // Given secrets, too, collect the backends the plugins bring, which they leave unused.
        builder.service(service.collects::<dyn BackendFactories<dyn SecretBackend>>())
    }
}

/// The secrets of the vaults `config` names, over the backends the plugins of `wiring` bring and
/// the environment and the files, each use asked of the access policy the wiring hands, each
/// backend given the policies.
///
/// # Errors
/// As `Wiring::get` and `Wiring::collected`; if a type of backend is brought twice, a vault cannot
/// be made, or the vaults cannot be used together.
fn configured(wiring: &Wiring<'_>, config: &SecretsConfig) -> Result<SecretManager, WiringError> {
    let plugins = wiring.collected::<dyn BackendFactories<dyn SecretBackend>>()?;
    let mut backends = Backends::new();
    register_backends("the secrets", &mut backends)
        .and_then(|()| backends.collect(&plugins))
        .map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let services = TypeMap::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()));
    let vaults: Result<BTreeMap<_, _>, BackendError> = config
        .vaults
        .iter()
        .map(|(name, vault)| {
            let what = format!("vault of secrets '{name}'");
            let backend = backends.make_one(&what, name.as_str(), &vault.backend, &services)?;
            Ok((name.clone(), Vault::new(backend, vault)))
        })
        .collect();
    let vaults = vaults.map_err(|e| wiring.failed(e))?;
    SecretManager::new(vaults, Arc::clone(policies.access_policy())).map_err(|e| wiring.failed(e))
}

/// Registers the backends of the secrets `file` and `env` with `backends`, as `origin`.
fn register_backends(
    origin: &str,
    backends: &mut Backends<dyn SecretBackend>,
) -> Result<(), RegisteredTwice> {
    file::register_backend(origin, backends)?;
    env::register_backend(origin, backends)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::config::{BackendConfig, VaultConfig};
    use caelumora_domain::secret::{SecretError, SecretResult};
    use caelumora_domain::security::testing::user;
    use caelumora_domain::value::identifier::Identifier;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_factory::Params;
    use caelumora_microkernel::MicrokernelBuilder;
    use caelumora_security::{OwnershipPolicy, SecurityContext};
    use serde::Deserialize;
    use serde_json::{json, Value};
    use std::env::{remove_var, set_var};
    use std::error::Error;
    use std::fs;
    use std::sync::Mutex;

    /// The policies the secrets use, and a service that uses the secrets, which keeps them in
    /// `used`.
    struct Platform {
        policies: Policies,
        used: Arc<Mutex<Option<Arc<SecretManager>>>>,
    }

    impl Plugin for Platform {
        fn name(&self) -> &'static str {
            "platform"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let policies = Arc::new(self.policies.clone());
            builder.service(ServiceDecl::given("policies").offers(policies, Reach::SERVICES))?;
            let used = Arc::clone(&self.used);
            builder.service(
                ServiceDecl::new("user", move |wiring| {
                    *used.lock().unwrap() = Some(wiring.get::<SecretManager>()?);
                    Ok(Provided::new())
                })
                .uses::<SecretManager>(),
            )
        }
    }

    /// A plugin that brings the backend of the secrets of its name, as `Remote`.
    struct Brings(&'static str);

    impl Plugin for Brings {
        fn name(&self) -> &'static str {
            self.0
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            builder.service(
                ServiceDecl::given(self.0).offers::<dyn BackendFactories<dyn SecretBackend>>(
                    Arc::new(Remote(self.0)),
                    Reach::SERVICES,
                ),
            )
        }
    }

    /// Brings vaults of secrets of the name it holds, each telling the one secret it is configured
    /// with.
    struct Remote(&'static str);

    impl BackendFactories<dyn SecretBackend> for Remote {
        fn register(
            &self,
            origin: &str,
            backends: &mut Backends<dyn SecretBackend>,
        ) -> Result<(), RegisteredTwice> {
            backends.register(origin, self.0, |_, config: RemoteConfig, _| {
                Ok(Arc::new(Told(config.secret)))
            })
        }
    }

    /// The parameters of a backend of `Remote`: the secret it tells.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RemoteConfig {
        secret: String,
    }

    impl Params for RemoteConfig {}

    /// A backend that tells the one secret it holds of every key.
    #[derive(Debug)]
    struct Told(String);

    #[async_trait::async_trait]
    impl SecretBackend for Told {
        async fn get_secret(&self, _key: &str) -> SecretResult<Option<String>> {
            Ok(Some(self.0.clone()))
        }
    }

    /// The secrets `secrets` provide beside the platform and the plugins that bring backends of the
    /// secrets `vault` and `remote`, asked of `policies`, or why they could not be made.
    async fn provided(
        secrets: SecretsPlugin,
        policies: &Policies,
    ) -> Result<Arc<SecretManager>, String> {
        provided_beside(secrets, policies, &["vault", "remote"]).await
    }

    /// The secrets `secrets` provide beside the platform and the plugins that bring a backend of
    /// each of `brought`, asked of `policies`, or why they could not be made.
    async fn provided_beside(
        secrets: SecretsPlugin,
        policies: &Policies,
        brought: &[&'static str],
    ) -> Result<Arc<SecretManager>, String> {
        let used = Arc::new(Mutex::new(None));
        let platform = Platform { policies: policies.clone(), used: Arc::clone(&used) };
        let brings = brought.iter().map(|name| Arc::new(Brings(name)) as Arc<dyn Plugin>);
        let mut plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(platform)];
        plugins.extend(brings);
        plugins.push(Arc::new(secrets));
        let wired = MicrokernelBuilder::new().with_platform(plugins).build();
        let wired = wired.map_err(|e| told(&e))?;
        wired.open().await.map_err(|e| told(&e))?;
        let secrets = used.lock().unwrap().take();
        Ok(secrets.expect("the secrets are used once the services are made"))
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

    /// The plugin of the vaults `vaults`, each of its name and the backend of its type and
    /// parameters.
    fn configured_as(vaults: &[(&str, &str, Value)]) -> SecretsPlugin {
        let vaults = vaults.iter().map(|(name, kind, params)| {
            let backend = BackendConfig::new(kind, params.clone());
            (Identifier::new(*name).unwrap(), VaultConfig::new(backend))
        });
        SecretsPlugin::new(SecretsConfig { vaults: vaults.collect() })
    }

    /// The secret `text` names, as the system reads it of `secrets`.
    async fn read(secrets: &SecretManager, text: &str) -> SecretResult<String> {
        let secret = SecretRef::new(text).unwrap();
        secrets.resolve(&SecurityContext::system(), &secret, None).await
    }

    /// The vaults the configuration names are made of the secrets' own backends, a file and the
    /// environment, and of those a plugin brings.
    #[tokio::test]
    async fn the_vaults_configured_are_made_of_the_backends_brought() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secrets.json");
        fs::write(&file, r#"{"CAELUMORA_TEST_BACKEND_FILE": "from-file"}"#).unwrap();
        set_var("CAELUMORA_TEST_BACKEND_ENV", "from-env");
        let plugin = configured_as(&[
            ("file", "file", json!({ "path": file })),
            ("env", "env", json!(null)),
            ("remote", "vault", json!({ "secret": "s3cr3t" })),
        ]);
        let secrets = provided(plugin, &Policies::permitting_all()).await.unwrap();
        let from_file = read(&secrets, "file/CAELUMORA_TEST_BACKEND_FILE").await;
        assert_eq!(from_file.unwrap(), "from-file", "of the file");
        let from_env = read(&secrets, "env/CAELUMORA_TEST_BACKEND_ENV").await;
        assert_eq!(from_env.unwrap(), "from-env", "of the environment");
        remove_var("CAELUMORA_TEST_BACKEND_ENV");
        let remote = read(&secrets, "remote/ANY").await;
        assert_eq!(remote.unwrap(), "s3cr3t", "made by the plugin's factory");
    }

    /// The use of a vault is asked of the access policy the wiring hands: a vault the
    /// configuration grants nobody is the system's alone.
    #[tokio::test]
    async fn the_secrets_are_asked_of_the_access_policy_handed() {
        set_var("CAELUMORA_TEST_BACKEND_POLICY", "the system's");
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let secrets = provided(configured_as(&[("env", "env", json!(null))]), &policies).await;
        let secrets = secrets.unwrap();
        let secret = SecretRef::new("env/CAELUMORA_TEST_BACKEND_POLICY").unwrap();
        let theirs = secrets.resolve(&SecurityContext::new(user()), &secret, None).await;
        assert!(matches!(theirs, Err(SecretError::PermissionDenied { .. })), "{theirs:?}");
        let system = read(&secrets, "env/CAELUMORA_TEST_BACKEND_POLICY").await;
        assert_eq!(system.unwrap(), "the system's", "the system's own");
        remove_var("CAELUMORA_TEST_BACKEND_POLICY");
    }

    /// A vault that cannot be made is refused naming it: a parameter its type does not take, a
    /// type nobody brings, which is told the types there are; and vaults that cannot be used
    /// together are refused as the service.
    #[tokio::test]
    async fn a_vault_that_cannot_be_made_is_refused_naming_it() {
        let policies = Policies::permitting_all();
        let refused =
            provided(configured_as(&[("env", "env", json!({ "prefix": "X" }))]), &policies);
        let refused = refused.await.expect_err("env takes no parameter");
        assert!(refused.contains("the vault of secrets 'env' (env)"), "named: {refused}");
        let refused = provided(configured_as(&[("ops", "nowhere", json!(null))]), &policies);
        let refused = refused.await.expect_err("nobody brings it");
        assert!(
            refused.contains("the vault of secrets 'ops' (nowhere)")
                && refused.contains("known are: env, file"),
            "{refused}"
        );
        let vaults = json!({ "vaults": { "local": { "type": "env", "fallback": "team" } } });
        let config: SecretsConfig = serde_json::from_value(vaults).unwrap();
        let refused = provided(SecretsPlugin::new(config), &policies).await;
        let refused = refused.expect_err("it falls back to a vault not configured");
        assert!(
            refused.starts_with(&format!("the service {SECRETS} failed: "))
                && refused.contains("falls back to 'team'"),
            "{refused}"
        );
    }

    /// A plugin that brings a backend of a type the secrets have of their own is refused, naming
    /// both.
    #[tokio::test]
    async fn a_backend_of_a_type_of_the_secrets_own_is_refused() {
        let policies = Policies::permitting_all();
        let refused = provided_beside(configured_as(&[]), &policies, &["env"]).await;
        let refused = refused.expect_err("the secrets' own");
        assert!(
            refused.contains("is registered by the secrets and again by the plugin env"),
            "{refused}"
        );
    }

    /// Given secrets are provided as they are, beside plugins that bring backends of the secrets,
    /// which they leave unused.
    #[tokio::test]
    async fn given_secrets_are_provided_beside_the_backends_brought() {
        let policies = Policies::permitting_all();
        let given = SecretManager::of_test_vaults(Arc::clone(policies.access_policy()));
        let secrets = provided(SecretsPlugin::over(given), &policies).await.unwrap();
        let unknown = read(&secrets, "test/KEY").await;
        assert!(matches!(unknown, Err(SecretError::NotFound(_))), "the vault test: {unknown:?}");
    }
}
