//! `UserController`: the live user of this instance, with their profile (issue 121).

use arc_swap::ArcSwap;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::{ApprovalRule, ApprovalRuleId};
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::user::{User, UserId, UserProfile};
use caelumora_domain::value::language::Language;
use caelumora_entity::controller::{ControllerLoader, SharedController};
use caelumora_entity::document::log_changed;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use chrono::Utc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

/// The live user of this instance, shared by all the user's actors in all
/// sessions (issue 121), with their profile. The user record is not changed
/// through it - it belongs to the system (issue 94) and is only read anew, with
/// the profile, on every change announced about either and where announcements
/// were lost (issue 502) - but the profile is: the controller is its one writer
/// in this instance (issue 13).
///
/// Unlike the others, it holds no `LiveDocument` (issue 358): the user it
/// does not write, and the profile is created with its first change rather
/// than changed, and announced as it then stands rather than by an update
/// event. It logs its own changes as the others do.
#[derive(Debug)]
pub struct UserController {
    id: UserId,
    user: ArcSwap<User>,
    /// What the user says about themselves, as stored - an empty one of theirs, never stored,
    /// while they never wrote one (issue 500).
    profile: ArcSwap<UserProfile>,
    /// Whether the user was gone as they were last read anew.
    deleted: AtomicBool,
    event_publisher: Arc<dyn EventPublisher>,
    /// Where the user and their profile are read anew, on a change announced
    /// about either and where announcements were lost (issue 502).
    users: Arc<dyn EntityStore<User>>,
    profiles: Arc<dyn EntityStore<UserProfile>>,
    /// Held while the profile is changed and stored, like the other
    /// controllers, and while the user and their profile are read anew.
    write_lock: Mutex<()>,
}

impl UserController {
    /// The live `user` with their `profile`, an empty one if they have none yet, read again from
    /// `users` and `profiles`; a change of the profile is announced through `event_publisher`.
    ///
    /// The instance holds one controller per user, kept by its kind's `SharedControllers`.
    fn new(
        user: User,
        profile: UserProfile,
        users: Arc<dyn EntityStore<User>>,
        profiles: Arc<dyn EntityStore<UserProfile>>,
        event_publisher: Arc<dyn EventPublisher>,
    ) -> Self {
        let id = user.id;
        Self {
            id,
            user: ArcSwap::from_pointee(user),
            profile: ArcSwap::from_pointee(profile),
            deleted: AtomicBool::new(false),
            event_publisher,
            users,
            profiles,
            write_lock: Mutex::new(()),
        }
    }

