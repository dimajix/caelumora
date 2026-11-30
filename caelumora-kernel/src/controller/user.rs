//! `UserController`: the live user of this instance, with their profile and their states in
//! channels (issues 121, 404).

use super::document::{log_changed, take_over};
use super::follower::SharedController;
use arc_swap::{ArcSwap, Guard};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::{ApprovalRule, ApprovalRuleId};
use caelumora_domain::channel::{Channel, ChannelId, ThreadId};
use caelumora_domain::event::{Announcing, EntityChange, EventPublisher, GlobalEvent};
use caelumora_domain::history::Reader;
use caelumora_domain::message::MessageId;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::user::{ReadMark, User, UserId, UserProfile};
use caelumora_domain::value::language::Language;
use caelumora_security::SecurityContext;
use caelumora_store::history::HistoryStore;
use caelumora_store::{EntityStore, EntityStores, StateStore};
use chrono::Utc;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::debug;

/// The live user of this instance, shared by all the user's actors in all
/// sessions (issue 121), with their profile. The user record is not changed
/// through it - it belongs to the system (issue 94) and is only kept current
/// when a change is announced, or read again when announcements were lost
/// (issue 502) - but the profile is: the controller is its one writer in
/// this instance (issue 13).
///
/// Unlike the others, it holds no `LiveDocument` (issue 358): the user it
/// does not write, and the profile is created with its first change rather
/// than changed, and announced as it then stands rather than by an update
/// event. It takes the user's changes over and logs its own alike.
///
/// It is also the one writer of the user's states in channels in this
/// instance (issue 404): up to where they read each - whether the channel
/// runs or not, and whether they take part in it or only read it.
#[derive(Debug)]
pub struct UserController {
    id: UserId,
    user: ArcSwap<User>,
    /// What the user says about themselves, as stored - an empty one of theirs, never stored,
    /// while they never wrote one (issue 500).
    profile: ArcSwap<UserProfile>,
    event_publisher: Arc<dyn EventPublisher>,
    /// Where the user is read again, for changes whose announcements were
    /// lost (issue 502).
    users: Arc<dyn EntityStore<User>>,
    profiles: Arc<dyn EntityStore<UserProfile>>,
    /// Where a channel the user marks read is reached, as they read it.
    channels: Arc<dyn EntityStore<Channel>>,
    states: Arc<dyn StateStore>,
    histories: Arc<dyn HistoryStore>,
    /// Held while the profile is changed and stored, like the other
    /// controllers.
    write_lock: Mutex<()>,
    /// Held while a state of the user in a channel is read, changed and
    /// stored: its puts never overlap.
    read_lock: Mutex<()>,
}

impl UserController {
    /// The live `user` with their `profile`, an empty one if they have none yet. Made by the
    /// `ControllerManager`, which keeps one per user.
    pub(crate) fn new(
        user: User,
        profile: UserProfile,
        event_publisher: Arc<dyn EventPublisher>,
        stores: &EntityStores,
        states: Arc<dyn StateStore>,
        histories: Arc<dyn HistoryStore>,
    ) -> Self {
        let id = user.id;
        Self {
            id,
            user: ArcSwap::from_pointee(user),
            profile: ArcSwap::from_pointee(profile),
            event_publisher,
            users: Arc::clone(&stores.users),
            profiles: Arc::clone(&stores.user_profiles),
            channels: Arc::clone(&stores.channels),
            states,
            histories,
            write_lock: Mutex::new(()),
            read_lock: Mutex::new(()),
        }
    }

