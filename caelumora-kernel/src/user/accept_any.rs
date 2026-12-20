//! `AcceptAnyUserBackend`: a development stand-in that accepts every username with any
//! credential (issue 25), giving the users it names their roles.

use crate::backend::Backends;
use crate::user::{AuthError, AuthResult, Credential, UserBackend};
use async_trait::async_trait;
use caelumora_api::component::{service_of, ComponentError, Params};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::role::{RoleError, RoleId, Roles};
use caelumora_domain::scope::Scope;
use caelumora_domain::store::{StoreError, StoreResultExt};
use caelumora_domain::user::{User, UserId};
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;

/// **Development only.** Accepts every username with any credential.
///
/// A stand-in until a real backend exists (issue 25), so that login and sessions (issue 10) can be
/// built against the `UserBackend` trait. It must be enabled explicitly in the configuration and
/// is never part of a default chain; the kernel warns loudly when it is made.
///
/// Its source is the `EntityStore` itself and the configured roles: a name it finds there is that
/// user, any other a new one with a random id, which the `UserManager` stores (issue 306) - later
/// logins find it again. Ids are therefore as stable as the store — across restarts with
/// `JsonFileStore`, only for the lifetime of the process with `MemoryStore`. A name whose record
/// was deleted is free again: a login under it is a new user.
///
/// Find-or-create is not atomic: of two concurrent *first* logins under the
/// same name, the store lets one create the user and refuses the other its
/// name (issue 250), whose login then fails. Accepted for a development
/// stand-in.
#[derive(Debug)]
pub struct AcceptAnyUserBackend {
    store: Arc<dyn EntityStore<User>>,
    /// The roles of the users named (issue 142), by their ids (issue 23).
    roles: BTreeMap<String, Vec<RoleId>>,
    /// The roles of everybody else.
    default_roles: Vec<RoleId>,
}

/// The parameters of `accept_any` (issue 324): the roles of the users
/// named, and those of everybody else (issue 142), by the names of
/// configured roles.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AcceptAnyConfig {
    roles: BTreeMap<String, Vec<String>>,
    default_roles: Vec<String>,
}

impl Params for AcceptAnyConfig {}

impl AcceptAnyConfig {
    /// The backend it describes, keeping its users in `store`, with the roles it names resolved to
    /// their ids by the configured `roles` (issue 23).
    ///
    /// # Errors
    /// `RoleError::UnknownRole` for a role that is not configured - any,
    /// if no roles are.
    fn backend(
        &self,
        store: Arc<dyn EntityStore<User>>,
        roles: Option<&Roles>,
    ) -> Result<AcceptAnyUserBackend, RoleError> {
        let ids = |names: &[String]| match roles {
            Some(roles) => roles.ids_of(names),
            None => names
                .first()
                .map_or(Ok(Vec::new()), |name| Err(RoleError::UnknownRole(name.clone()))),
        };
        let assigned = self
            .roles
            .iter()
            .map(|(user, names)| Ok((user.clone(), ids(names)?)))
            .collect::<Result<_, RoleError>>()?;
        Ok(AcceptAnyUserBackend::with_roles(store, assigned, ids(&self.default_roles)?))
    }
}

/// Registers the user backend `accept_any` with `backends`, keeping its users in the store of the
/// users and naming the roles the policy of confidentiality configures - warned of loudly when it
/// is made.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(super) fn register_backend(backends: &mut Backends) -> Result<(), RegisteredTwice> {
    backends.register::<dyn UserBackend, _, _>(
        "accept_any",
        |_, config: AcceptAnyConfig, services| {
            let users = service_of::<dyn EntityStore<User>>(services)?;
            let roles = service_of::<dyn ConfidentialityPolicy>(services)?.roles();
            let backend = config
                .backend(Arc::clone(users), roles)
                .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
            tracing::warn!(
                "User backend 'accept_any' is enabled: ANY username and password will be \
                 accepted. Development only - never expose this server to a network."
            );
            Ok(Arc::new(backend))
        },
    )
}

impl AcceptAnyUserBackend {
    /// A backend that gives nobody a role.
    pub fn new(store: Arc<dyn EntityStore<User>>) -> Self {
        Self::with_roles(store, BTreeMap::new(), Vec::new())
    }

    /// A backend that gives the users named in `roles` theirs, and everybody else `default_roles`.
    pub fn with_roles(
        store: Arc<dyn EntityStore<User>>,
        roles: BTreeMap<String, Vec<RoleId>>,
        default_roles: Vec<RoleId>,
    ) -> Self {
        Self { store, roles, default_roles }
    }

