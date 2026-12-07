//! Groups in the kernel (issues 286, 304): the teams users make, and the groups that sessions,
//! channels and projects keep of who belongs to them.
//!
//! The participants of a session or a channel are a group an access list names - the session's and
//! the channel's own, a workspace attached to the session, an artifact published in the channel.
//! Its one writer is what changes the participants: the lifecycles of sessions and channels as they
//! make one (`ParticipantGroups`, their companion, issue 639), and the same companion as someone
//! joins or leaves, following every change of the document (`Companion::follow`, issue 677). The
//! group is written in the kernel's name after the change of the participants it follows, which is
//! the act that was permitted - but for who is let go, whom it lets go first
//! (`ParticipantGroups::removing`, issue 679); it is derived anew from the participants each time,
//! so that a write that failed is corrected by the next change of the participants. The group goes
//! and comes back with its session or channel, not with what lies in its scope (issue 348): it is a
//! companion of the session's or the channel's lifecycle (`ParticipantGroups`, issue 639), made,
//! deleted, restored and purged with it in the kernel's name and announced as a team, so that a
//! session or channel that is there has its group there, too. The members of a project are a group
//! kept the same way, with the project (issue 467), but for who leaves, whom it lets go after the
//! project is stored.
//!
//! A team is made by the `GroupManager` and changed by its controller (`TeamController`, issue
//! 677), which leave the permissions to the store - who reads, changes and deletes a group is the
//! policy's (`GetGroup`, `UpdateGroup`, `DeleteGroup`); the participants of a session or channel
//! are not changed by hand at all.
//! Reading groups is the views' (`view::GroupView`).
//!
//! Whoever names a group in an access list must be able to read it
//! (`require_nameable`): naming one grants its members something, and nobody
//! grants what they cannot tell to whom. An entry naming a group that is
//! gone stays until the list is stored again, which drops it
//! (`prune_gone_groups`, issue 347).

mod manager;
mod participants;
mod spec;

pub use manager::GroupManager;
pub(crate) use participants::ParticipantGroups;
pub use spec::GroupSpec;

use crate::lifecycle::Lifecycle;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::security::{AclEntry, Subject};
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::user::{User, UserId};
use caelumora_domain::value::ValueError;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use tracing::{debug, warn};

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

/// Whether `ctx` may name every group among `entries` that `before` does
/// not name already: it reads the group (`GetGroup`, asked by the store).
/// What a list named before stays, so that its owner keeps a list they
/// change, whoever named a group in it.
///
/// # Errors
/// `StoreError::Validation` naming the first group `ctx` may not read, or
/// whatever else the store reports.
pub async fn require_nameable(
    store: &dyn EntityStore<Group>,
    ctx: &SecurityContext,
    before: &[AclEntry],
    entries: &[AclEntry],
) -> StoreResult<()> {
    for entry in entries {
        let Subject::Group(group) = entry.subject else { continue };
        if before.iter().any(|named| named.subject == entry.subject) {
            continue;
        }
        if store.get(ctx, group).await.optional()?.is_none() {
            return Err(StoreError::Validation(format!(
                "an access list names group {group}, which you cannot read"
            )));
        }
    }
    Ok(())
}

/// `members`, each once in the order given, where each is a user who exists, read in the kernel's
/// name. The caller asks first whether the change of what they become members of - a team, a
/// project - is permitted (issue 312): who may not learns nothing of who exists.
///
/// # Errors
/// `unknown` of the first who does not exist, or whatever the store reports.
pub(crate) async fn existing_users<E: From<StoreError>>(
    users: &dyn EntityStore<User>,
    members: &[UserId],
    unknown: impl FnOnce(UserId) -> E,
) -> Result<Vec<UserId>, E> {
    let system = SecurityContext::system();
    let mut existing = Vec::with_capacity(members.len());
    for member in members {
        if users.get(&system, *member).await.optional()?.is_none() {
            return Err(unknown(*member));
        }
        if !existing.contains(member) {
            existing.push(*member);
        }
    }
    Ok(existing)
}

