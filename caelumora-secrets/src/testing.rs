//! What the tests of other crates read secrets by: the managers of their vaults
//! (`SecretManager::of_test_vaults`) and the backend of no secrets behind them (`NoSecrets`).

use crate::{SecretBackend, SecretManager, Vault};
use async_trait::async_trait;
use caelumora_domain::config::{BackendConfig, VaultConfig};
use caelumora_domain::secret::SecretResult;
use caelumora_domain::security::{AclEntry, Grant, Subject};
use caelumora_domain::value::identifier::Identifier;
use caelumora_domain::value::origin::Origin;
use caelumora_security::AccessPolicy;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The managers the tests of other crates read secrets by, past its own API.
impl SecretManager {
    /// The vault a test keeps its secrets in, granted to everyone: a test names them `test/KEY`.
    const TEST_VAULT: &'static str = "test";

    /// The vault the kernel's tests keep from everybody but the system (`of_test_vaults`).
    const WITHHELD_VAULT: &'static str = "withheld";

    /// The vault of the kernel's tests whose secrets go to `BOUND_ORIGIN` alone (`of_test_vaults`).
    const BOUND_VAULT: &'static str = "bound";

    /// Where the secrets of `BOUND_VAULT` may be sent.
    const BOUND_ORIGIN: &'static str = "https://bound.example";

    /// A manager of no vaults, asking `access_policy`: every secret is unknown - for a test that
    /// reads none.
    pub fn without_vaults(access_policy: Arc<dyn AccessPolicy>) -> Self {
        Self { vaults: BTreeMap::new(), access_policy }
    }

    /// A manager of the one vault `test`, of `backend` and granted to everyone, asking
    /// `access_policy` - for a test of what resolves a secret, which names it `test/KEY`.
    pub fn of_test_vault(
        backend: Arc<dyn SecretBackend>,
        access_policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        let vaults = BTreeMap::from([Self::test_vault(Self::TEST_VAULT, backend, Self::granted())]);
        Self { vaults, access_policy }
    }

    /// A manager of the vaults the kernel's tests use secrets of, asking `access_policy`: `test`,
    /// granted to everyone, `withheld`, the system's alone, and `bound`, granted to everyone but
    /// sent to `https://bound.example` alone, none of which has a key - for a test of in whose
    /// name a secret is used, whether it may be, and where it may go.
    #[expect(clippy::expect_used, reason = "test code: the origin is a literal")]
    pub fn of_test_vaults(access_policy: Arc<dyn AccessPolicy>) -> Self {
        let origin = Origin::new(Self::BOUND_ORIGIN).expect("an origin");
        let bound = VaultConfig { origins: Some(vec![origin]), ..Self::granted() };
        let vaults = BTreeMap::from([
            Self::test_vault(Self::TEST_VAULT, Arc::new(NoSecrets), Self::granted()),
            Self::test_vault(Self::WITHHELD_VAULT, Arc::new(NoSecrets), Self::withheld()),
            Self::test_vault(Self::BOUND_VAULT, Arc::new(NoSecrets), bound),
        ]);
        Self { vaults, access_policy }
    }

    /// What configures a vault of the tests besides its backend: the system's alone, its secrets
    /// sent anywhere.
    fn withheld() -> VaultConfig {
        VaultConfig::new(BackendConfig { kind: "test".to_string(), params: Default::default() })
    }

    /// What configures a vault of the tests granted to everyone.
    fn granted() -> VaultConfig {
        let everyone = AclEntry { subject: Subject::Everyone, grant: Grant::Read };
        VaultConfig { acl: vec![everyone], ..Self::withheld() }
    }

    /// The vault `name` of `backend`, configured as `config`.
    #[expect(clippy::expect_used, reason = "test code: the names of the vaults are literals")]
    fn test_vault(
        name: &str,
        backend: Arc<dyn SecretBackend>,
        config: VaultConfig,
    ) -> (Identifier, Vault) {
        let name = Identifier::new(name).expect("the name of a vault of the tests");
        (name, Vault::new(backend, &config))
    }
}

/// A backend of no secrets, for the vaults of the kernel's tests (`SecretManager::of_test_vaults`).
#[derive(Debug)]
struct NoSecrets;

#[async_trait]
impl SecretBackend for NoSecrets {
    async fn get_secret(&self, _key: &str) -> SecretResult<Option<String>> {
        Ok(None)
    }
}