    /// The user as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<User> {
        self.user.load_full()
    }

    /// The user's profile as it stands - an empty one of theirs while they never wrote one. Handed
    /// out as the kernel holds it: whoever acts with it in someone's name checks that themselves.
    pub fn profile(&self) -> Arc<UserProfile> {
        self.profile.load_full()
    }

    pub fn id(&self) -> UserId {
        self.id
    }

    pub fn username(&self) -> String {
        self.user.load().username.to_string()
    }

    /// The context of the user acting for themselves, with their roles as they are now: what the
    /// `UserManager` stored and announced last. Without roles for a user found gone
    /// (`SharedController::is_deleted`), whose roles are theirs no longer.
    pub fn security_context(&self) -> SecurityContext {
        let context = SecurityContext::new(ActorId::User(self.id));
        match self.is_deleted() {
            true => context,
            false => context.with_roles(self.user.load().roles.clone(), None),
        }
    }

    /// Sets how the user introduces themselves and the language they prefer (issues 176, 56), on
    /// behalf of `ctx`; the rest of the profile stays. Named after the profile, though it replaces
    /// only this part of what `profile` answers - the part the user edits themselves, their
    /// answers given in advance kept apart (`add_approval_rule`) -, as the one exception to a
    /// setter named after the value it replaces (issue 677). Stored first - which is where the
    /// permission is checked - and only then changed live and announced. Answers the profile as it
    /// now stands.
    ///
    /// # Errors
    /// `StoreError::Invalid` for an introduction or a language that does
    /// not fit, otherwise whatever the store reports; the profile is then
    /// unchanged.
    pub async fn set_profile(
        &self,
        ctx: &SecurityContext,
        introduction: Option<&str>,
        preferred_language: Option<&str>,
    ) -> StoreResult<UserProfile> {
        self.change(ctx, |profile| {
            profile.introduce(introduction)?;
            profile.preferred_language = Language::optional(preferred_language)?;
            Ok(())
        })
        .await
        .map(|(_, profile)| profile)
    }

    /// Adds `rule` to the user's answers to tool calls given in advance (issue 13), on behalf of
    /// `ctx`, as `set_profile` changes the profile. They answer from the next request on, in every
    /// channel of the user's in this instance.
    ///
    /// # Errors
    /// `StoreError::Validation` for a rule a person may not keep, or one too
    /// many (`UserProfile::add_approval_rule`), otherwise whatever the store
    /// reports; the profile is then unchanged.
    pub async fn add_approval_rule(
        &self,
        ctx: &SecurityContext,
        rule: ApprovalRule,
    ) -> StoreResult<()> {
        self.change(ctx, |profile| {
            profile
                .add_approval_rule(rule.clone())
                .map_err(|e| StoreError::Validation(e.to_string()))
        })
        .await
        .map(|_| ())
    }

    /// Takes the user's rule `id` back (issue 13), on behalf of `ctx`, as `set_profile` changes the
    /// profile.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user has no such rule, otherwise
    /// whatever the store reports; the profile is then unchanged.
    pub async fn remove_approval_rule(
        &self,
        ctx: &SecurityContext,
        id: ApprovalRuleId,
    ) -> StoreResult<()> {
        self.change(ctx, |profile| match profile.remove_approval_rule(id) {
            true => Ok(()),
            false => Err(StoreError::NotFound { entity: "approval_rule", id: id.to_string() }),
        })
        .await
        .map(|_| ())
    }

    /// Changes the profile as `change` says, on behalf of `ctx`: stored
    /// first - which is where the permission is checked - and only then
    /// taken over live and announced, as it now stands. Rules that expired
    /// are dropped with every change. Written meanwhile elsewhere, the
    /// profile is read again as stored and `change` applied once more
    /// (issue 492).
    ///
    /// # Errors
    /// What `change` reports, or the store; the profile is then unchanged.
    async fn change<T>(
        &self,
        ctx: &SecurityContext,
        mut change: impl FnMut(&mut UserProfile) -> StoreResult<T>,
    ) -> StoreResult<(T, UserProfile)> {
        let _guard = self.write_lock.lock().await;
        loop {
            let mut profile = UserProfile::clone(&self.profile());
            let changed = change(&mut profile)?;
            profile.prune_approval_rules(Utc::now());
            if self.save(ctx, &mut profile).await?.is_none() {
                let stored = self.profiles.get(&SecurityContext::system(), self.id).await?;
                self.profile.store(Arc::new(stored));
                continue;
            }
            log_changed(ctx, &profile);
            self.profile.store(Arc::new(profile.clone()));
            self.event_publisher
                .announce(GlobalEvent::updated::<UserProfile>(&self.id, &profile), &profile);
            return Ok((changed, profile));
        }
    }

    /// Stores `profile` as `ctx`: changed if the user has one, else created. `None` if it was
    /// written meanwhile - changed elsewhere, or created in another instance while this one held
    /// an empty one, which a profile never stored is not written in place of (issue 500) -, for
    /// the change to be made again on the profile as stored (issue 492). The store asks whether
    /// `ctx` may.
    async fn save(
        &self,
        ctx: &SecurityContext,
        profile: &mut UserProfile,
    ) -> StoreResult<Option<()>> {
        match self.profiles.update(ctx, profile).await {
            Err(StoreError::NotFound { .. }) => {}
            updated => return updated.written(),
        }
        self.profiles.create(ctx, profile).await.created()
    }

    /// The user `id` and their profile as stored, read in the kernel's name - an empty one of
    /// theirs while they never wrote one: what a controller of them is made from and read again
    /// from.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user no longer exists, or whatever else the store reports.
    async fn load_stored(
        users: &dyn EntityStore<User>,
        profiles: &dyn EntityStore<UserProfile>,
        id: UserId,
    ) -> StoreResult<(User, UserProfile)> {
        let system = SecurityContext::system();
        let user = users.get(&system, id).await?;
        let profile = profiles
            .get(&system, id)
            .await
            .optional()?
            .unwrap_or_else(|| UserProfile::new(id, None));
        Ok((user, profile))
    }
}

