//! `UserManager`: the ordered chain of `UserBackend`s and the one writer of user records.
//!
//! It hands out the users' controllers, and tells of the users a membership names whether each
//! exists (`NamedUsers`).

use super::controller::UserLoader;
use super::{AuthError, AuthResult, Credential, UserBackend, UserController};
use async_trait::async_trait;
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_domain::user::{User, UserId, UserProfile, UserUpdateEvent};
use caelumora_entity::controller::SharedControllers;
use caelumora_entity::document::NamedUsers;
use caelumora_events::bus::EventBus;
use caelumora_security::{Policies, SecurityContext};
use caelumora_store::EntityStore;
use std::fmt::Debug;
use std::sync::Arc;

/// The users of this instance: who they are, by an ordered chain of `UserBackend`s, and the one
/// controller of each.
///
/// For each question of who a user is, the first backend that knows them answers it. Unlike
/// `SecretManager`, neither authenticating nor looking one up is gated through the `AccessPolicy`:
/// authentication is what produces the `SecurityContext` such a check would need. A controller is
/// handed out only to whom may read the user's profile (`controller`).
///
/// It is the one writer of user records (issue 306), which belong to the system (issue 94): what a
/// backend answers at a login or on a renewal is compared with the record stored, stored in the
/// system's name where it differs, and announced - a new user as created, a changed name as every
/// kind's rename (`EntityChange::Renamed`), changed roles as a `UserUpdateEvent` -, so that every
/// `UserController`, in every instance, holds them as they are. A user whose record was deleted is
/// shut out (issue 500).
#[derive(Debug)]
pub struct UserManager {
    backends: Vec<Arc<dyn UserBackend>>,
    store: Arc<dyn EntityStore<User>>,
    events: Arc<dyn EventPublisher>,
    controllers: SharedControllers<UserController>,
}

impl UserManager {
    /// The manager of the users `backends` answer, kept in `users` with their profiles in
    /// `profiles`.
    ///
    /// What changes is announced on `events`, which the controllers follow; each is handed out as
    /// `policies` let read its profile. They live in a registry of their own: a user is not
    /// deleted, so no lifecycle has them follow a deletion.
    pub fn new(
        backends: Vec<Arc<dyn UserBackend>>,
        users: Arc<dyn EntityStore<User>>,
        profiles: Arc<dyn EntityStore<UserProfile>>,
        events: Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        let subscriptions = events.subscriptions();
        let events: Arc<dyn EventPublisher> = events;
        let loader = UserLoader::new(Arc::clone(&users), profiles, Arc::clone(&events));
        let controllers = SharedControllers::new(Arc::default(), loader, policies, subscriptions);
        Self { backends, store: users, events, controllers }
    }