    /// The roles of `username`, as configured - named as names are
    /// compared (issue 250).
    fn roles_of(&self, username: &Name) -> Vec<RoleId> {
        self.roles
            .iter()
            .find(|(configured, _)| *username == configured.as_str())
            .map_or_else(|| self.default_roles.clone(), |(_, roles)| roles.clone())
    }

    /// The backend keeps its own records: nobody's action, the system's.
    fn context() -> SecurityContext {
        SecurityContext::system()
    }

    /// `user` with the roles the configuration gives them: it decides, also
    /// for a user already stored.
    fn configured(&self, user: User) -> User {
        let roles = self.roles_of(&user.username);
        User { roles, ..user }
    }

    /// The user `result` found, `None` if there is none.
    fn found(result: Result<User, StoreError>) -> AuthResult<Option<User>> {
        result.optional().map_err(|e| AuthError::Backend(e.to_string()))
    }
}

#[async_trait]
impl UserBackend for AcceptAnyUserBackend {
    async fn find_user(&self, username: &str) -> AuthResult<Option<User>> {
        // A username is a name in the global scope (issue 250); one that
        // is no valid name is nobody's.
        let Ok(name) = ScopedName::new(username, Scope::GlobalScope) else { return Ok(None) };
        Self::found(self.store.find_by_name(&Self::context(), &name).await)
    }

    /// The user as stored, with the roles the configuration gives them now -
    /// what the `UserManager` compares with the record when a token is
    /// renewed.
    async fn get_user(&self, id: UserId) -> AuthResult<Option<User>> {
        Ok(Self::found(self.store.get(&Self::context(), id).await)?
            .map(|user| self.configured(user)))
    }

