//! Groups: the teams users make, and the groups that sessions, channels and projects keep of who
//! belongs to them; and the service `groups` that makes their manager (`plugin`).
//!
//! The participants of a session or a channel are a group an access list names: the session's and
//! the channel's own, a workspace attached to the session, an artifact published in the channel.
//! Its one writer is what changes the participants. The lifecycles of sessions and channels make
//! one as they make the session or channel (`ParticipantGroups`, their dependent part). The same
//! part writes it as someone joins or leaves, following every change of the document
//! (`DependentPart::follow`). The group is written in the system's name after the change of the
//! participants it follows, which is the act that was permitted. The exception is whoever is let
//! go, whom it lets go first (`ParticipantGroups::removing`). It is derived from the participants
//! each time, so that a write that failed is corrected by the next change of the participants.
//!
//! The group goes and comes back with its session or channel, not with what lies in its scope: it
//! is a dependent part of the session's or the channel's lifecycle (`ParticipantGroups`). It is
//! made, deleted, restored and purged with it in the system's name and announced as a team, so that
//! a session or channel that is there has its group there, too. The members of a project are a
//! group kept the same way, with the project, but for whoever leaves, whom it lets go after the
//! project is stored.
//!
//! A team is made by the `GroupManager` and changed by its controller (`TeamController`), which
//! leave the permissions to the store: who reads, changes and deletes a group is the policy's
//! (`GetGroup`, `UpdateGroup`, `DeleteGroup`). The participants of a session or channel are not
//! changed by hand at all. Reading groups is the views'.
//!
//! Whoever names a group in an access list must be able to read it: naming one grants its members
//! something, and nobody grants what they cannot tell to whom. An entry naming a group that is gone
//! stays until the list is stored again, which drops it. Both are rules of the writing of a
//! document (`caelumora_entity::document`). Whether a group may be named and whether it is gone is
//! the groups' to tell, the `GroupManager`'s (`NamedGroups`).

mod controller;
mod manager;
mod participants;
pub mod plugin;
mod spec;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use controller::TeamController;
pub use manager::GroupManager;
pub use participants::ParticipantGroups;
pub use spec::GroupSpec;

use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::user::UserId;
use caelumora_domain::value::ValueError;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;

/// Why something asked of the groups failed.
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

/// The result of something asked of the groups.
pub type GroupResult<T> = Result<T, GroupError>;

/// Stores `participants` as the group of the participants of a session or channel, or of the
/// members of a project, in the system's name, by `groups`, the lifecycle of groups: its members
/// replace those stored, and the group is made if there is none yet, announced as it is made.
/// Called only while the session, channel or project is there, so a group found deleted is
/// restored first, announced as it is restored: it goes and comes back with it, but taking back a
/// deletion that failed may have failed, too. That its members changed is not announced: who joins
/// and leaves is, as they do. Written or made meanwhile elsewhere, the group is read again and the
/// members set once more.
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
    use crate::testing::FailingGroups;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::{ChannelId, Participant};
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::Stored;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_entity::lifecycle::DependentPart;
    use caelumora_entity::lifecycle::Lifecycle;
    use caelumora_security::Policies;
    use caelumora_store::testing::ContendedStore;
    use caelumora_store::{EntityStore, EntityStores, Persistence};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// The lifecycle of the groups `groups` keeps, announcing nothing.
    fn unannounced(groups: &Arc<dyn EntityStore<Group>>) -> Lifecycle<Group> {
        Lifecycle::permitting(groups, Arc::new(()))
    }

    #[tokio::test]
    async fn the_participants_follow_again_once_their_group_was_left_deleted() {
        let groups =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap().groups;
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
        let groups = EntityStores::open(&stores).unwrap().groups;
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
        let groups = EntityStores::open(&stores).unwrap().groups;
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

    /// Who is let go from the group of participants first is put back where the removal fails, and
    /// the removal is not carried out where the group cannot be written; nothing else of the group
    /// changes - one who joined it meanwhile stays -, and a group that is not there is not made.
    #[tokio::test]
    async fn the_group_lets_go_first_and_takes_back_what_fails() {
        let stores =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap();
        let failing = Arc::new(FailingGroups::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<FailingGroups>::clone(&failing);
        let participants = Arc::new(ParticipantGroups::permitting(&groups, Arc::new(())));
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
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap();
        let failing = Arc::new(FailingGroups::on(&stores.groups));
        let failing_groups: Arc<dyn EntityStore<Group>> = Arc::<FailingGroups>::clone(&failing);
        let part = ParticipantGroups::permitting(&failing_groups, Arc::new(()));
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
        assert_eq!(marked, removal, "with the mark of what holds them, in the system's name");

        failing.passing.store(2, Ordering::SeqCst);
        part.restore(&session, &removal).await.expect_err("the third fails");
        assert_eq!(how_many_there().await, 0, "none is restored: those before are deleted again");

        failing.passing.store(usize::MAX, Ordering::SeqCst);
        part.restore(&session, &removal).await.expect("all restored");
        assert_eq!(how_many_there().await, 3);
    }
}