#[async_trait]
impl SharedController for UserController {
    type Document = User;
    /// Their profile, which the controller holds with their record, and which is theirs; the record
    /// is the system's.
    type Shown = UserProfile;

    /// An update of the user or of their profile, which it reads anew together.
    fn changed(event: &GlobalEvent) -> Option<UserId> {
        event
            .about::<User>()
            .or_else(|| event.about::<UserProfile>())
            .filter(|(_, change)| change.changes_attributes())
            .map(|(id, _)| id)
    }

    fn id(&self) -> UserId {
        self.id
    }

    fn shown(&self) -> Arc<UserProfile> {
        self.profile()
    }

    fn is_deleted(&self) -> bool {
        self.deleted.load(Ordering::Acquire)
    }

    async fn reload(&self) -> StoreResult<()> {
        let _lock = self.write_lock.lock().await;
        let stored = Self::load_stored(self.users.as_ref(), self.profiles.as_ref(), self.id).await;
        match stored.optional()? {
            Some((user, profile)) => {
                self.user.store(Arc::new(user));
                self.profile.store(Arc::new(profile));
                self.deleted.store(false, Ordering::Release);
            }
            None => self.deleted.store(true, Ordering::Release),
        }
        Ok(())
    }
}

/// What the users' controllers are made of: the stores of the users and of their profiles, and
/// where the changes of a profile are announced.
pub(super) struct UserLoader {
    users: Arc<dyn EntityStore<User>>,
    profiles: Arc<dyn EntityStore<UserProfile>>,
    event_publisher: Arc<dyn EventPublisher>,
}

impl UserLoader {
    /// The loader of the users in `users` with their profiles in `profiles`, whose changes are
    /// announced through `event_publisher`.
    pub fn new(
        users: Arc<dyn EntityStore<User>>,
        profiles: Arc<dyn EntityStore<UserProfile>>,
        event_publisher: Arc<dyn EventPublisher>,
    ) -> Self {
        Self { users, profiles, event_publisher }
    }
}

#[async_trait]
impl ControllerLoader<UserController> for UserLoader {
    async fn load(&self, id: UserId) -> StoreResult<UserController> {
        let (user, profile) =
            UserController::load_stored(self.users.as_ref(), self.profiles.as_ref(), id).await?;
        let event_publisher = Arc::clone(&self.event_publisher);
        let (users, profiles) = (Arc::clone(&self.users), Arc::clone(&self.profiles));
        Ok(UserController::new(user, profile, users, profiles, event_publisher))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::approval::{Reach, RuleDecision, ToolMatcher};
    use caelumora_domain::removal::Removal;
    use caelumora_domain::role::RoleId;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserUpdateEvent;
    use caelumora_domain::value::text::Introduction;
    use caelumora_entity::testing::Announced;
    use caelumora_security::{OwnershipPolicy, Policies};
    use caelumora_store::{EntityStores, Persistence};
    use std::slice;

    fn as_user(id: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(id))
    }

    /// The controller of `user`, keeping everything in `store`.
    fn controller_in(
        store: &Persistence,
        policies: &Policies,
        user: &User,
        event_publisher: Arc<dyn EventPublisher>,
    ) -> UserController {
        let stores = EntityStores::open(store, policies).unwrap();
        let profile = UserProfile::new(user.id, None);
        UserController::new(
            user.clone(),
            profile,
            stores.users,
            stores.user_profiles,
            event_publisher,
        )
    }

    /// Issue 492: a change is made again on the profile as stored when it was written meanwhile -
    /// created in another instance, say, while this controller held an empty one -, and nothing
    /// of what was written is overwritten.
    #[tokio::test]
    async fn a_change_is_made_again_on_the_profile_as_written_meanwhile() {
        let store = Persistence::in_memory();
        let user = make_user("alice");
        let controller = controller_in(&store, &Policies::permitting_all(), &user, Arc::new(()));
        let hers = as_user(user.id);
        let rule = ApprovalRule::new(
            ToolMatcher { tool: "shell".to_string(), arguments: Default::default() },
            RuleDecision::Allow,
            Reach::Everywhere,
            None,
        )
        .unwrap();
        let mut elsewhere = UserProfile::new(user.id, None);
        elsewhere.add_approval_rule(rule.clone()).unwrap();
        EntityStores::open(&store, &Policies::permitting_all())
            .unwrap()
            .user_profiles
            .create(&hers, &mut elsewhere)
            .await
            .unwrap();

        let profile = controller
            .set_profile(&hers, Some("I run the budget."), None)
            .await
            .expect("made again on what was created meanwhile");
        assert_eq!(
            profile.introduction.as_ref().map(Introduction::as_str),
            Some("I run the budget.")
        );
        assert_eq!(profile.approval_rules(), slice::from_ref(&rule), "what was created stands");
        assert_eq!(controller.profile().approval_rules(), slice::from_ref(&rule), "live");
    }

