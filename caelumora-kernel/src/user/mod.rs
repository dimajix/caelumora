//! Users: the sources of their identities, the verification of their credentials, and their
//! controllers.
//!
//! A `UserBackend` is one source of users — a file, a database, a directory — and a `UserManager`
//! holds an ordered chain of them. As with the fallbacks of a vault of secrets, a backend that
//! fails does *not* fall through to the next one: for authentication, "the user file is broken"
//! must never turn into "ask someone else" or into "no such user".

pub mod accept_any;
mod controller;
mod file;
mod manager;

pub use controller::UserController;
pub use manager::UserManager;

use async_trait::async_trait;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::user::{User, UserId};
use caelumora_factory::Backends;
use std::fmt;
use std::fmt::Debug;

/// Registers the user backends the kernel brings with `backends`: `file` and `accept_any`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register_backends(
    origin: &str,
    backends: &mut Backends<dyn UserBackend>,
) -> Result<(), RegisteredTwice> {
    file::register_backend(origin, backends)?;
    accept_any::register_backend(origin, backends)?;
    Ok(())
}

/// A credential presented for authentication.
///
/// Borrowed, so that callers do not scatter copies of secret material, and with a `Debug` impl that
/// never prints it. More kinds (bearer tokens, API keys) are expected; a backend that cannot verify
/// a kind declines it.
#[non_exhaustive]
pub enum Credential<'a> {
    Password(&'a str),
    /// No secret: a frontend that runs in the kernel's own process - the TUI - vouches for whom it
    /// acts for. It holds the stores itself, so a secret would keep out nobody it does not already
    /// let in. Every backend takes it for the users it knows, also one that verifies a secret
    /// otherwise, so that the chain answers it for a user where it answers a password. It never
    /// reaches the REST server's login, which takes a password.
    Trusted,
}

impl Credential<'_> {
    /// A short name for the credential kind, for logs and errors.
    pub fn kind(&self) -> &'static str {
        match self {
            Credential::Password(_) => "password",
            Credential::Trusted => "trusted",
        }
    }
}

impl Debug for Credential<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Credential::{}(<redacted>)", self.kind())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// The credential was rejected, or no backend knows the user. The two are deliberately not
    /// distinguished towards the caller, so that a login form cannot be used to find out which
    /// usernames exist.
    #[error("invalid credentials")]
    InvalidCredentials,
    /// A backend could not answer, e.g. an unreadable or malformed user file or an unreachable
    /// directory. Authentication is denied, never passed on.
    #[error("user backend failed: {0}")]
    Backend(String),
}

pub type AuthResult<T> = Result<T, AuthError>;

/// A single source of users, consulted in order by a `UserManager`.
///
/// A backend says who a user is by its source - id, name, roles - and writes nothing: the
/// `UserManager` keeps the records (issue 306).
///
/// Looking a user up and verifying a credential are separate operations, and
/// verification never hands out the stored credential: a file backend compares
/// a hash, a directory verifies by binding as the user and has nothing to hand
/// out at all.
///
/// **Ids.** How a backend assigns `UserId`s is up to the backend — random and persisted, derived
/// from the username, or taken from the backend's own immutable key. The contract is only that it
/// returns the same id for the same user for as long as it knows that user, including across
/// restarts: the id ends up in ownership references throughout the stores.
///
/// For all three methods, `Ok(None)` means "not mine, ask the next backend"; an `Err` stops the
/// chain.
#[async_trait]
pub trait UserBackend: Debug + Send + Sync {
    /// Looks up a user by login name, without verifying anything.
    async fn find_user(&self, username: &str) -> AuthResult<Option<User>>;

    /// Looks up a user by id, e.g. to check that the subject of a session
    /// still exists and is enabled.
    async fn get_user(&self, id: UserId) -> AuthResult<Option<User>>;

    /// Verifies `credential` for `username` and returns the authenticated user. Returns `Ok(None)`
    /// if the user is unknown to this backend or it cannot verify this kind of credential, and
    /// `Err(AuthError::InvalidCredentials)` if the user is known here but the credential is wrong —
    /// which ends the chain, so that a second backend knowing the same name cannot be used to
    /// bypass the first. `Credential::Trusted` it takes for every user it knows.
    async fn authenticate(
        &self,
        username: &str,
        credential: &Credential<'_>,
    ) -> AuthResult<Option<User>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_api::component::Services;
    use caelumora_domain::config::BackendConfig;
    use caelumora_domain::role::{RoleId, Roles};
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};
    use serde_json::json;
    use std::fs;
    use std::sync::Arc;

    #[test]
    fn credential_debug_never_prints_the_secret() {
        let rendered = format!("{:?}", Credential::Password("hunter2"));
        assert!(!rendered.contains("hunter2"), "got {}", rendered);
    }

    /// The stores of a test, and what the user backends are made with: the store of the users and
    /// the confidentiality policy that knows the role `hr`.
    fn made_with() -> (EntityStores, Services, RoleId) {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let hr = RoleId::new();
        let roles = Roles::new([(hr, "hr".to_string(), vec![])]).unwrap();
        let confidentiality: Arc<dyn ConfidentialityPolicy> =
            Arc::new(ConfidentialityRules::default().with_roles(roles));
        let services = Services::empty().with(Arc::clone(&stores.users)).with(confidentiality);
        (stores, services, hr)
    }

    /// The chain of the user backends the kernel brings that `configs` configure.
    fn chain(
        configs: &[BackendConfig],
        services: &Services,
    ) -> anyhow::Result<Vec<Arc<dyn UserBackend>>> {
        let mut backends = Backends::new();
        register_backends("the kernel", &mut backends).unwrap();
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
