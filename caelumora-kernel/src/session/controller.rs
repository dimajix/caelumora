//! `SessionController`: the one writer of a session's document in this instance.

use crate::session::SessionError;
use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::{ChannelId, Participant};
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::group::GroupId;
use caelumora_domain::lock::Key;
use caelumora_domain::privacy::PrivacyConfig;
use caelumora_domain::project::ProjectId;
use caelumora_domain::security::Subject;
use caelumora_domain::session::{Session, SessionId, SessionUpdateEvent};
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::value::name::Name;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_entity::compensation::Compensated;
use caelumora_entity::document::LiveDocument;
use caelumora_entity::registry::LiveRegistry;
use caelumora_groups::ParticipantGroups;
use caelumora_locks::Locked;
use caelumora_security::SecurityContext;
use std::convert::Infallible;
use std::future;
use std::sync::Arc;

/// The one writer of a session's document.
#[derive(Debug)]
pub struct SessionController {
    session: LiveDocument<Session>,
    /// The groups of participants, which follow the session's document, and which taking someone
    /// out of it takes them out of first (`ParticipantGroups::removing`, issue 679).
    participants: Arc<ParticipantGroups>,
}

impl SessionController {
    /// The writer of the live `session`, made by the lifecycle of sessions, whose part
    /// `participants` is.
    ///
    /// It takes a participant out of `participants` before the document
    /// (`ParticipantGroups::removing`).
    pub fn new(session: LiveDocument<Session>, participants: Arc<ParticipantGroups>) -> Self {
        Self { session, participants }
    }

    /// The one controller of `session` that `registry` holds, with `session` taken over as it now
    /// stands, or the one `made` makes.
    ///
    /// The document is taken over apart from the registry, since that waits for a change under way,
    /// which the registry is not held for.
    pub async fn shared_in(
        registry: &LiveRegistry<SessionId, Self>,
        session: Session,
        made: impl FnOnce() -> Self,
    ) -> Arc<Self> {
        let made = || future::ready(Ok::<_, Infallible>(made()));
        let Ok(controller) = registry.get_or_load(session.id, made).await;
        controller.session.take_over(session).await;
        controller
    }