    /// The controller of user `id`, handed to `ctx` only if it may read their profile, which is the
    /// user themselves.
    ///
    /// It is the one this instance shares, loaded from the stores if none lives. The kernel reads
    /// of a user itself, as their name or their roles, in its own name. Whether the user exists is
    /// asked of the store at every hand-out: a controller lives on while anything holds it, also
    /// once its user was deleted, and a deletion of a user is announced to nobody.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user does not exist, deleted ones included, and equally if
    /// `ctx` may not read their profile; whatever else the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        id: UserId,
    ) -> StoreResult<Arc<UserController>> {
        if !self.exists(id).await? {
            return Err(StoreError::NotFound { entity: User::KIND.name(), id: id.to_string() });
        }
        self.controllers.controller(ctx, id).await
    }

    /// Whether the chain has no backends, i.e. nobody can authenticate.
    pub fn is_empty(&self) -> bool {
        self.backends.is_empty()
    }

    /// Authenticates `username` with `credential` against the chain.
    ///
    /// # Errors
    /// `AuthError::InvalidCredentials` if the credential is wrong, no backend knows the user or
    /// their record was deleted; `AuthError::Backend` if a backend or the store failed.
    pub async fn authenticate(
        &self,
        username: &str,
        credential: &Credential<'_>,
    ) -> AuthResult<User> {
        for backend in &self.backends {
            match backend.authenticate(username, credential).await {
                Ok(Some(user)) => {
                    return self.record(user).await?.ok_or_else(|| {
                        tracing::info!(
                            "Authentication of '{}' failed: the user was deleted",
                            username
                        );
                        AuthError::InvalidCredentials
                    });
                }
                Ok(None) => continue,
                Err(AuthError::InvalidCredentials) => {
                    tracing::info!(
                        "Authentication of '{}' failed: invalid {}",
                        username,
                        credential.kind()
                    );
                    return Err(AuthError::InvalidCredentials);
                }
                Err(e) => {
                    tracing::error!(
                        "User backend {:?} failed while authenticating '{}': {}",
                        backend,
                        username,
                        e
                    );
                    return Err(e);
                }
            }
        }
        tracing::info!("Authentication of '{}' failed: no backend knows the user", username);
        Err(AuthError::InvalidCredentials)
    }

    /// Looks up a user by id, as when a token is renewed, and keeps their record as the backend
    /// answers it - so that roles given or taken meanwhile take effect. `Ok(None)` if no backend
    /// knows it, or its record was deleted.
    ///
    /// # Errors
    /// `AuthError::Backend` if a backend or the store failed.
    pub async fn get_user(&self, id: UserId) -> AuthResult<Option<User>> {
        for backend in &self.backends {
            if let Some(user) = backend.get_user(id).await? {
                return self.record(user).await;
            }
        }
        Ok(None)
    }

    /// Keeps `found`, a user as a backend answers them, as their record: made if there is none,
    /// changed where it differs, and announced. Written or made meanwhile elsewhere, the record is
    /// read again and changed once more (issues 492, 500). Answers the record as it now stands,
    /// `None` if it was deleted: a deleted user is shut out, and their record left as it is.
    async fn record(&self, mut found: User) -> AuthResult<Option<User>> {
        let system = SecurityContext::system();
        let backend = |e: StoreError| AuthError::Backend(e.to_string());
        let (user, renamed, roles_changed) = loop {
            let Some(stored) =
                self.store.get(&system, found.id).await.optional().map_err(backend)?
            else {
                let deleted =
                    self.store.get_deleted(&system, found.id).await.optional().map_err(backend)?;
                if deleted.is_some() {
                    return Ok(None);
                }
                if self
                    .store
                    .create(&system, &mut found)
                    .await
                    .created()
                    .map_err(backend)?
                    .is_none()
                {
                    continue;
                }
                self.events.announce(GlobalEvent::created::<User>(&found.id), &found);
                return Ok(Some(found));
            };
            let renamed = found.username != stored.username;
            let roles_changed = found.roles != stored.roles;
            if !renamed && !roles_changed && found.email == stored.email {
                return Ok(Some(stored));
            }
            let mut user = User {
                username: found.username.clone(),
                email: found.email.clone(),
                roles: found.roles.clone(),
                ..stored
            };
            if self.store.update(&system, &mut user).await.written().map_err(backend)?.is_some() {
                break (user, renamed, roles_changed);
            }
        };
        if renamed {
            self.events.announce(GlobalEvent::renamed::<User>(&user.id, &user.username), &user);
        }
        if roles_changed {
            tracing::info!(user = %user.id, "The roles of the user changed");
            self.events.announce(
                GlobalEvent::updated::<User>(
                    &user.id,
                    &UserUpdateEvent::RolesChanged(user.roles.clone()),
                ),
                &user,
            );
        }
        Ok(Some(user))
    }
}

/// The users a membership names, as their owner tells of them: one exists while its record is
/// there, neither deleted nor purged, looked for in the kernel's name.
#[async_trait]
impl NamedUsers for UserManager {
    async fn exists(&self, id: UserId) -> StoreResult<bool> {
        Ok(self.store.get(&SecurityContext::system(), id).await.optional()?.is_some())
    }
}

