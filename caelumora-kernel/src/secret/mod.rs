//! The backends of the secrets: the kernel's `SecretBackend`s, the environment of the process
//! (`env`) and a file of secrets (`file`), and the vaults the configuration names over them
//! (`vaults`), which the `SecretManager` asks in the order configured.

pub mod env;
pub mod file;

use caelumora_api::component::Services;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::config::SecretsConfig;
use caelumora_domain::value::identifier::Identifier;
use caelumora_factory::BackendError;
use caelumora_factory::Backends;
use caelumora_security::secret::SecretBackend;
use caelumora_security::secret::Vault;
use std::collections::BTreeMap;

/// Registers the secret backends the kernel brings with `backends`: `file` and `env`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register_backends(
    origin: &str,
    backends: &mut Backends<dyn SecretBackend>,
) -> Result<(), RegisteredTwice> {
    file::register_backend(origin, backends)?;
    env::register_backend(origin, backends)?;
    Ok(())
}

/// The vaults of secrets `config` names, each over the backend of its type of `backends`, with
/// what the configuration gives it beside the backend.
///
/// # Errors
/// `BackendError` naming the first whose backend cannot be made.
pub(crate) fn vaults(
    backends: &Backends<dyn SecretBackend>,
    config: &SecretsConfig,
    services: &Services,
) -> Result<BTreeMap<Identifier, Vault>, BackendError> {
    config
        .vaults
        .iter()
        .map(|(name, vault)| {
            let what = format!("vault of secrets '{name}'");
            let backend = backends.make_one(&what, name.as_str(), &vault.backend, services)?;
            Ok((name.clone(), Vault::new(backend, vault)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::config::{BackendConfig, VaultConfig};
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_security::secret::SecretManager;
    use caelumora_security::{AllowAllPolicy, SecurityContext};
    use serde_json::json;
    use std::env;
    use std::fs;
    use std::sync::Arc;

    /// The vaults the kernel brings.
    fn own() -> Backends<dyn SecretBackend> {
        let mut backends = Backends::new();
        register_backends("the kernel", &mut backends).unwrap();
        backends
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
        let made = vaults(&own(), &config, &Services::empty()).unwrap();
        let secrets = SecretManager::new(made, Arc::new(AllowAllPolicy::new())).unwrap();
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
        let refused = vaults(&own(), &misspelt, &Services::empty());
        let message = refused.map(drop).unwrap_err().to_string();
        assert!(message.contains("the vault of secrets 'env' (env)"), "named: {message}");
    }
}