    /// Whoever `username` is, without any credential: the user stored under it, or a new one, with
    /// the roles the configuration gives them. Stored - or changed - by the `UserManager` (issue
    /// 306), not here.
    async fn authenticate(
        &self,
        username: &str,
        _credential: &Credential<'_>,
    ) -> AuthResult<Option<User>> {
        let Ok(username) = Name::new(username.trim()) else {
            return Err(AuthError::InvalidCredentials);
        };
        if let Some(user) = self.find_user(username.as_str()).await? {
            return Ok(Some(self.configured(user)));
        }
        let user = User::new(username);
        tracing::warn!(
            "AcceptAnyUserBackend accepted the new user '{}' ({}) without verifying any credential",
            user.username,
            user.id
        );
        Ok(Some(self.configured(user)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user::UserManager;
    use caelumora_domain::user::testing::make_user;
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};

    /// The backend in a chain of its own, whose manager keeps the records in `stores`.
    fn chain(stores: &EntityStores, backend: AcceptAnyUserBackend) -> UserManager {
        UserManager::permitting(vec![Arc::new(backend)], stores, Arc::new(()))
    }

    fn stores() -> EntityStores {
        EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap()
    }

    #[tokio::test]
    async fn accepts_any_password_and_keeps_the_id_stable() {
        let stores = stores();
        let users = chain(&stores, AcceptAnyUserBackend::new(Arc::clone(&stores.users)));

        let first =
            users.authenticate("alice", &Credential::Password("one")).await.expect("accepted");
        let second =
            users.authenticate("alice", &Credential::Password("two")).await.expect("accepted");
        let bob = users.authenticate("bob", &Credential::Password("")).await.expect("accepted");
        let trusted = users
            .authenticate("alice", &Credential::Trusted)
            .await
            .expect("accepted from a trusted frontend, the TUI");

        assert_eq!(first.id, second.id, "the same name must map to the same id");
        assert_eq!(first.id, trusted.id, "whatever the credential");
        assert_ne!(first.id, bob.id, "different names must map to different ids");
    }

    #[tokio::test]
    async fn writes_nothing_itself() {
        let stores = stores();
        let backend = AcceptAnyUserBackend::new(Arc::clone(&stores.users));
        let alice = backend
            .authenticate("alice", &Credential::Password("x"))
            .await
            .unwrap()
            .expect("accepted");
        assert!(
            backend.find_user("alice").await.unwrap().is_none(),
            "the manager stores her, not the backend"
        );
        assert!(backend.get_user(alice.id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn lookups_only_know_users_that_logged_in() {
        let stores = stores();
        let backend = AcceptAnyUserBackend::new(Arc::clone(&stores.users));
        assert!(backend.find_user("alice").await.unwrap().is_none());

        let alice = chain(&stores, AcceptAnyUserBackend::new(Arc::clone(&stores.users)))
            .authenticate("alice", &Credential::Password("x"))
            .await
            .expect("accepted");

        assert_eq!(backend.find_user("alice").await.unwrap().map(|u| u.id), Some(alice.id));
        assert_eq!(
            backend.get_user(alice.id).await.unwrap().map(|u| u.username),
            Some(Name::new("alice").unwrap())
        );
        assert!(backend.get_user(UserId::new()).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn gives_the_configured_roles_and_follows_a_change() {
        let stores = stores();
        let (hr, staff) = (RoleId::new(), RoleId::new());
        let roles = BTreeMap::from([("alice".to_string(), vec![hr])]);
        let users = chain(
            &stores,
            AcceptAnyUserBackend::with_roles(Arc::clone(&stores.users), roles, vec![staff]),
        );
        let alice = users.authenticate("alice", &Credential::Password("x")).await.unwrap();
        let bob = users.authenticate("bob", &Credential::Password("x")).await.unwrap();
        assert_eq!((alice.roles, bob.roles), (vec![hr], vec![staff]));
        let shouted = users.authenticate("ALICE", &Credential::Password("x")).await.unwrap();
        assert_eq!(
            (shouted.id, shouted.roles),
            (alice.id, vec![hr]),
            "a username is compared as a name"
        );

        let changed = chain(
            &stores,
            AcceptAnyUserBackend::with_roles(
                Arc::clone(&stores.users),
                BTreeMap::new(),
                Vec::new(),
            ),
        );
        let again = changed.get_user(alice.id).await.unwrap().unwrap();
        assert!(
            again.roles.is_empty(),
            "the configuration decides, also for a user already stored, on a renewal too"
        );
        assert_eq!(
            stores.users.get(&SecurityContext::system(), alice.id).await.unwrap().roles,
            Vec::<RoleId>::new(),
            "and it is stored"
        );
    }

    #[tokio::test]
    async fn rejects_an_empty_username() {
        let result = AcceptAnyUserBackend::new(stores().users)
            .authenticate("  ", &Credential::Password("x"))
            .await;
        assert!(matches!(result, Err(AuthError::InvalidCredentials)));
    }

    #[tokio::test]
    async fn finds_users_created_before_it_existed() {
        let stores = stores();
        let mut existing = User {
            email: "user@example.com".to_string(),
            roles: vec![RoleId::new()],
            ..make_user("user")
        };
        stores.users.create(&SecurityContext::default(), &mut existing).await.unwrap();

        let backend = AcceptAnyUserBackend::new(stores.users);
        let user = backend
            .authenticate("user", &Credential::Password("x"))
            .await
            .unwrap()
            .expect("accepted");

        assert_eq!(user.id, existing.id, "a user already in the store keeps its id");
    }

    #[tokio::test]
    async fn its_parameters_name_configured_roles_only() {
        let (hr, staff) = (RoleId::new(), RoleId::new());
        let roles =
            Roles::new([(hr, "hr".to_string(), vec![]), (staff, "staff".to_string(), vec![])])
                .unwrap();
        let config = AcceptAnyConfig {
            roles: [("alice".to_string(), vec!["hr".to_string()])].into(),
            default_roles: vec!["staff".to_string()],
        };
        let stores = stores();
        let backend = config.backend(Arc::clone(&stores.users), Some(&roles));
        let users = chain(&stores, backend.expect("configured roles"));
        assert_eq!(
            users.authenticate("alice", &Credential::Password("x")).await.unwrap().roles,
            [hr],
            "by their ids"
        );
        assert_eq!(
            users.authenticate("bob", &Credential::Password("x")).await.unwrap().roles,
            [staff]
        );

        let unknown =
            AcceptAnyConfig { default_roles: vec!["boss".to_string()], ..Default::default() };
        assert!(matches!(
            unknown.backend(Arc::clone(&stores.users), Some(&roles)),
            Err(RoleError::UnknownRole(role)) if role == "boss"
        ));
        assert!(
            matches!(
                config.backend(Arc::clone(&stores.users), None),
                Err(RoleError::UnknownRole(_))
            ),
            "roles given, but none configured"
        );
        assert!(
            AcceptAnyConfig::default().backend(stores.users, None).is_ok(),
            "none given, none needed"
        );
    }
}