    /// The session as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<Session> {
        self.session.load()
    }

    pub fn id(&self) -> SessionId {
        *self.session.address()
    }

    pub fn name(&self) -> Name {
        self.session.load().name.clone()
    }

    /// The project its results go to (issue 467), as `set_project` sets it.
    pub fn project(&self) -> ProjectId {
        self.session.load().project
    }

    /// Renames the session on behalf of `ctx` (`UpdateSession`, asked by the store), as every kind
    /// is renamed (`Writing::rename`, issue 638).
    ///
    /// # Errors
    /// `StoreError::Invalid` if the name is no name, `NameTaken` if another of its kind has it in
    /// its scope, otherwise whatever the store reports, `PermissionDenied` included; it is then
    /// unchanged.
    pub async fn set_name(&self, ctx: &SecurityContext, new_name: &str) -> StoreResult<()> {
        self.session.write(ctx).await.rename(new_name).await
    }

    /// Has the channels of the session that hold no language of their own
    /// held in `language` - or in none in particular - on behalf of `ctx`
    /// (`UpdateSession`, issue 425), as [`Self::update`] does. The agents of
    /// those channels are told from their next turn on; nothing said before
    /// is translated.
    ///
    /// # Errors
    /// `StoreError::Invalid` if `language` is no language tag, otherwise see
    /// [`Self::update`].
    pub async fn set_language(
        &self,
        ctx: &SecurityContext,
        language: Option<&str>,
    ) -> StoreResult<()> {
        self.update(ctx, SessionUpdateEvent::LanguageChanged(language.map(String::from))).await
    }

    /// Has the session held in the time zone `time_zone` - or in UTC - on
    /// behalf of `ctx` (`UpdateSession`, issue 424), as [`Self::update`]
    /// does. Its agents' models are given the times of messages in it from
    /// their next turn on.
    ///
    /// # Errors
    /// `StoreError::Invalid` if `time_zone` is no time zone, otherwise see
    /// [`Self::update`].
    pub async fn set_time_zone(
        &self,
        ctx: &SecurityContext,
        time_zone: Option<&str>,
    ) -> StoreResult<()> {
        self.update(ctx, SessionUpdateEvent::TimeZoneChanged(time_zone.map(String::from))).await
    }

    /// Changes the session's privacy policy on behalf of `ctx` (issue 134),
    /// as [`Self::update`] does. What was remembered before keeps the privacy
    /// it was said under: a wider policy lets go only what is said from now
    /// on, a narrower one takes back what it let go.
    ///
    /// # Errors
    /// See [`Self::update`].
    pub async fn set_privacy(
        &self,
        ctx: &SecurityContext,
        privacy: PrivacyConfig,
    ) -> StoreResult<()> {
        self.update(ctx, SessionUpdateEvent::PrivacyChanged(privacy)).await
    }

    /// Sets what the session restricts of the tool calls made in any of its
    /// channels (issue 13) on behalf of `ctx` (`UpdateSession`), as
    /// [`Self::update`] does: `rules` replace those it had. They apply to
    /// the next call of any agent in it.
    ///
    /// # Errors
    /// `StoreError::Validation` if a rule does not only ask or deny
    /// (`ApprovalRule::check_restricting`), otherwise see [`Self::update`].
    pub async fn set_approval_rules(
        &self,
        ctx: &SecurityContext,
        rules: Vec<ApprovalRule>,
    ) -> StoreResult<()> {
        check_restricting(&rules)?;
        self.update(ctx, SessionUpdateEvent::ApprovalRulesChanged(rules)).await
    }

    /// Says what the session is for (issue 245) on behalf of `ctx`
    /// (`UpdateSession`), as [`Self::update`] does: `summary` and `briefing`
    /// replace what it said - a missing or empty one removes it.
    ///
    /// # Errors
    /// See [`Self::update`].
    pub async fn set_purpose(
        &self,
        ctx: &SecurityContext,
        summary: Option<&str>,
        briefing: Option<&str>,
    ) -> StoreResult<()> {
        let event = SessionUpdateEvent::PurposeChanged {
            summary: summary.map(String::from),
            briefing: briefing.map(String::from),
        };
        self.update(ctx, event).await
    }

    /// Stores the session as naming `workspace`, or with `None` none, on behalf of `ctx`
    /// (`UpdateSession`), as [`Self::update`] does, for a procedure that `locked` proves holds the
    /// session. It is taken back by storing the workspace it named before, in the system's name,
    /// since its change was permitted. Whether the workspace may be shared is the caller's to have
    /// asked. A session that runs does not follow it: a procedure has the session hold its
    /// workspace by `SessionAt::set_workspace`, which stores it by this step.
    ///
    /// # Errors
    /// `SessionError::Failed`, its cause `Uncovered`, if `locked` does not cover the session; as
    /// [`Self::update`].
    pub async fn set_workspace(
        self: &Arc<Self>,
        locked: &Locked<'_>,
        ctx: &SecurityContext,
        workspace: Option<WorkspaceId>,
    ) -> Result<Compensated<()>, SessionError> {
        locked.require_covering(Key::Session(self.id()))?;
        let before = self.load().workspace;
        self.update(ctx, SessionUpdateEvent::WorkspaceChanged(workspace)).await?;
        let session = Arc::clone(self);
        Ok(Compensated::new((), async move {
            let setting_back = SessionUpdateEvent::WorkspaceChanged(before);
            Ok(session.update(&SecurityContext::system(), setting_back).await?)
        }))
    }

    /// Has the session's results go to `project` from now on, on behalf of `ctx`
    /// (`UpdateSession`), as [`Self::update`] does, for a procedure that `locked` proves holds the
    /// session. Whether the session may lie in it is the caller's to have asked.
    ///
    /// # Errors
    /// `SessionError::Failed`, its cause `Uncovered`, if `locked` does not cover the session; as
    /// [`Self::update`].
    pub async fn set_project(
        &self,
        locked: &Locked<'_>,
        ctx: &SecurityContext,
        project: ProjectId,
    ) -> Result<(), SessionError> {
        locked.require_covering(Key::Session(self.id()))?;
        Ok(self.update(ctx, SessionUpdateEvent::ProjectChanged(project)).await?)
    }

    /// Takes `participant` into the session on behalf of `ctx` (issue 221), as `Session::take_in`
    /// takes one in - their invitation used up: stored first, on behalf of whoever may change it
    /// (`UpdateSession`) or of the kernel for one who joined by themselves (`JOIN`), then taken
    /// over. The group of its participants follows (issue 286) before it is announced
    /// (`ParticipantJoined`), so that the new one hears of it too - announced only where they were
    /// listed anew (issue 564). Whether they may be taken in is the caller's to have asked.
    /// Answers the session as it was before, for [`Self::roll_back_participant_addition`].
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` included; the session is then
    /// unchanged.
    pub(crate) async fn add_participant(
        &self,
        ctx: &SecurityContext,
        participant: Participant,
    ) -> StoreResult<Session> {
        let mut writing = self.session.write(ctx).await;
        let ((before, joined), session) = writing
            .change(|session| {
                let before = session.clone();
                let joined = session.take_in(participant.clone());
                Ok((before, joined))
            })
            .await?;
        if joined {
            writing.announce_update(&SessionUpdateEvent::ParticipantJoined(participant), &session);
        }
        Ok(before)
    }

    /// Rolls back taking `participant` in (`add_participant`), in the system's name - taking them
    /// in was permitted -, as `before`, the session as it was before, had them
    /// (`Session::undo_take_in`): out of it again unless listed before, their invitation given
    /// back; nothing if they were let go meanwhile. Taken out of the group of its participants
    /// first where they were not listed before, as one let go is (`ParticipantGroups::removing`,
    /// issue 679), and a leave is announced where who is listed changed - to the one taken out as
    /// well, as when someone is let go. Like the channel's
    /// (`ChannelController::roll_back_participant_addition`) it answers what the store reports, for
    /// its caller to log.
    ///
    /// # Errors
    /// What writing the group or the store reports; the session is then unchanged.
    pub(crate) async fn roll_back_participant_addition(
        &self,
        participant: ActorId,
        before: &Session,
    ) -> StoreResult<()> {
        let system = SecurityContext::system();
        let mut writing = self.session.write(&system).await;
        let rolling_back = writing.change(|session| Ok(session.undo_take_in(participant, before)));
        let (left, session) = if before.takes_part(participant) {
            rolling_back.await?
        } else {
            let group = GroupId::of_session(self.id());
            self.participants.removing(group, participant, rolling_back).await?
        };
        if left {
            let left = self.left(participant);
            writing.announce_also_to(left, &session, [Subject::Actor(participant)]);
        }
        Ok(())
    }

    /// Lets `participant` go from the session on behalf of `ctx` (issue 590), as `Session::let_go`
    /// lets one go, and returns it: stored first, on behalf of whoever may change it
    /// (`UpdateSession`) or of the kernel for one who left by their own act, then taken over. Taken
    /// out of the group of its participants first (`ParticipantGroups::removing`, issue 679), so
    /// that a group that cannot be written refuses it, and the announcement (`ParticipantLeft`) is
    /// delivered to whoever was let go besides the participants: they no longer read the session
    /// when it is delivered. Whether they may be let go is the caller's to have asked - before, as
    /// the group lets them go before the store asks -, and so is letting them go from its
    /// channels.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `participant` takes no part in the session; what writing the group
    /// or the store reports otherwise. The session is then unchanged.
    pub(crate) async fn remove_participant(
        &self,
        ctx: &SecurityContext,
        participant: ActorId,
    ) -> StoreResult<Participant> {
        let mut writing = self.session.write(ctx).await;
        let letting_go = writing.change(|session| {
            session.let_go(participant).ok_or_else(|| StoreError::NotFound {
                entity: "participant",
                id: participant.to_string(),
            })
        });
        let group = GroupId::of_session(self.id());
        let (removed, session) = self.participants.removing(group, participant, letting_go).await?;
        writing.announce_also_to(self.left(participant), &session, [Subject::Actor(participant)]);
        Ok(removed)
    }

    /// Adds `channel` to the session on behalf of `ctx`: stored first, which
    /// is where the permission is checked (`UpdateSession`), and only then
    /// changed live. Announcing it is the caller's, who also starts it
    /// (issue 09).
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` included;
    /// the session is then unchanged.
    pub(crate) async fn add_channel(
        &self,
        ctx: &SecurityContext,
        channel: ChannelId,
    ) -> StoreResult<()> {
        let mut writing = self.session.write(ctx).await;
        writing
            .change(|session| {
                session.channels.push(channel);
                Ok(())
            })
            .await
            .map(drop)
    }

    /// Removes the channel `channel_id` from the session's list on behalf of
    /// `ctx`, like [`Self::add_channel`]. The channel itself is deleted by
    /// the caller.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the session has no such channel; whatever
    /// the store reports otherwise. The session is then unchanged.
    pub(crate) async fn remove_channel(
        &self,
        ctx: &SecurityContext,
        channel_id: ChannelId,
    ) -> StoreResult<()> {
        let mut writing = self.session.write(ctx).await;
        writing
            .change(|session| {
                let index =
                    session.channels.iter().position(|c| *c == channel_id).ok_or_else(|| {
                        StoreError::NotFound { entity: "channel", id: channel_id.to_string() }
                    })?;
                session.channels.remove(index);
                Ok(())
            })
            .await
            .map(drop)
    }

    /// Applies `event` on behalf of `ctx` (`LiveDocument::update`): stored
    /// first - which is where the permission is checked (issue 11) - and
    /// only then changed live and announced.
    ///
    /// # Errors
    /// `StoreError::Invalid` if what it says does not fit the session,
    /// otherwise whatever the store reports, `StoreError::PermissionDenied`
    /// included; the session is then unchanged.
    async fn update(&self, ctx: &SecurityContext, event: SessionUpdateEvent) -> StoreResult<()> {
        self.session.update(ctx, &event).await.map(drop)
    }

    /// The announcement that `participant` left the session (`ParticipantLeft`, issue 590).
    fn left(&self, participant: ActorId) -> GlobalEvent {
        let left = SessionUpdateEvent::ParticipantLeft(participant);
        GlobalEvent::updated::<Session>(self.session.address(), &left)
    }
}