    #[tokio::test]
    async fn a_profile_is_stored_first_then_taken_over_and_announced() {
        let store = Persistence::in_memory();
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let announced = Arc::new(Announced::default());
        let user = make_user("alice");
        let controller =
            controller_in(&store, &policies, &user, Arc::<Announced>::clone(&announced));
        let hers = as_user(user.id);

        for text in ["I run the budget.", "I run the budget and the team."] {
            let profile = controller
                .set_profile(&hers, Some(text), None)
                .await
                .expect("her own, created once and changed after");
            assert_eq!(profile.introduction.as_ref().map(Introduction::as_str), Some(text));
            assert_eq!(
                controller.profile().introduction.as_ref().map(Introduction::as_str),
                Some(text),
                "live"
            );
            assert_eq!(
                EntityStores::open(&store, &policies)
                    .unwrap()
                    .user_profiles
                    .get(&hers, user.id)
                    .await
                    .unwrap()
                    .introduction
                    .as_ref()
                    .map(Introduction::as_str),
                Some(text),
                "stored"
            );
        }
        let taken = announced.taken();
        let [_, event] = taken.as_slice() else { panic!("announced twice: {taken:?}") };
        let about = event.about::<UserProfile>().filter(|(id, _)| *id == user.id);
        let profile = about.and_then(|(_, change)| change.update::<UserProfile>());
        let introduction = profile.and_then(|profile| profile.introduction);
        let told = introduction.as_ref().map(Introduction::as_str);
        assert_eq!(told, Some("I run the budget and the team."), "announced");
    }

    /// Issue 306: the roles the `UserManager` stored are the controller's, too, once it read the
    /// user anew; another user's change names that user.
    #[tokio::test]
    async fn the_roles_are_read_anew_as_stored() {
        let store = Persistence::in_memory();
        let policies = Policies::permitting_all();
        let users = EntityStores::open(&store, &policies).unwrap().users;
        let system = SecurityContext::system();
        let mut user = make_user("alice");
        users.create(&system, &mut user).await.unwrap();
        let controller = controller_in(&store, &policies, &user, Arc::new(()));
        let staff = RoleId::new();
        let other = UserId::new();
        let elsewhere =
            GlobalEvent::updated::<User>(&other, &UserUpdateEvent::RolesChanged(vec![]));
        assert_eq!(UserController::changed(&elsewhere), Some(other), "someone else's is theirs");

        user.roles = vec![staff];
        users.update(&system, &mut user).await.unwrap();
        controller.reload().await.unwrap();
        assert_eq!(controller.load().roles, [staff], "given");
        user.roles = Vec::new();
        users.update(&system, &mut user).await.unwrap();
        controller.reload().await.unwrap();
        assert!(controller.load().roles.is_empty(), "and taken");
    }

    /// A user found gone as their record is read anew acts with no roles, which are theirs again
    /// once it is restored.
    #[tokio::test]
    async fn a_user_found_gone_acts_with_no_roles() {
        let store = Persistence::in_memory();
        let policies = Policies::permitting_all();
        let users = EntityStores::open(&store, &policies).unwrap().users;
        let system = SecurityContext::system();
        let staff = RoleId::new();
        let mut user = User { roles: vec![staff], ..make_user("alice") };
        users.create(&system, &mut user).await.unwrap();
        let controller = controller_in(&store, &policies, &user, Arc::new(()));

        users.delete(&system, user.id, &Removal::now(ActorId::System)).await.unwrap();
        controller.reload().await.unwrap();
        assert!(controller.is_deleted(), "found gone");
        assert!(controller.security_context().roles.is_empty(), "no roles of theirs");

        users.restore(&system, user.id).await.unwrap();
        controller.reload().await.unwrap();
        assert!(!controller.is_deleted(), "there again");
        assert_eq!(controller.security_context().roles, [staff], "their roles again");
    }

