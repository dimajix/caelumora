//! How the storages of content are joined to a program: as the service `content` of the
//! microkernel, over the backends the plugins bring.

use crate::{local, ContentStorage};
use caelumora_domain::config::ContentConfig;
use caelumora_factory::type_map::TypeMap;
use caelumora_factory::{BackendFactories, Backends, NamedBackends, RegisteredTwice};
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_secrets::SecretManager;
use caelumora_security::Policies;
use std::sync::Arc;

/// The name of the service of the content.
const CONTENT: &str = "content";

/// The service `content`: the storages of content the configuration names, by their names, over
/// the backends the plugins bring beside its own, `local`.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `content` | `Policies`, `SecretManager` | `NamedBackends<dyn ContentStorage>` |
///
/// A backend of the content may ask for the policies and the secrets.
#[derive(Debug)]
pub struct ContentPlugin {
    config: ContentConfig,
}

impl ContentPlugin {
    /// The storages `config` names.
    pub fn new(config: ContentConfig) -> Self {
        Self { config }
    }
}

impl Plugin for ContentPlugin {
    fn name(&self) -> &'static str {
        CONTENT
    }

    /// Registers the service `content`, which collects the backends of content the plugins bring.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let config = self.config.clone();
        builder.service(
            ServiceDecl::new(CONTENT, move |wiring| {
                Ok(Provided::new().with(Arc::new(configured(wiring, &config)?)))
            })
            .uses::<Policies>()
            .uses::<SecretManager>()
            .collects::<dyn BackendFactories<dyn ContentStorage>>()
            .provides::<NamedBackends<dyn ContentStorage>>(Reach::SERVICES),
        )
    }
}

/// The storages of content `config` names, over the backends the plugins of `wiring` bring and
/// `local`, each backend given the policies and the secrets the wiring hands.
///
/// # Errors
/// As `Wiring::get` and `Wiring::collected`; if a type of backend is brought twice, or a storage
/// cannot be made.
fn configured(
    wiring: &Wiring<'_>,
    config: &ContentConfig,
) -> Result<NamedBackends<dyn ContentStorage>, WiringError> {
    let plugins = wiring.collected::<dyn BackendFactories<dyn ContentStorage>>()?;
    let mut backends = Backends::new();
    register_backends("the content", &mut backends)
        .and_then(|()| backends.collect(&plugins))
        .map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let services = TypeMap::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()))
        .with(wiring.get::<SecretManager>()?);
    let storages = backends.make_named("storage of content", &config.storage, &services);
    storages.map_err(|e| wiring.failed(e))
}