/// Nothing if a place may keep every one of `rules`: a session's or a channel's rules only ask or
/// deny, everywhere within it.
///
/// # Errors
/// `StoreError::Validation` naming the first rule that does not, and why.
pub(super) fn check_restricting(rules: &[ApprovalRule]) -> StoreResult<()> {
    for rule in rules {
        rule.check_restricting().map_err(|e| {
            StoreError::Validation(format!("the rule for `{}`: {e}", rule.matcher.tool))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::World;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::event::EventPublisher;
    use caelumora_domain::group::Group;
    use caelumora_domain::lock::Key;
    use caelumora_domain::project::ProjectId;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::ValueError;
    use caelumora_entity::lifecycle::Lifecycle;
    use caelumora_entity::testing::Announced;
    use caelumora_groups::testing::FailingGroups;
    use caelumora_groups::GroupManager;
    use caelumora_locks::testing::TestLocks;
    use caelumora_locks::Uncovered;
    use caelumora_security::Policies;
    use caelumora_store::EntityStore;
    use caelumora_store::{EntityStores, Persistence};
    use chrono::{Duration, Utc};
    use std::sync::atomic::Ordering;

    /// A session's document alone, owned by the system: what the controller changes and stores. Its
    /// tests are about storing a change, not about a session the kernel makes, with the groups of
    /// its participants and a project of its own (issue 486).
    fn session() -> Session {
        bare_session(SessionId::new())
    }

    /// The controller of `session` in `stores`, announcing on `events`, the group of its
    /// participants kept in `groups`.
    fn controller(
        session: Session,
        events: Arc<dyn EventPublisher>,
        stores: &EntityStores,
        groups: &Arc<dyn EntityStore<Group>>,
    ) -> SessionController {
        let participants = Arc::new(ParticipantGroups::permitting(groups, Arc::clone(&events)));
        let groups = Arc::new(GroupManager::permitting(stores, Arc::clone(&events)));
        let sessions =
            Lifecycle::permitting(&stores.sessions, events)
                .with_part(Arc::<ParticipantGroups>::clone(&participants));
        SessionController::new(sessions.live(session, groups), participants)
    }

    #[tokio::test]
    async fn a_renamed_session_is_stored_first() {
        let mut session = session();
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let ctx = SecurityContext::default();
        stores.sessions.create(&ctx, &mut session).await.unwrap();
        let controller = controller(session.clone(), Arc::new(()), &stores, &stores.groups);

        controller.set_name(&ctx, "renamed").await.unwrap();

        assert_eq!(controller.name(), "renamed");
        assert_eq!(stores.sessions.get(&ctx, session.id).await.unwrap().name, "renamed");
    }

    /// Issue 492: a change made by hand is made again when the session was written past the
    /// controller meanwhile, on the session as written.
    #[tokio::test]
    async fn a_change_is_made_again_when_the_session_was_written_meanwhile() {
        let mut session = session();
        let store = Persistence::in_memory(Policies::permitting_all());
        let ctx = SecurityContext::default();
        let stores = EntityStores::open(&store).unwrap();
        stores.sessions.create(&ctx, &mut session).await.unwrap();
        let controller = controller(session.clone(), Arc::new(()), &stores, &stores.groups);
        let mut renamed = session.clone();
        renamed.name = Name::new("renamed").unwrap();
        stores.sessions.update(&ctx, &mut renamed).await.unwrap();

        let channel = ChannelId::new();
        controller.add_channel(&ctx, channel).await.expect("made again on what was written");

        let stored = stores.sessions.get(&ctx, session.id).await.unwrap();
        assert_eq!(stored.name, "renamed", "what was written meanwhile stands");
        assert_eq!(stored.channels, [channel], "and the change is made");
        assert_eq!(controller.name(), "renamed", "taken over live");
    }

    /// Issue 358: whatever changes the session moves `updated_at`, an update
    /// event as a channel added.
    #[tokio::test]
    async fn every_change_moves_updated_at() {
        let long_ago = Utc::now() - Duration::days(1);
        let mut session = Session { updated_at: long_ago, ..session() };
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let ctx = SecurityContext::default();
        stores.sessions.create(&ctx, &mut session).await.unwrap();
        let controller = controller(session.clone(), Arc::new(()), &stores, &stores.groups);
        let stored = || async { stores.sessions.get(&ctx, session.id).await.unwrap().updated_at };

        controller.set_name(&ctx, "renamed").await.unwrap();
        let renamed = stored().await;
        assert!(renamed > long_ago, "by a rename");
        assert_eq!(controller.load().updated_at, renamed, "live as stored");
        controller.add_channel(&ctx, ChannelId::new()).await.unwrap();
        assert!(stored().await > renamed, "by a channel added");
    }

    /// Issue 564: a join is announced where who is listed changed, not for one taken in again - as
    /// when two takings-in of one person race.
    #[tokio::test]
    async fn one_taken_in_again_is_not_announced_again() {
        let mut session = session();
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let ctx = SecurityContext::default();
        stores.sessions.create(&ctx, &mut session).await.unwrap();
        let announced = Arc::new(Announced::default());
        let controller = controller(
            session.clone(),
            Arc::<Announced>::clone(&announced),
            &stores,
            &stores.groups,
        );
        let bob = UserId::new();

        controller.add_participant(&ctx, Participant::User(bob)).await.expect("taken in");
        controller.add_participant(&ctx, Participant::User(bob)).await.expect("taken in again");

        let joins = announced
            .taken()
            .iter()
            .filter(|event| {
                let update =
                    event.about::<Session>().and_then(|(_, c)| c.update::<SessionUpdateEvent>());
                matches!(
                    update,
                    Some(SessionUpdateEvent::ParticipantJoined(Participant::User(id))) if id == bob
                )
            })
            .count();
        assert_eq!(joins, 1, "announced once");
        let listed: Vec<_> =
            controller.load().participants.iter().map(Participant::actor_id).collect();
        assert_eq!(listed, [ActorId::User(bob)], "and listed once");
    }

    #[tokio::test]
    async fn a_purpose_is_checked_as_it_is_applied() {
        let mut session = session();
        let store = Persistence::in_memory(Policies::permitting_all());
        let stores = EntityStores::open(&store).unwrap();
        let ctx = SecurityContext::default();
        stores.sessions.create(&ctx, &mut session).await.unwrap();
        let announced = Arc::new(Announced::default());
        let controller = controller(
            session.clone(),
            Arc::<Announced>::clone(&announced),
            &stores,
            &stores.groups,
        );

        controller.set_purpose(&ctx, Some("Release 2.0"), Some("")).await.unwrap();
        let stored = stores.sessions.get(&ctx, session.id).await.unwrap();
        assert_eq!(
            (stored.summary.as_ref().map(|s| s.as_str()), stored.briefing),
            (Some("Release 2.0"), None),
            "empty is none"
        );
        let taken = announced.taken();
        let [event] = taken.as_slice() else { panic!("announced once: {taken:?}") };
        let update = event.about::<Session>().and_then(|(_, c)| c.update::<SessionUpdateEvent>());
        assert!(matches!(update, Some(SessionUpdateEvent::PurposeChanged { .. })), "announced");

        let refused = controller.set_purpose(&ctx, Some("two\nlines"), None).await;
        assert!(
            matches!(
                &refused,
                Err(StoreError::Invalid(ValueError::LineBreak { field: "summary" }))
            ),
            "{refused:?}"
        );

        let renamed = controller.set_name(&ctx, " ").await;
        assert!(
            matches!(&renamed, Err(StoreError::Invalid(ValueError::Blank { field: "name" }))),
            "a name is checked so, too: {renamed:?}"
        );
        assert_eq!(
            stores.sessions.get(&ctx, session.id).await.unwrap().summary,
            stored.summary,
            "unchanged by what is refused"
        );
        assert!(announced.taken().is_empty(), "nothing announced of what is refused");
    }

    /// One removed from a session is removed only once its group lets them go, so that a group that
    /// cannot be written fails the removal rather than leaving them what it grants; one added whose
    /// group cannot be written joins it with the next change of the participants.
    #[tokio::test]
    async fn a_removal_is_stored_only_once_the_group_lets_go() {
        let stores =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap();
        let failing = Arc::new(FailingGroups::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<FailingGroups>::clone(&failing);
        let system = SecurityContext::system();
        let mut session = session();
        stores.sessions.create(&system, &mut session).await.unwrap();
        let controller = controller(session.clone(), Arc::new(()), &stores, &groups);
        let (bob, carol, dave) = (UserId::new(), UserId::new(), UserId::new());
        controller.add_participant(&system, Participant::User(bob)).await.unwrap();
        let group = |groups: Arc<dyn EntityStore<Group>>| async move {
            groups.get(&SecurityContext::system(), GroupId::of_session(session.id)).await.unwrap()
        };

        failing.writes_fail.store(true, Ordering::SeqCst);
        let refused = controller.remove_participant(&system, ActorId::User(bob)).await;
        controller.add_participant(&system, Participant::User(carol)).await.unwrap();
        failing.writes_fail.store(false, Ordering::SeqCst);
        let lacking = group(Arc::clone(&stores.groups)).await;
        controller.add_participant(&system, Participant::User(dave)).await.unwrap();

        assert!(refused.is_err(), "the group not written, nor is the removal");
        let stored = stores.sessions.get(&system, session.id).await.unwrap();
        assert!(stored.takes_part(ActorId::User(bob)), "bob still takes part");
        assert!(lacking.has_member(ActorId::User(bob)), "and is in the group, as he takes part");
        assert!(!lacking.has_member(ActorId::User(carol)), "carol joined, her group not written");
        let corrected = group(Arc::clone(&stores.groups)).await;
        for (user, name) in [(bob, "bob"), (carol, "carol"), (dave, "dave")] {
            assert!(corrected.has_member(ActorId::User(user)), "{name}, with the next change");
        }
    }

    /// A rollback of taking someone in lets them go from the group first only where it takes them
    /// out - one listed before stays in it -, and fails where the group cannot be written, leaving
    /// them in the session and the group.
    #[tokio::test]
    async fn a_rollback_lets_go_from_the_group_only_whom_it_takes_out() {
        let stores =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap();
        let failing = Arc::new(FailingGroups::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<FailingGroups>::clone(&failing);
        let system = SecurityContext::system();
        let mut session = session();
        stores.sessions.create(&system, &mut session).await.unwrap();
        let controller = controller(session.clone(), Arc::new(()), &stores, &groups);
        let (bob, carol) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        controller.add_participant(&system, Participant::of(bob).unwrap()).await.unwrap();
        let listed_before = controller.add_participant(&system, Participant::of(bob).unwrap());
        let listed_before = listed_before.await.unwrap();
        let unlisted_before = controller.add_participant(&system, Participant::of(carol).unwrap());
        let unlisted_before = unlisted_before.await.unwrap();
        let group_id = GroupId::of_session(session.id);

        controller.roll_back_participant_addition(bob, &listed_before).await.unwrap();
        failing.writes_fail.store(true, Ordering::SeqCst);
        let refused = controller.roll_back_participant_addition(carol, &unlisted_before).await;
        failing.writes_fail.store(false, Ordering::SeqCst);

        let group = stores.groups.get(&system, group_id).await.unwrap();
        assert!(group.has_member(bob), "bob was listed before, and stays in the group");
        assert!(refused.is_err(), "the group not written, nor is the rollback");
        let stored = stores.sessions.get(&system, session.id).await.unwrap();
        assert!(stored.takes_part(carol) && group.has_member(carol), "carol stays, in both");
    }

    /// A session is put into a project by the proof of its lock alone: one of another session is
    /// refused, and the session stays where it lies.
    #[tokio::test]
    async fn a_session_is_put_into_a_project_by_the_proof_of_its_lock_alone() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.shared_session(&[], &[]).await;
        let lying_in = session.session().project;
        let other = Key::Session(SessionId::new());
        let held = TestLocks::default();
        let locks = held.holding(other);

        let locked = locks.locked(other).expect("held");
        let refused = session.controller().set_project(&locked, &alice, ProjectId::new()).await;
        let uncovered = match &refused {
            Err(SessionError::Failed(cause)) => cause.downcast_ref::<Uncovered>().is_some(),
            _ => false,
        };
        assert!(uncovered, "refused, uncovered: {refused:?}");
        assert_eq!(session.session().project, lying_in, "lies where it lay");
    }
}