/// What tests do with the users past the kernel's making of them: make a manager on its own.
#[cfg(any(test, feature = "test-support"))]
impl UserManager {
    /// The manager of the users `backends` answer, kept in `stores` and announced through `events`,
    /// its controllers handed out to everyone and following nothing.
    pub fn permitting(
        backends: Vec<Arc<dyn UserBackend>>,
        stores: &caelumora_store::EntityStores,
        events: Arc<dyn EventPublisher>,
    ) -> Self {
        use tokio::sync::broadcast;
        let users = Arc::clone(&stores.users);
        let profiles = Arc::clone(&stores.user_profiles);
        let loader = UserLoader::new(Arc::clone(&users), profiles, Arc::clone(&events));
        let nothing = || broadcast::channel(1).1;
        let permitting = Policies::permitting_all();
        let controllers = SharedControllers::new(Arc::default(), loader, &permitting, nothing);
        Self { backends, store: users, events, controllers }
    }
}

/// The manager the tests of this crate make on its own.
#[cfg(test)]
impl UserManager {
    /// The manager of the users in `stores`, without a backend, following `events` and asking
    /// `policies`.
    pub fn in_stores(
        stores: &caelumora_store::EntityStores,
        events: &Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        let (users, profiles) = (Arc::clone(&stores.users), Arc::clone(&stores.user_profiles));
        Self::new(Vec::new(), users, profiles, Arc::clone(events), policies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::role::RoleId;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::value::language::Language;
    use caelumora_domain::value::name::Name;
    use caelumora_entity::testing::{eventually, Announced};
    use caelumora_security::OwnershipPolicy;
    use caelumora_store::testing::ContendedStore;
    use caelumora_store::{EntityStores, Persistence};
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;

    /// A manager of `backends`, keeping records in a store of its own.
    fn chain(backends: Vec<Arc<dyn UserBackend>>) -> UserManager {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        UserManager::permitting(backends, &stores, Arc::new(()))
    }

    /// Knows a fixed set of users with plaintext passwords - fine for a test.
    #[derive(Debug)]
    struct MapUserBackend {
        users: HashMap<String, (User, String)>,
    }

    impl MapUserBackend {
        fn new(entries: &[(&User, &str)]) -> Self {
            let users = entries
                .iter()
                .map(|(u, p)| (u.username.to_string(), ((*u).clone(), p.to_string())))
                .collect();
            Self { users }
        }
    }

    #[async_trait]
    impl UserBackend for MapUserBackend {
        async fn find_user(&self, username: &str) -> AuthResult<Option<User>> {
            Ok(self.users.get(username).map(|(u, _)| u.clone()))
        }
        async fn get_user(&self, id: UserId) -> AuthResult<Option<User>> {
            Ok(self.users.values().find(|(u, _)| u.id == id).map(|(u, _)| u.clone()))
        }
        async fn authenticate(
            &self,
            username: &str,
            credential: &Credential<'_>,
        ) -> AuthResult<Option<User>> {
            match (self.users.get(username), credential) {
                (None, _) => Ok(None),
                (Some((u, p)), Credential::Password(password)) if p == password => {
                    Ok(Some(u.clone()))
                }
                (Some((u, _)), Credential::Trusted) => Ok(Some(u.clone())),
                (Some(_), Credential::Password(_)) => Err(AuthError::InvalidCredentials),
            }
        }
    }

    #[derive(Debug)]
    struct FailingUserBackend;

    #[async_trait]
    impl UserBackend for FailingUserBackend {
        async fn find_user(&self, _username: &str) -> AuthResult<Option<User>> {
            Err(AuthError::Backend("boom".to_string()))
        }
        async fn get_user(&self, _id: UserId) -> AuthResult<Option<User>> {
            Err(AuthError::Backend("boom".to_string()))
        }
        async fn authenticate(
            &self,
            _username: &str,
            _credential: &Credential<'_>,
        ) -> AuthResult<Option<User>> {
            Err(AuthError::Backend("boom".to_string()))
        }
    }

    /// Issue 492: a record written meanwhile is read again and changed once more.
    #[tokio::test]
    async fn a_record_is_changed_once_more_when_it_was_written_meanwhile() {
        let (stores, refusals) = ContendedStore::stores(User::KIND);
        let stores = EntityStores::open(&stores, &Policies::permitting_all()).unwrap();
        let announced = Arc::new(Announced::default());
        let alice = make_user("alice");
        let manager = UserManager::permitting(
            vec![Arc::new(MapUserBackend::new(&[(&alice, "a")]))],
            &stores,
            Arc::<Announced>::clone(&announced),
        );
        manager.get_user(alice.id).await.unwrap().expect("recorded");
        let renamed = User { username: Name::new("alicia").unwrap(), ..alice.clone() };
        let manager = UserManager::permitting(
            vec![Arc::new(MapUserBackend::new(&[(&renamed, "a")]))],
            &stores,
            Arc::<Announced>::clone(&announced),
        );

        refusals.store(1, Ordering::SeqCst);
        let recorded = manager.get_user(alice.id).await.unwrap().expect("known");
        assert_eq!(recorded.username, "alicia");
        assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
        assert_eq!(recorded.record().revision().number(), 2, "created, and written once more");
    }

    /// Issue 500: a record made meanwhile elsewhere is read again, and kept as it is found.
    #[tokio::test]
    async fn a_record_made_meanwhile_is_read_again() {
        let (stores, refusals) = ContendedStore::stores(User::KIND);
        let stores = EntityStores::open(&stores, &Policies::permitting_all()).unwrap();
        let announced = Arc::new(Announced::default());
        let alice = make_user("alice");
        let manager = UserManager::permitting(
            vec![Arc::new(MapUserBackend::new(&[(&alice, "a")]))],
            &stores,
            Arc::<Announced>::clone(&announced),
        );

        refusals.store(1, Ordering::SeqCst);
        let recorded = manager.get_user(alice.id).await.unwrap().expect("recorded all the same");
        assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
        assert_eq!(recorded.username, "alice");
        assert!(announced.taken().is_empty(), "made and announced by the other writer");
    }

    /// Issue 500: a user whose record was deleted is shut out, as one no backend knows, and their
    /// record left as it is.
    #[tokio::test]
    async fn a_user_whose_record_was_deleted_is_shut_out() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let users = &stores.users;
        let announced = Arc::new(Announced::default());
        let alice = make_user("alice");
        let manager = UserManager::permitting(
            vec![Arc::new(MapUserBackend::new(&[(&alice, "a")]))],
            &stores,
            Arc::<Announced>::clone(&announced),
        );
        manager.get_user(alice.id).await.unwrap().expect("recorded");
        let system = SecurityContext::system();
        assert!(users.delete(&system, alice.id, &Removal::now(ActorId::System)).await.unwrap());
        announced.taken();

        let refused = manager.authenticate("alice", &Credential::Password("a")).await;
        assert!(matches!(refused, Err(AuthError::InvalidCredentials)), "{refused:?}");
        assert!(manager.get_user(alice.id).await.unwrap().is_none(), "nor renewed");
        assert!(users.get_deleted(&system, alice.id).await.is_ok(), "left deleted");
        assert!(announced.taken().is_empty(), "nothing made");
    }

    #[tokio::test]
    async fn authenticate_falls_through_to_the_backend_that_knows_the_user() {
        let alice = make_user("alice");
        let bob = make_user("bob");
        let manager = chain(vec![
            Arc::new(MapUserBackend::new(&[(&alice, "a")])),
            Arc::new(MapUserBackend::new(&[(&bob, "b")])),
        ]);

        let result = manager
            .authenticate("bob", &Credential::Password("b"))
            .await
            .expect("bob authenticates");
        assert_eq!(result.id, bob.id);
    }

    #[tokio::test]
    async fn wrong_credential_ends_the_chain() {
        let first = make_user("alice");
        let second = make_user("alice");
        let manager = chain(vec![
            Arc::new(MapUserBackend::new(&[(&first, "a")])),
            Arc::new(MapUserBackend::new(&[(&second, "other")])),
        ]);

        let result = manager.authenticate("alice", &Credential::Password("other")).await;
        assert!(
            matches!(result, Err(AuthError::InvalidCredentials)),
            "a later backend must not override a rejection"
        );
    }

    #[tokio::test]
    async fn a_trusted_frontend_is_answered_by_the_first_backend_that_knows_the_user() {
        let alice = make_user("alice");
        let other_alice = make_user("alice");
        let bob = make_user("bob");
        let manager = chain(vec![
            Arc::new(MapUserBackend::new(&[(&alice, "a")])),
            Arc::new(MapUserBackend::new(&[(&other_alice, "a"), (&bob, "b")])),
        ]);

        let found = manager.authenticate("alice", &Credential::Trusted).await.expect("known");
        assert_eq!(found.id, alice.id, "not passed on past the backend that knows her");
        assert_eq!(
            manager.authenticate("bob", &Credential::Trusted).await.expect("known").id,
            bob.id
        );
        assert!(
            matches!(
                manager.authenticate("mallory", &Credential::Trusted).await,
                Err(AuthError::InvalidCredentials)
            ),
            "nobody knows him"
        );
    }

    #[tokio::test]
    async fn unknown_user_is_indistinguishable_from_a_wrong_password() {
        let alice = make_user("alice");
        let manager = chain(vec![Arc::new(MapUserBackend::new(&[(&alice, "a")]))]);

        let result = manager.authenticate("mallory", &Credential::Password("x")).await;
        assert!(matches!(result, Err(AuthError::InvalidCredentials)));
    }

    #[tokio::test]
    async fn failing_backend_denies_instead_of_falling_through() {
        let alice = make_user("alice");
        let manager = chain(vec![
            Arc::new(FailingUserBackend),
            Arc::new(MapUserBackend::new(&[(&alice, "a")])),
        ]);

        assert!(matches!(
            manager.authenticate("alice", &Credential::Password("a")).await,
            Err(AuthError::Backend(_))
        ));
        assert!(matches!(manager.get_user(alice.id).await, Err(AuthError::Backend(_))));
    }

    #[tokio::test]
    async fn lookups_return_the_first_match_or_none() {
        let alice = make_user("alice");
        let manager = chain(vec![
            Arc::new(MapUserBackend::new(&[])),
            Arc::new(MapUserBackend::new(&[(&alice, "a")])),
        ]);

        assert_eq!(
            manager.get_user(alice.id).await.unwrap().map(|u| u.username),
            Some(Name::new("alice").unwrap())
        );
        assert!(manager.get_user(UserId::new()).await.unwrap().is_none());
        assert!(chain(vec![]).get_user(alice.id).await.unwrap().is_none());
    }

    /// Issue 306: the manager keeps the records - a new user made and
    /// announced, roles given or taken at a login or on a renewal stored and
    /// announced, nothing written where nothing changed.
    #[tokio::test]
    async fn the_manager_keeps_and_announces_the_records_the_backends_answer() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let announced = Arc::new(Announced::default());
        // A manager whose one backend knows `user` with the password "a".
        let answering = |user: &User| {
            UserManager::permitting(
                vec![Arc::new(MapUserBackend::new(&[(user, "a")]))],
                &stores,
                Arc::<Announced>::clone(&announced),
            )
        };
        let staff = RoleId::new();
        let alice = make_user("alice");
        answering(&alice).authenticate("alice", &Credential::Password("a")).await.unwrap();
        assert!(
            matches!(
                &announced.taken()[..],
                [event] if event.about::<User>() == Some((alice.id, &EntityChange::Created))
            ),
            "a new user is made"
        );
        answering(&alice).authenticate("alice", &Credential::Password("a")).await.unwrap();
        assert!(announced.taken().is_empty(), "nothing changed, nothing announced");

        let found = answering(&User { roles: vec![staff], ..alice.clone() })
            .get_user(alice.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(found.roles, [staff], "on a renewal, as the backend answers");
        assert!(matches!(
            &announced.taken()[..],
            [event]
                if matches!(
                    event.about::<User>(),
                    Some((id, change))
                        if id == alice.id
                            && matches!(
                                change.update::<UserUpdateEvent>(),
                                Some(UserUpdateEvent::RolesChanged(roles)) if roles == [staff]
                            )
                )
        ));
        let stored = stores.users.get(&SecurityContext::system(), alice.id).await.unwrap();
        assert_eq!(stored.roles, [staff], "and stored");

        answering(&alice).authenticate("alice", &Credential::Password("a")).await.unwrap();
        assert!(
            matches!(
                &announced.taken()[..],
                [event]
                    if matches!(
                        event
                            .about::<User>()
                            .and_then(|(_, change)| change.update::<UserUpdateEvent>()),
                        Some(UserUpdateEvent::RolesChanged(roles)) if roles.is_empty()
                    )
            ),
            "taken at a login"
        );
    }

    /// A user a membership names exists while their record is there, not once it is deleted, nor
    /// one never recorded.
    #[tokio::test]
    async fn a_user_exists_while_their_record_is_there() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let manager = UserManager::permitting(Vec::new(), &stores, Arc::new(()));
        let system = SecurityContext::system();
        let (mut there, mut deleted) = (make_user("there"), make_user("deleted"));
        for user in [&mut there, &mut deleted] {
            stores.users.create(&system, user).await.unwrap();
        }
        stores.users.delete(&system, deleted.id, &Removal::now(ActorId::System)).await.unwrap();

        assert!(manager.exists(there.id).await.unwrap(), "there");
        assert!(!manager.exists(deleted.id).await.unwrap(), "deleted");
        assert!(!manager.exists(UserId::new()).await.unwrap(), "never recorded");
    }