/// Registers the content's own backend with `backends`, `local`, as `origin`.
fn register_backends(
    origin: &str,
    backends: &mut Backends<dyn ContentStorage>,
) -> Result<(), RegisteredTwice> {
    local::register_backend(origin, backends)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalContentStorage;
    use caelumora_domain::config::BackendConfig;
    use caelumora_factory::{FactoryError, Params};
    use caelumora_microkernel::MicrokernelBuilder;
    use caelumora_security::confidentiality::ConfidentialityPolicy;
    use caelumora_security::AccessPolicy;
    use serde::Deserialize;
    use serde_json::{json, Value};
    use std::error::Error;
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// The storages of content, as the service provides them.
    type Storages = Arc<NamedBackends<dyn ContentStorage>>;

    /// The policies and the secrets the content uses, and a service that uses the storages, which
    /// keeps them in `used`.
    struct Platform {
        used: Arc<Mutex<Option<Storages>>>,
    }

    impl Plugin for Platform {
        fn name(&self) -> &'static str {
            "platform"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let policies = Policies::permitting_all();
            let secrets = SecretManager::without_vaults(Arc::clone(policies.access_policy()));
            let (policies, secrets) = (Arc::new(policies), Arc::new(secrets));
            builder.service(ServiceDecl::given("policies").offers(policies, Reach::SERVICES))?;
            builder.service(ServiceDecl::given("secrets").offers(secrets, Reach::SERVICES))?;
            let used = Arc::clone(&self.used);
            builder.service(
                ServiceDecl::new("user", move |wiring| {
                    *used.lock().unwrap() =
                        Some(wiring.get::<NamedBackends<dyn ContentStorage>>()?);
                    Ok(Provided::new())
                })
                .uses::<NamedBackends<dyn ContentStorage>>(),
            )
        }
    }

    /// A plugin that brings the backend of content of its name, as `Remote`.
    struct Brings(&'static str);

    impl Plugin for Brings {
        fn name(&self) -> &'static str {
            self.0
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            builder.service(
                ServiceDecl::given(self.0).offers::<dyn BackendFactories<dyn ContentStorage>>(
                    Arc::new(Remote(self.0)),
                    Reach::SERVICES,
                ),
            )
        }
    }

    /// Brings the storages of the name it holds, files under the root they are configured with,
    /// made only if they are given the policies and the secrets.
    struct Remote(&'static str);

    impl BackendFactories<dyn ContentStorage> for Remote {
        fn register(
            &self,
            origin: &str,
            backends: &mut Backends<dyn ContentStorage>,
        ) -> Result<(), RegisteredTwice> {
            backends.register(origin, self.0, |_, config: RemoteConfig, services| {
                let given = services.get::<dyn AccessPolicy>().is_some()
                    && services.get::<dyn ConfidentialityPolicy>().is_some()
                    && services.get::<SecretManager>().is_some();
                if !given {
                    return Err(FactoryError::InvalidParams("not given".to_string()));
                }
                Ok(Arc::new(LocalContentStorage::new(config.root, None)))
            })
        }
    }

    /// The parameters of a storage of `Remote`: where its files lie.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RemoteConfig {
        root: PathBuf,
    }

    impl Params for RemoteConfig {}

    /// The storages `storages` names, each of its name and the backend of its type and parameters,
    /// as the service provides them beside the platform and the plugins that bring a backend of
    /// each of `brought`; or why they could not be made.
    async fn provided(
        storages: &[(&str, &str, Value)],
        brought: &[&'static str],
    ) -> Result<Storages, String> {
        let storages = storages.iter().map(|(name, kind, params)| {
            (name.to_string(), BackendConfig::new(kind, params.clone()))
        });
        let content = ContentPlugin::new(ContentConfig { storage: storages.collect() });
        let used = Arc::new(Mutex::new(None));
        let mut plugins: Vec<Arc<dyn Plugin>> =
            vec![Arc::new(Platform { used: Arc::clone(&used) })];
        plugins.extend(brought.iter().map(|name| Arc::new(Brings(name)) as Arc<dyn Plugin>));
        plugins.push(Arc::new(content));
        let wired = MicrokernelBuilder::new().with_platform(plugins).build();
        let wired = wired.map_err(|e| told(&e))?;
        wired.open().await.map_err(|e| told(&e))?;
        let storages = used.lock().unwrap().take();
        Ok(storages.expect("the storages are used once the services are made"))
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

    /// The storages the configuration names are made of the content's own backend, `local`, and of
    /// those a plugin brings, which are given the policies and the secrets.
    #[tokio::test]
    async fn the_storages_configured_are_made_of_the_backends_brought() {
        let dir = tempfile::tempdir().unwrap();
        let storages = provided(
            &[
                ("kept", "local", json!({ "root": dir.path().join("kept") })),
                ("remote", "remote", json!({ "root": dir.path().join("remote") })),
            ],
            &["remote"],
        )
        .await
        .unwrap();
        let names: Vec<_> = storages.iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["kept", "remote"], "the local one and the one brought");
    }

    /// A storage that cannot be made is refused, naming it and why.
    #[tokio::test]
    async fn a_storage_that_cannot_be_made_is_refused_naming_it() {
        for (kind, params, names) in [
            ("s3", json!(null), ["the storage of content 'kept' (s3)", "known are: local"]),
            ("local", json!({}), ["the storage of content 'kept' (local)", "root"]),
        ] {
            let refused = provided(&[("kept", kind, params)], &[]).await.map(|_| ());
            let message = refused.expect_err(kind);
            assert!(names.iter().all(|name| message.contains(name)), "{kind} gave: {message}");
        }
    }

    /// A plugin that brings a backend of a type the content brings itself is refused, naming both.
    #[tokio::test]
    async fn a_backend_of_a_type_of_the_contents_own_is_refused() {
        let refused = provided(&[], &["local"]).await.map(|_| ());
        let refused = refused.expect_err("the content's own");
        assert!(
            refused.contains("is registered by the content and again by the plugin local"),
            "{refused}"
        );
    }
}