/// Drops from `lists` - the access lists of one entity - the entries that name a group which is
/// gone (issue 347): purged, neither there nor deleted, as the kernel finds it. Called wherever
/// such an entity is stored, so that an entry for a session long purged goes as the list is next
/// written, not as the group is purged: that would have to find every list naming it, of every
/// kind. A deleted group comes back with what it belongs to and keeps its entries, and so does one
/// that cannot be looked up: an entry is dropped only for certain.
pub async fn prune_gone_groups<'a>(
    store: &dyn EntityStore<Group>,
    lists: impl IntoIterator<Item = &'a mut Vec<AclEntry>>,
) {
    let mut lists: Vec<&mut Vec<AclEntry>> = lists.into_iter().collect();
    let mut named = Vec::new();
    for entry in lists.iter().flat_map(|list| list.iter()) {
        match entry.subject {
            Subject::Group(group) if !named.contains(&group) => named.push(group),
            _ => {}
        }
    }
    let mut gone = Vec::new();
    for group in named {
        if is_gone(store, group).await {
            gone.push(group);
        }
    }
    if gone.is_empty() {
        return;
    }
    for list in &mut lists {
        list.retain(
            |entry| !matches!(entry.subject, Subject::Group(group) if gone.contains(&group)),
        );
    }
    debug!(groups = ?gone, "Entries naming groups that are gone dropped from an access list");
}