    /// A user recorded in `stores`.
    async fn recorded_in(stores: &EntityStores) -> User {
        let mut user = make_user("alice");
        stores.users.create(&SecurityContext::system(), &mut user).await.unwrap();
        user
    }

    /// A user's controller is the one of the instance, and handed out to the user alone, whose
    /// profile it holds.
    #[tokio::test]
    async fn a_users_controller_is_handed_out_to_the_user_alone() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let manager =
            UserManager::in_stores(&stores, &Arc::new(EventBus::new(&policies)), &policies);
        let user = recorded_in(&stores).await;
        let themselves = SecurityContext::new(ActorId::User(user.id));
        let stranger = SecurityContext::new(ActorId::User(UserId::new()));

        let theirs = manager.controller(&themselves, user.id).await.unwrap();
        let refused = manager.controller(&stranger, user.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though it lives");
        let again = manager.controller(&SecurityContext::system(), user.id).await.unwrap();
        assert!(Arc::ptr_eq(&theirs, &again), "the one of the instance");
    }

    /// A deleted user's controller is handed out no more, though it lives, held by whoever had it.
    #[tokio::test]
    async fn a_deleted_users_controller_is_handed_out_no_more() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let manager =
            UserManager::in_stores(&stores, &Arc::new(EventBus::new(&policies)), &policies);
        let user = recorded_in(&stores).await;
        let system = SecurityContext::system();
        let held = manager.controller(&system, user.id).await.unwrap();