    #[tokio::test]
    async fn a_refused_profile_changes_nothing() {
        let store = Persistence::in_memory();
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let announced = Arc::new(Announced::default());
        let user = make_user("alice");
        let controller =
            controller_in(&store, &policies, &user, Arc::<Announced>::clone(&announced));

        let invalid = controller.set_profile(&as_user(user.id), Some("a\u{1b}[2Jb"), None).await;
        assert!(matches!(invalid, Err(StoreError::Invalid(_))), "{invalid:?}");
        let invalid = controller.set_profile(&as_user(user.id), None, Some("Deutsch")).await;
        assert!(matches!(invalid, Err(StoreError::Invalid(_))), "a language, too: {invalid:?}");

        let forged =
            controller.set_profile(&as_user(UserId::new()), Some("I am alice."), None).await;
        assert!(
            matches!(forged, Err(StoreError::PermissionDenied(_))),
            "not by someone else: {forged:?}"
        );

        assert_eq!(controller.profile().introduction, None);
        assert!(announced.taken().is_empty());
    }

    #[tokio::test]
    async fn a_rule_is_added_and_taken_back_by_the_user_alone() {
        let store = Persistence::in_memory();
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let user = make_user("alice");
        let controller = controller_in(&store, &policies, &user, Arc::new(()));
        let hers = as_user(user.id);
        controller.set_profile(&hers, Some("I run the budget."), None).await.unwrap();
        let rule = ApprovalRule::new(
            ToolMatcher { tool: "shell".to_string(), arguments: Default::default() },
            RuleDecision::Allow,
            Reach::Everywhere,
            None,
        )
        .unwrap();

        assert!(
            matches!(
                controller.add_approval_rule(&as_user(UserId::new()), rule.clone()).await,
                Err(StoreError::PermissionDenied(_))
            ),
            "not by someone else"
        );
        controller.add_approval_rule(&hers, rule.clone()).await.expect("hers");
        assert_eq!(controller.profile().approval_rules(), slice::from_ref(&rule), "live");
        assert_eq!(
            EntityStores::open(&store, &policies)
                .unwrap()
                .user_profiles
                .get(&hers, user.id)
                .await
                .unwrap()
                .approval_rules(),
            slice::from_ref(&rule),
            "stored"
        );
        assert_eq!(
            controller.profile().introduction.as_ref().map(Introduction::as_str),
            Some("I run the budget."),
            "the rest stays"
        );
        controller.set_profile(&hers, None, None).await.unwrap();
        assert_eq!(
            controller.profile().approval_rules(),
            slice::from_ref(&rule),
            "and stays through a change of the rest"
        );

        let asking = ApprovalRule { decision: RuleDecision::Ask, ..rule.clone() };
        assert!(
            matches!(
                controller.add_approval_rule(&hers, asking).await,
                Err(StoreError::Validation(_))
            ),
            "a person allows or denies"
        );
        controller.remove_approval_rule(&hers, rule.id).await.expect("taken back");
        assert!(
            matches!(
                controller.remove_approval_rule(&hers, rule.id).await,
                Err(StoreError::NotFound { .. })
            ),
            "once"
        );
        assert!(controller.profile().approval_rules().is_empty());
    }

    /// A profile written elsewhere is the controller's once it read the user anew.
    #[tokio::test]
    async fn a_profile_written_elsewhere_is_read_anew() {
        let store = Persistence::in_memory();
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&store, &policies).unwrap();
        let system = SecurityContext::system();
        let mut user = make_user("alice");
        stores.users.create(&system, &mut user).await.unwrap();
        let controller = controller_in(&store, &policies, &user, Arc::new(()));
        let mut changed =
            UserProfile::new(user.id, Some(Introduction::new("I run the budget.").unwrap()));

        stores.user_profiles.create(&system, &mut changed).await.unwrap();
        assert_eq!(controller.profile().introduction, None, "not before it is read anew");
        controller.reload().await.unwrap();
        assert_eq!(
            controller.profile().introduction.as_ref().map(Introduction::as_str),
            Some("I run the budget.")
        );
    }
}
