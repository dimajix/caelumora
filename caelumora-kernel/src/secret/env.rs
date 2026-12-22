//! `EnvSecretBackend`: the secrets of the environment of the process.

use async_trait::async_trait;
use caelumora_api::component::NoParams;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::secret::SecretResult;
use caelumora_factory::Backends;
use caelumora_security::secret::SecretBackend;
use std::env;
use std::sync::Arc;

/// Resolves secrets from process environment variables.
#[derive(Debug, Default)]
pub struct EnvSecretBackend;

impl EnvSecretBackend {
    pub fn new() -> Self {
        Self
    }
}

/// Registers the secret backend `env` with `backends`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(super) fn register_backend(
    origin: &str,
    backends: &mut Backends<dyn SecretBackend>,
) -> Result<(), RegisteredTwice> {
    backends.register(origin, "env", |_, _: NoParams, _| Ok(Arc::new(EnvSecretBackend::new())))
}

#[async_trait]
impl SecretBackend for EnvSecretBackend {
    async fn get_secret(&self, key: &str) -> SecretResult<Option<String>> {
        Ok(env::var(key).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_existing_env_var() {
        env::set_var("CAELUMORA_TEST_SECRET_ENV", "hello");
        let backend = EnvSecretBackend::new();
        let value = backend.get_secret("CAELUMORA_TEST_SECRET_ENV").await.unwrap();
        assert_eq!(value, Some("hello".to_string()));
        env::remove_var("CAELUMORA_TEST_SECRET_ENV");
    }

    #[tokio::test]
    async fn returns_none_for_missing_var() {
        let backend = EnvSecretBackend::new();
        let value = backend.get_secret("CAELUMORA_TEST_SECRET_ENV_MISSING").await.unwrap();
        assert_eq!(value, None);
    }
}
