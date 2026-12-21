//! Groups in the kernel: the teams users make, and the groups that sessions, channels and projects
//! keep of who belongs to them.
//!
//! The participants of a session or a channel are a group an access list names: the session's and
//! the channel's own, a workspace attached to the session, an artifact published in the channel.
//! Its one writer is what changes the participants. The lifecycles of sessions and channels make
//! one as they make the session or channel (`ParticipantGroups`, their dependent part). The same
//! part writes it as someone joins or leaves, following every change of the document
//! (`DependentPart::follow`). The group is written in the kernel's name after the change of the
//! participants it follows, which is the act that was permitted. The exception is whoever is let
//! go, whom it lets go first (`ParticipantGroups::removing`). It is derived from the participants
//! each time, so that a write that failed is corrected by the next change of the participants.
//!
//! The group goes and comes back with its session or channel, not with what lies in its scope: it
//! is a dependent part of the session's or the channel's lifecycle (`ParticipantGroups`). It is
//! made, deleted, restored and purged with it in the kernel's name and announced as a team, so that
//! a session or channel that is there has its group there, too. The members of a project are a
//! group kept the same way, with the project, but for whoever leaves, whom it lets go after the
//! project is stored.
//!
//! A team is made by the `GroupManager` and changed by its controller (`TeamController`), which
//! leave the permissions to the store: who reads, changes and deletes a group is the policy's
//! (`GetGroup`, `UpdateGroup`, `DeleteGroup`). The participants of a session or channel are not
//! changed by hand at all. Reading groups is the views' (`GroupView`).
//!
//! Whoever names a group in an access list must be able to read it: naming one grants its members
//! something, and nobody grants what they cannot tell to whom. An entry naming a group that is gone
//! stays until the list is stored again, which drops it. Both are rules of the writing of a
//! document (`caelumora_entity::document`). Whether a group may be named and whether it is gone is
//! the groups' to tell, the `GroupManager`'s (`NamedGroups`).

mod controller;
mod manager;
mod participants;
mod spec;
mod view;

pub use controller::TeamController;
pub use manager::GroupManager;
pub use participants::ParticipantGroups;
pub use spec::GroupSpec;
pub use view::GroupView;

use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::user::UserId;
use caelumora_domain::value::ValueError;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;