        stores.users.delete(&system, user.id, &Removal::now(ActorId::System)).await.unwrap();

        let refused = manager.controller(&system, user.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though it lives");
        drop(held);
    }

    /// A user's controller takes over a change of their profile and one of their record, each by
    /// its own announcement.
    #[tokio::test]
    async fn a_users_controller_follows_their_profile_and_their_record() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let bus = Arc::new(EventBus::new(&policies));
        let manager = UserManager::in_stores(&stores, &bus, &policies);
        let mut user = recorded_in(&stores).await;
        let system = SecurityContext::system();
        let controller = manager.controller(&system, user.id).await.unwrap();

        // Stored and announced, as another instance would.
        let mut profile = UserProfile::new(user.id, None);
        profile.preferred_language = Language::optional(Some("de")).unwrap();
        stores.user_profiles.create(&system, &mut profile).await.unwrap();
        let event = GlobalEvent::updated::<UserProfile>(&user.id, &profile);
        bus.publish(event, SecurityAttributes::systems());
        let taken = || controller.profile().preferred_language == profile.preferred_language;
        eventually(taken, "the profile is taken over").await;

        user.username = Name::new("alice b.").unwrap();
        stores.users.update(&system, &mut user).await.unwrap();
        let event = GlobalEvent::renamed::<User>(&user.id, &user.username);
        bus.publish(event, SecurityAttributes::systems());
        eventually(|| controller.username() == "alice b.", "the name is taken over").await;
    }
}