/// Whether group `id` is neither there nor deleted, looked for in the kernel's name; `false` if
/// that cannot be told.
async fn is_gone(store: &dyn EntityStore<Group>, id: GroupId) -> bool {
    let system = SecurityContext::system();
    let found = match store.get(&system, id).await.optional() {
        Ok(None) => {
            store.get_deleted(&system, id).await.optional().map(|deleted| deleted.is_some())
        }
        there => there.map(|live| live.is_some()),
    };
    found.map(|found| !found).unwrap_or_else(|e| {
        warn!(group = %id, "Cannot tell whether group is gone; the entries naming it stay: {e}");
        false
    })
}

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
    use crate::controller::{ChannelController, SessionController};
    use crate::lifecycle::Companion;
    use crate::lifecycle::Lifecycle;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::channel::{ChannelId, Participant};
    use caelumora_domain::group::GroupField;
    use caelumora_domain::query::{Page, Query};
    use caelumora_domain::removal::{Removal, RemovalId};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{Grant, SecurityAttributes};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::Stored;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_security::{AllowAllPolicy, Policies};
    use caelumora_store::documents::Document;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::testing::ContendedStore;
    use caelumora_store::{Deleted, EntityStores, Persistence, PersistenceBackend};
    use serde_json::Value;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// The lifecycle of the groups `groups` keeps, announcing nothing.
    fn unannounced(groups: &Arc<dyn EntityStore<Group>>) -> Lifecycle<Group> {
        Lifecycle::new(groups, Arc::new(()), Arc::new(AllowAllPolicy::new()))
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

    /// Issue 679: one removed from a session is removed only once its group lets them go, so that a
    /// group that cannot be written fails the removal rather than leaving them what it grants;
    /// one added whose group cannot be written joins it with the next change of the participants.
    #[tokio::test]
    async fn a_removal_is_stored_only_once_the_group_lets_go() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let manager = GroupManager::new(Arc::new(unannounced(&groups)));
        let system = SecurityContext::system();
        // The session's document alone: what is tested is how its controller stores a change.
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let policy = Arc::new(AllowAllPolicy::new());
        let participants = manager.participant_groups();
        let controller =
            SessionController::new(session.clone(), Arc::new(()), &stores, policy, participants);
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
        let manager = GroupManager::new(Arc::new(unannounced(&groups)));
        let system = SecurityContext::system();
        // The session's document alone: what is tested is how its controller stores a change.
        let mut session = bare_session(SessionId::new());
        stores.sessions.create(&system, &mut session).await.unwrap();
        let policy = Arc::new(AllowAllPolicy::new());
        let participants = manager.participant_groups();
        let controller =
            SessionController::new(session.clone(), Arc::new(()), &stores, policy, participants);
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
        let manager = GroupManager::new(Arc::new(unannounced(&groups)));
        let system = SecurityContext::system();
        // The channel's document alone: what is tested is how its controller stores a change.
        let mut channel = bare_channel(SessionId::new());
        stores.channels.create(&system, &mut channel).await.unwrap();
        let policies = Policies::permitting_all();
        let participants = manager.participant_groups();
        let controller =
            ChannelController::new(channel.clone(), Arc::new(()), &stores, &policies, participants);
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
        let manager = GroupManager::new(Arc::new(unannounced(&groups)));
        let participants = manager.participant_groups();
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

        let undone = participants.removing(&session, bob, failed()).await;
        let after_undone = members().await;
        failing.writes_fail.store(true, Ordering::SeqCst);
        let carried_out = AtomicBool::new(false);
        let refused = participants.removing(&session, bob, async {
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
        participants.removing(&session, bob, meanwhile).await.unwrap();
        let elsewhere = bare_session(SessionId::new());
        participants.removing(&elsewhere, bob, async { Ok(()) }).await.unwrap();

        assert!(undone.is_err(), "the removal failed");
        assert_eq!(after_undone, [alice, bob], "bob back where the removal failed");
        assert!(refused.is_err() && !carried_out.load(Ordering::SeqCst), "not without the group");
        assert_eq!(members().await, [alice, carol], "bob let go, carol joined meanwhile");
        let made = stores.groups.get(&system, GroupId::of_session(elsewhere.id)).await;
        assert!(matches!(made, Err(StoreError::NotFound { .. })), "a group not there is not made");
    }

    /// Issues 348, 639: the groups of the participants of a session and its channels go and come
    /// back with it all or none, as its companion: one that fails takes back those done before it,
    /// so that a session still there, or left deleted, has them as it has itself.
    #[tokio::test]
    async fn the_participants_go_and_come_back_all_or_none() {
        let stores =
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap();
        let failing = Arc::new(Failing::on(&stores.groups));
        let failing_groups: Arc<dyn EntityStore<Group>> = Arc::<Failing>::clone(&failing);
        let companion = ParticipantGroups::new(&Arc::new(unannounced(&failing_groups)));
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
        companion.delete(&session, &removal).await.expect_err("the third fails");
        assert_eq!(how_many_there().await, 3, "none is deleted: those before are restored again");

        failing.passing.store(usize::MAX, Ordering::SeqCst);
        companion.delete(&session, &removal).await.expect("all deleted");
        assert_eq!(how_many_there().await, 0);
        let marked = stores.groups.get_deleted(&system, of_session.id).await.unwrap().removal;
        assert_eq!(marked, removal, "with the mark of what holds them, in the kernel's name");

        failing.passing.store(2, Ordering::SeqCst);
        companion.restore(&session, &removal).await.expect_err("the third fails");
        assert_eq!(how_many_there().await, 0, "none is restored: those before are deleted again");

        failing.passing.store(usize::MAX, Ordering::SeqCst);
        companion.restore(&session, &removal).await.expect("all restored");
        assert_eq!(how_many_there().await, 3);
    }

    #[tokio::test]
    async fn only_the_entries_naming_a_group_known_to_be_gone_are_dropped() {
        let memory = Arc::new(MemoryStore::new());
        let stores = Persistence::over(Arc::<MemoryStore>::clone(&memory)).unwrap();
        let groups = EntityStores::open(&stores, &Policies::permitting_all()).unwrap().groups;
        let system = SecurityContext::system();
        let owner = UserId::new();
        let team = |name: &str| {
            Group::team(
                ScopedName::new(name, Scope::UserScope { user_id: owner }).unwrap(),
                ActorId::User(owner),
            )
        };
        let mut there = team("there");
        let mut deleted = team("deleted");
        let mut purged = team("purged");
        let mut unreadable = team("unreadable");
        for group in [&mut there, &mut deleted, &mut purged, &mut unreadable] {
            groups.create(&system, group).await.unwrap();
        }
        groups.delete(&system, deleted.id, &Removal::now(system.caller_id)).await.unwrap();
        groups.delete(&system, purged.id, &Removal::now(system.caller_id)).await.unwrap();
        groups.purge(&system, purged.id).await.unwrap();
        // Kept as something that is no group, past the store.
        let storage = memory
            .documents(Group::KIND, |_| Err(StoreError::Backend("not read".to_string())))
            .unwrap();
        storage
            .replace(
                Document {
                    id: unreadable.id.into(),
                    revision: unreadable.record.revision().next(),
                    name: None,
                    removal_id: None,
                    security_attributes: SecurityAttributes::systems(),
                    body: Value::from("not a group"),
                },
                unreadable.record.revision(),
            )
            .await
            .unwrap();

        let entry =
            |group: &Group| AclEntry { subject: Subject::Group(group.id), grant: Grant::Read };
        let everyone = AclEntry { subject: Subject::Everyone, grant: Grant::Read };
        let mut acl =
            vec![entry(&there), entry(&deleted), entry(&purged), entry(&unreadable), everyone];
        let mut of_version = vec![entry(&purged)];
        prune_gone_groups(groups.as_ref(), [&mut acl, &mut of_version]).await;
        assert_eq!(acl, [entry(&there), entry(&deleted), entry(&unreadable), everyone], "the one purged alone: deleted, it may come back, and one that cannot be read may be there");
        assert!(of_version.is_empty(), "from every list given");
    }
}