    pub fn load(&self) -> Guard<Arc<User>> {
        self.user.load()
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

    /// The context of the user acting for themselves in `channel` of
    /// `session`, with their roles as they are now (issue 304): what the
    /// `UserManager` stored and announced last (issue 306).
    pub fn security_context(&self, session: SessionId, channel: ChannelId) -> SecurityContext {
        SecurityContext::new(ActorId::User(self.id), session, channel)
            .with_roles(self.user.load().roles.clone(), None)
    }

    /// Sets how the user introduces themselves and the language they prefer
    /// (issues 176, 56), on behalf of `ctx`; the rest of the profile stays.
    /// Stored first - which is where the permission is checked - and only
    /// then changed live and announced. Answers the profile as it now
    /// stands.
    ///
    /// # Errors
    /// `StoreError::Invalid` for an introduction or a language that does
    /// not fit, otherwise whatever the store reports; the profile is then
    /// unchanged.
    pub async fn update_profile(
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

    /// Adds `rule` to the user's answers to tool calls given in advance
    /// (issue 13), on behalf of `ctx`, as `update_profile` changes the
    /// profile. They answer from the next request on, in every channel of
    /// the user's in this instance.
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

    /// Takes the user's rule `id` back (issue 13), on behalf of `ctx`, as
    /// `update_profile` changes the profile.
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

    /// Marks the thread `thread` of channel `channel_id` of session `session_id` - its line, or
    /// another (issue 595) - read by the user up to message `message_id` (issue 404), on behalf of
    /// `ctx`, the user's own: the newest message of someone else they were shown in its view. The
    /// channel is reached as `ctx` reads it - the store asks whether they may read it and are
    /// cleared for it -, and the message must be one of its history they see, from where their
    /// view of it begins - of a thread other than the line, said in it. The mark only moves
    /// forward: a message before it changes nothing.
    ///
    /// # Errors
    /// `StoreError::NotFound` for a channel `ctx` does not reach in the session and for a message
    /// the user does not see there; `Validation` for a context not the user's; otherwise whatever
    /// the stores report. Nothing is changed then.
    pub async fn mark_read(
        &self,
        ctx: &SecurityContext,
        session_id: SessionId,
        channel_id: ChannelId,
        thread: ThreadId,
        message_id: MessageId,
    ) -> StoreResult<()> {
        let reader = ActorId::User(self.id);
        if ctx.caller_id != reader {
            return Err(StoreError::Validation(format!(
                "only user {} marks what they read",
                self.id
            )));
        }
        let channel = self.channels.get(ctx, channel_id).await?;
        if channel.session_id != session_id {
            return Err(StoreError::NotFound { entity: "channel", id: channel_id.to_string() });
        }
        let not_seen = || StoreError::NotFound { entity: "message", id: message_id.to_string() };
        let (position, said) = self
            .histories
            .said(channel_id, &Reader::participant(reader), message_id)
            .await?
            .ok_or_else(not_seen)?;
        // The line's view shows messages of other threads too; another thread's, its own alone.
        if thread != ThreadId::line(channel_id) && said.thread() != Some(thread) {
            return Err(not_seen());
        }
        let _guard = self.read_lock.lock().await;
        let mut state = self.states.get_user_channel_state(self.id, channel_id).await?;
        if state.read_up_to(thread, ReadMark { position, message: message_id }) {
            self.states.put_user_channel_state(self.id, channel_id, &mut state).await?;
            debug!(user = %self.id, channel = %channel_id, "Read up to message {}", message_id);
        }
        Ok(())
    }

    /// Takes over a change made elsewhere - already stored there - once it
    /// is announced: of the user as a `LiveDocument` takes it over, of the
    /// profile as it now stands. An event carries the resulting value, so
    /// taking over this controller's own change again changes nothing.
    pub fn process_global_event(&self, event: &GlobalEvent) {
        take_over(&self.user, &self.id, event);
        if let Some(profile) = event
            .about::<UserProfile>()
            .filter(|(uid, _)| *uid == self.id)
            .and_then(|(_, change)| change.update::<UserProfile>())
        {
            self.profile.store(Arc::new(profile));
        }
    }

    /// The user `id` and their profile as stored, read in the kernel's name - an empty one of
    /// theirs while they never wrote one: what a controller of them is made from and read again
    /// from.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user no longer exists, or whatever else the store reports.
    pub(super) async fn load_stored(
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

/// A user's controller follows the changes of the user and of their profile announced elsewhere by
/// the event, and reads both anew as stored where they were lost.
#[async_trait]
impl SharedController for UserController {
    type Document = User;

    /// An update of the user or of their profile.
    fn changed(event: &GlobalEvent) -> Option<UserId> {
        event
            .about::<User>()
            .or_else(|| event.about::<UserProfile>())
            .filter(|(_, change)| matches!(change, EntityChange::Updated(_)))
            .map(|(id, _)| id)
    }

    fn id(&self) -> UserId {
        self.id
    }

    async fn follow(&self, event: &GlobalEvent) -> StoreResult<()> {
        self.process_global_event(event);
        Ok(())
    }

    /// Read in the kernel's name and under the lock of the profile's changes.
    async fn catch_up(&self) -> StoreResult<()> {
        let _lock = self.write_lock.lock().await;
        let (user, profile) =
            Self::load_stored(self.users.as_ref(), self.profiles.as_ref(), self.id).await?;
        self.user.store(Arc::new(user));
        self.profile.store(Arc::new(profile));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Announced;
    use caelumora_domain::approval::{Reach, RuleDecision, ToolMatcher};
    use caelumora_domain::role::RoleId;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserUpdateEvent;
    use caelumora_domain::value::text::Introduction;
    use caelumora_security::{OwnershipPolicy, Policies};
    use caelumora_store::Persistence;
    use std::slice;

    fn as_user(id: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(id), Default::default(), Default::default())
    }

    /// The controller of `user`, keeping everything in `store`.
    fn controller_in(
        store: &Persistence,
        policies: &Policies,
        user: &User,
        event_publisher: Arc<dyn EventPublisher>,
    ) -> UserController {
        UserController::new(
            user.clone(),
            UserProfile::new(user.id, None),
            event_publisher,
            &EntityStores::open(store, policies).unwrap(),
            store.state_store(),
            store.history_store(),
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
            .update_profile(&hers, Some("I run the budget."), None)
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
                .update_profile(&hers, Some(text), None)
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

    /// Issue 306: the roles the `UserManager` stored and announced are the
    /// controller's, too; another user's change is not.
    #[test]
    fn the_roles_follow_their_announcement() {
        let user = make_user("alice");
        let controller = controller_in(
            &Persistence::in_memory(),
            &Policies::permitting_all(),
            &user,
            Arc::new(Announced::default()),
        );
        let staff = RoleId::new();
        controller.process_global_event(&GlobalEvent::updated::<User>(
            &UserId::new(),
            &UserUpdateEvent::RolesChanged(vec![staff]),
        ));
        assert!(controller.load().roles.is_empty(), "not someone else's");
        controller.process_global_event(&GlobalEvent::updated::<User>(
            &user.id,
            &UserUpdateEvent::RolesChanged(vec![staff]),
        ));
        assert_eq!(controller.load().roles, [staff], "given");
        controller.process_global_event(&GlobalEvent::updated::<User>(
            &user.id,
            &UserUpdateEvent::RolesChanged(Vec::new()),
        ));
        assert!(controller.load().roles.is_empty(), "and taken");
    }

    #[tokio::test]
    async fn a_refused_profile_changes_nothing() {
        let store = Persistence::in_memory();
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let announced = Arc::new(Announced::default());
        let user = make_user("alice");
        let controller =
            controller_in(&store, &policies, &user, Arc::<Announced>::clone(&announced));

        let invalid = controller.update_profile(&as_user(user.id), Some("a\u{1b}[2Jb"), None).await;
        assert!(matches!(invalid, Err(StoreError::Invalid(_))), "{invalid:?}");
        let invalid = controller.update_profile(&as_user(user.id), None, Some("Deutsch")).await;
        assert!(matches!(invalid, Err(StoreError::Invalid(_))), "a language, too: {invalid:?}");

        let forged =
            controller.update_profile(&as_user(UserId::new()), Some("I am alice."), None).await;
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
        controller.update_profile(&hers, Some("I run the budget."), None).await.unwrap();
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
        controller.update_profile(&hers, None, None).await.unwrap();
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

    #[tokio::test]
    async fn a_profile_changed_elsewhere_is_taken_over() {
        let user = make_user("alice");
        let controller = controller_in(
            &Persistence::in_memory(),
            &Policies::permitting_all(),
            &user,
            Arc::new(()),
        );
        let changed =
            UserProfile::new(user.id, Some(Introduction::new("I run the budget.").unwrap()));

        controller.process_global_event(&GlobalEvent::updated::<UserProfile>(
            &UserId::new(),
            &UserProfile::new(UserId::new(), Some(Introduction::new("not hers").unwrap())),
        ));
        assert_eq!(controller.profile().introduction, None, "another user's");
        controller.process_global_event(&GlobalEvent::updated::<UserProfile>(&user.id, &changed));
        assert_eq!(
            controller.profile().introduction.as_ref().map(Introduction::as_str),
            Some("I run the budget.")
        );
    }
}