#[derive(Debug, thiserror::Error)]
pub enum GroupError {
    /// No such group, or not one the caller may read - one case, so that
    /// nothing can be probed.
    #[error("there is no group {0}")]
    NotFound(GroupId),
    /// A group that is no team - the participants of a session or a channel,
    /// the members of a project - changes with what it belongs to, not by
    /// hand.
    #[error("group {0} is no team: it changes with the session, channel or project it belongs to")]
    NotATeam(GroupId),
    #[error("there is no user {0}")]
    UnknownMember(UserId),
    #[error(transparent)]
    Invalid(#[from] ValueError),
    #[error(transparent)]
    Store(StoreError),
}

/// What the store reports, as the group's error: that it is not there - or not the caller's to
/// see - is its `NotFound`, what was asked for and not found (issue 323); any other error stays
/// the store's.
impl From<StoreError> for GroupError {
    fn from(error: StoreError) -> Self {
        match error.not_found::<Group>() {
            Some(id) => Self::NotFound(id),
            None => Self::Store(error),
        }
    }
}

pub type GroupResult<T> = Result<T, GroupError>;

/// Stores `participants` as the group of the participants of a session or channel - or of the
/// members of a project (issue 467) -, in the kernel's name, by `groups`, the lifecycle of groups:
/// its members replace those stored, and the group is made if there is none yet, announced as it is
/// made. Called only while the session, channel or project is there, so a group found deleted is
/// restored first (issue 347), announced as it is restored: it goes and comes back with it (issue
/// 348), but taking back a deletion that failed may have failed, too. That its members changed is
/// not announced: who joins and leaves is, as they do. Written or made meanwhile elsewhere, the
/// group is read again and the members set once more (issues 492, 500).
///
/// # Errors
/// Whatever the store reports.
pub(crate) async fn keep_participants(
    groups: &Lifecycle<Group>,
    mut participants: Group,
) -> StoreResult<()> {
    let store = groups.store();
    let system = SecurityContext::system();
    loop {
        let mut stored = match store.get(&system, participants.id).await.optional()? {
            Some(stored) => stored,
            None => match store.get_deleted(&system, participants.id).await.optional()? {
                Some(_) => groups.restore(&system, participants.id).await?,
                None => match groups.create(&system, &mut participants).await.created()? {
                    Some(()) => return Ok(()),
                    None => continue,
                },
            },
        };
        if stored.members == participants.members {
            return Ok(());
        }
        stored.members = participants.members.clone();
        if store.update(&system, &mut stored).await.written()?.is_some() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::channel::ChannelController;
    use crate::session::SessionController;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::channel::{ChannelId, Participant};
    use caelumora_domain::group::GroupField;
    use caelumora_domain::query::{Page, Query};
    use caelumora_domain::removal::{Removal, RemovalId};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::Stored;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_entity::lifecycle::DependentPart;
    use caelumora_entity::lifecycle::Lifecycle;
    use caelumora_security::Policies;
    use caelumora_store::testing::ContendedStore;
    use caelumora_store::{Deleted, EntityStore, EntityStores, Persistence};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// The lifecycle of the groups `groups` keeps, announcing nothing.
    fn unannounced(groups: &Arc<dyn EntityStore<Group>>) -> Lifecycle<Group> {
        Lifecycle::permitting(groups, Arc::new(()))
    }

    /// A store of groups whose deleting and restoring fail once, after as
    /// many as `passing` let through - counted down past zero, never again -,
    /// and whose writing fails while `writes_fail` is set; otherwise as `inner`.
    #[derive(Debug)]
    struct Failing {
        inner: Arc<dyn EntityStore<Group>>,
        passing: AtomicUsize,
        writes_fail: AtomicBool,
    }

    impl Failing {
        /// A store of groups failing as `inner` never does, until told to.
        fn on(inner: &Arc<dyn EntityStore<Group>>) -> Self {
            Self {
                inner: Arc::clone(inner),
                passing: AtomicUsize::new(usize::MAX),
                writes_fail: AtomicBool::new(false),
            }
        }

        /// Whether writing now fails.
        fn writing(&self) -> StoreResult<()> {
            if self.writes_fail.load(Ordering::SeqCst) {
                return Err(StoreError::Backend("failing".to_string()));
            }
            Ok(())
        }

        /// Whether the deleting or restoring now is the one to fail.
        fn fails(&self) -> StoreResult<()> {
            match self.passing.fetch_sub(1, Ordering::SeqCst) {
                0 => Err(StoreError::Backend("failing".to_string())),
                _ => Ok(()),
            }
        }
    }

    #[async_trait]
    impl EntityStore<Group> for Failing {
        async fn create(&self, ctx: &SecurityContext, value: &mut Group) -> StoreResult<()> {
            self.writing()?;
            self.inner.create(ctx, value).await
        }
        fn owner_of_new(&self, ctx: &SecurityContext) -> StoreResult<ActorId> {
            self.inner.owner_of_new(ctx)
        }
        async fn get(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<Group> {
            self.inner.get(ctx, id).await
        }
        async fn update(&self, ctx: &SecurityContext, value: &mut Group) -> StoreResult<()> {
            self.writing()?;
            self.inner.update(ctx, value).await
        }
        async fn delete(
            &self,
            ctx: &SecurityContext,
            id: GroupId,
            removal: &Removal,
        ) -> StoreResult<bool> {
            self.fails()?;
            self.inner.delete(ctx, id, removal).await
        }
        async fn list(
            &self,
            ctx: &SecurityContext,
            query: &Query<GroupField>,
        ) -> StoreResult<Page<Group>> {
            self.inner.list(ctx, query).await
        }
        async fn restore(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<Group> {
            self.fails()?;
            self.inner.restore(ctx, id).await
        }
        async fn begin_purge(
            &self,
            ctx: &SecurityContext,
            id: GroupId,
        ) -> StoreResult<Option<Group>> {
            self.inner.begin_purge(ctx, id).await
        }
        async fn purge(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<bool> {
            self.inner.purge(ctx, id).await
        }
        async fn get_deleted(
            &self,
            ctx: &SecurityContext,
            id: GroupId,
        ) -> StoreResult<Deleted<Group>> {
            self.inner.get_deleted(ctx, id).await
        }
        async fn list_deleted(
            &self,
            ctx: &SecurityContext,
            query: &Query<GroupField>,
        ) -> StoreResult<Page<Deleted<Group>>> {
            self.inner.list_deleted(ctx, query).await
        }
        async fn list_deleted_with(
            &self,
            ctx: &SecurityContext,
            removal_id: RemovalId,
            query: &Query<GroupField>,
        ) -> StoreResult<Page<Group>> {
            self.inner.list_deleted_with(ctx, removal_id, query).await
        }
        async fn find_by_name(
            &self,
            ctx: &SecurityContext,
            name: &ScopedName,
        ) -> StoreResult<Group> {
            self.inner.find_by_name(ctx, name).await
        }
    }

    #[tokio::test]
    async fn the_participants_follow_again_once_their_group_was_left_deleted() {
        let groups = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .groups;
        let system = SecurityContext::system();
        let owner = ActorId::User(UserId::new());
        let bob = ActorId::User(UserId::new());
        let session = SessionId::new();
        let name =
            ScopedName::new("participants", Scope::SessionScope { session_id: session }).unwrap();
        let participants = Group { id: GroupId::of_session(session), ..Group::team(name, owner) };
        keep_participants(&unannounced(&groups), participants.clone()).await.expect("made");
        groups.delete(&system, participants.id, &Removal::now(system.caller_id)).await.unwrap();

        keep_participants(
            &unannounced(&groups),
            Group { members: vec![bob], ..participants.clone() },
        )
        .await
        .expect("restored, not made again");
        assert_eq!(
            groups.get(&system, participants.id).await.unwrap().members,
            [bob],
            "there again, following who takes part"
        );
    }

    /// Issue 492: the members are set once more, on the group as it is now, when the group was
    /// written meanwhile.
    #[tokio::test]
    async fn the_participants_follow_once_more_when_their_group_was_written_meanwhile() {
        let (stores, refusals) = ContendedStore::stores(Group::KIND);
        let groups = EntityStores::open(&stores, &Policies::permitting_all()).unwrap().groups;
        let system = SecurityContext::system();
        let bob = ActorId::User(UserId::new());
        let session = SessionId::new();
        let name =
            ScopedName::new("participants", Scope::SessionScope { session_id: session }).unwrap();
        let participants = Group {
            id: GroupId::of_session(session),
            ..Group::team(name, ActorId::User(UserId::new()))
        };
        keep_participants(&unannounced(&groups), participants.clone()).await.expect("made");

        refusals.store(1, Ordering::SeqCst);
        keep_participants(
            &unannounced(&groups),
            Group { members: vec![bob], ..participants.clone() },
        )
        .await
        .expect("set once more");
        assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
        assert_eq!(groups.get(&system, participants.id).await.unwrap().members, [bob]);
    }

    /// Issue 500: a group made meanwhile elsewhere is read again instead of failing. The other
    /// writer made it as it was to be made, so this does not show its members set on it.
    #[tokio::test]
    async fn the_participants_follow_when_their_group_was_made_meanwhile() {
        let (stores, refusals) = ContendedStore::stores(Group::KIND);
        let groups = EntityStores::open(&stores, &Policies::permitting_all()).unwrap().groups;
        let system = SecurityContext::system();
        let bob = ActorId::User(UserId::new());
        let session = SessionId::new();
        let name =
            ScopedName::new("participants", Scope::SessionScope { session_id: session }).unwrap();
        let participants = Group {
            id: GroupId::of_session(session),
            members: vec![bob],
            ..Group::team(name, ActorId::User(UserId::new()))
        };

        refusals.store(1, Ordering::SeqCst);
        keep_participants(&unannounced(&groups), participants.clone()).await.expect("read again");
        assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
        assert_eq!(groups.get(&system, participants.id).await.unwrap().members, [bob]);
    }

    /// The controller of `session`, kept in `stores`, the group of its participants in `groups`.
    fn session_controller(
        session: Session,
        stores: &EntityStores,
        groups: &Arc<dyn EntityStore<Group>>,
    ) -> SessionController {
        let named = Arc::new(GroupManager::permitting(stores, Arc::new(())));
        let participants = participant_groups(groups);
        let sessions =
            Lifecycle::permitting(&stores.sessions, Arc::new(()))
                .with_part(Arc::<ParticipantGroups>::clone(&participants));
        SessionController::new(sessions.live(session, named), participants)
    }

    /// The groups of participants kept in `groups`.
    fn participant_groups(groups: &Arc<dyn EntityStore<Group>>) -> Arc<ParticipantGroups> {
        Arc::new(ParticipantGroups::new(&Arc::new(unannounced(groups))))
    }

    /// Issue 679: one removed from a session is removed only once its group lets them go, so that a
    /// group that cannot be written fails the removal rather than leaving them what it grants;
    /// one added whose group cannot be written joins it with the next change of the participants.
    #[tokio::test]
    async fn a_removal_is_stored_only_once_the_group_lets_go() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let system = SecurityContext::system();
        // The session's document alone: what is tested is how its controller stores a change.
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let controller = session_controller(session.clone(), &stores, &groups);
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

    /// Issue 679: a rollback of taking someone in lets them go from the group first only where it
    /// takes them out - one listed before stays in it -, and fails where the group cannot be
    /// written, leaving them in the session and the group.
    #[tokio::test]
    async fn a_rollback_lets_go_from_the_group_only_whom_it_takes_out() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let system = SecurityContext::system();
        // The session's document alone: what is tested is how its controller stores a change.
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let controller = session_controller(session.clone(), &stores, &groups);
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

    /// Issue 679: one removed from a channel is let go from its group first, as from a session's:
    /// a group that cannot be written refuses the removal, and a rollback of taking someone in lets
    /// go from the group only whom it takes out.
    #[tokio::test]
    async fn a_channel_lets_go_from_its_group_first() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let system = SecurityContext::system();
        // The channel's document alone: what is tested is how its controller stores a change.
        let mut channel = bare_channel(SessionId::new());
        stores.channels.create(&system, &mut channel).await.unwrap();
        let policies = Policies::permitting_all();
        let named = Arc::new(GroupManager::permitting(&stores, Arc::new(())));
        let participants = participant_groups(&groups);
        let channels =
            Lifecycle::permitting(&stores.channels, Arc::new(()))
                .with_part(Arc::<ParticipantGroups>::clone(&participants));
        let document = channels.live(channel.clone(), named);
        let confidentiality = Arc::clone(policies.confidentiality());
        let controller = ChannelController::new(document, confidentiality, participants);
        let bob = ActorId::User(UserId::new());
        controller.add_participant(&system, Participant::of(bob).unwrap()).await.unwrap();
        let listed_before = controller.add_participant(&system, Participant::of(bob).unwrap());
        let listed_before = listed_before.await.unwrap();

        controller.roll_back_participant_addition(bob, &listed_before).await.unwrap();
        failing.writes_fail.store(true, Ordering::SeqCst);
        let refused = controller.remove_participant(&system, bob, bob).await;
        failing.writes_fail.store(false, Ordering::SeqCst);

        let group = stores.groups.get(&system, GroupId::of_channel(channel.id)).await.unwrap();
        assert!(refused.is_err(), "the group not written, nor is the removal");
        let stored = stores.channels.get(&system, channel.id).await.unwrap();
        assert!(stored.lists(bob) && group.has_member(bob), "bob stays, in both");
    }

    /// Issue 679: who is let go from the group of participants first is put back where the
    /// removal fails, and the removal is not carried out where the group cannot be written; nothing
    /// else of the group changes - one who joined it meanwhile stays -, and a group that is not
    /// there is not made.
    #[tokio::test]
    async fn the_group_lets_go_first_and_takes_back_what_fails() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let participants = participant_groups(&groups);
        let system = SecurityContext::system();
        let alice = ActorId::User(UserId::new());
        let bob = ActorId::User(UserId::new());
        let carol = ActorId::User(UserId::new());
        let mut session = bare_session(SessionId::new());
        session.participants = vec![Participant::of(alice).unwrap(), Participant::of(bob).unwrap()];
        let mut group = Group::of_session(&session);
        stores.groups.create(&system, &mut group).await.unwrap();
        let members = || async { stores.groups.get(&system, group.id).await.unwrap().members };
        let failed = || async { Err::<(), _>(StoreError::Backend("failing".to_string())) };

        let undone = participants.removing(group.id, bob, failed()).await;
        let after_undone = members().await;
        failing.writes_fail.store(true, Ordering::SeqCst);
        let carried_out = AtomicBool::new(false);
        let refused = participants.removing(group.id, bob, async {
            carried_out.store(true, Ordering::SeqCst);
            Ok(())
        });
        let refused = refused.await;
        failing.writes_fail.store(false, Ordering::SeqCst);
        let meanwhile = async {
            let mut joined = stores.groups.get(&system, group.id).await?;
            joined.members.push(carol);
            stores.groups.update(&system, &mut joined).await
        };
        participants.removing(group.id, bob, meanwhile).await.unwrap();
        let elsewhere = bare_session(SessionId::new());
        participants
            .removing(GroupId::of_session(elsewhere.id), bob, async { Ok(()) })
            .await
            .unwrap();

        assert!(undone.is_err(), "the removal failed");
        assert_eq!(after_undone, [alice, bob], "bob back where the removal failed");
        assert!(refused.is_err() && !carried_out.load(Ordering::SeqCst), "not without the group");
        assert_eq!(members().await, [alice, carol], "bob let go, carol joined meanwhile");
        let made = stores.groups.get(&system, GroupId::of_session(elsewhere.id)).await;
        assert!(matches!(made, Err(StoreError::NotFound { .. })), "a group not there is not made");
    }

    /// The groups of the participants of a session and its channels go and come back with it all
    /// or none, as its dependent part.
    ///
    /// One that fails takes back those done before it, so that a session still there, or left
    /// deleted, has them as it has itself.
    #[tokio::test]
    async fn the_participants_go_and_come_back_all_or_none() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let failing_groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let part = participant_groups(&failing_groups);
        let system = SecurityContext::system();
        let owner = ActorId::User(UserId::new());
        let session = bare_session(SessionId::new());
        let session_id = session.id;
        let participants = |id: GroupId, scope: Scope| Group {
            id,
            ..Group::team(ScopedName::new("participants", scope).unwrap(), owner)
        };
        let of_session =
            participants(GroupId::of_session(session_id), Scope::SessionScope { session_id });
        let of_channel = |channel_id: ChannelId| {
            let scope = Scope::ChannelScope { session_id, channel_id };
            participants(GroupId::of_channel(channel_id), scope)
        };
        let (main, side) = (of_channel(ChannelId::new()), of_channel(ChannelId::new()));
        let groups = [&of_session, &main, &side];
        for group in groups {
            keep_participants(&unannounced(&stores.groups), group.clone()).await.unwrap();
        }
        let there = async |id: GroupId| stores.groups.get(&system, id).await.is_ok();
        let how_many_there = async || {
            let mut count = 0;
            for group in groups {
                count += usize::from(there(group.id).await);
            }
            count
        };

        let removal = Removal::now(owner);
        failing.passing.store(2, Ordering::SeqCst);
        part.delete(&session, &removal).await.expect_err("the third fails");
        assert_eq!(how_many_there().await, 3, "none is deleted: those before are restored again");

        failing.passing.store(usize::MAX, Ordering::SeqCst);
        part.delete(&session, &removal).await.expect("all deleted");
        assert_eq!(how_many_there().await, 0);
        let marked = stores.groups.get_deleted(&system, of_session.id).await.unwrap().removal;
        assert_eq!(marked, removal, "with the mark of what holds them, in the kernel's name");

        failing.passing.store(2, Ordering::SeqCst);
        part.restore(&session, &removal).await.expect_err("the third fails");
        assert_eq!(how_many_there().await, 0, "none is restored: those before are deleted again");

        failing.passing.store(usize::MAX, Ordering::SeqCst);
        part.restore(&session, &removal).await.expect("all restored");
        assert_eq!(how_many_there().await, 3);
    }
}
