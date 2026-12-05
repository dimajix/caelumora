//! `GroupManager`: making, changing, deleting, restoring and purging teams, and making, deleting,
//! restoring and purging the groups of participants and members with their session, channel or
//! project (issues 286, 348, 467).

use super::{existing_users, keep_participants};
use super::{GroupError, GroupResult, GroupSpec};
use crate::event::EventBus;
use crate::lifecycle::Lifecycle;
use caelumora_domain::actor::ActorId;
use caelumora_domain::event::{Announcing, GlobalEvent};
use caelumora_domain::group::{Group, GroupField, GroupId, GroupUpdateEvent};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::Subject;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_domain::user::{User, UserId};
use caelumora_domain::value::name::{Name, Named, ScopedName};
use caelumora_security::{AccessPolicy, ActionType, Enforcement, SecurityContext};
use caelumora_store::{Deleted, EntityStore, EntityStores};
use std::fmt;
use std::sync::Arc;
use tracing::{info, warn};

/// The one writer of teams (issue 286), and what makes, deletes, restores and purges the groups
/// of the participants of a session or channel, and of the members of a project, with it (issues
/// 348, 467).
pub struct GroupManager {
    users: Arc<dyn EntityStore<User>>,
    /// The lifecycle of groups: each made, deleted, restored and purged by it, announced as each is
    /// (issue 593) - the one there is, which the controllers of sessions, channels and projects are
    /// given too, so that the groups of their participants follow them.
    groups: Arc<Lifecycle<Group>>,
    /// Asked where the manager asks before the store does (issue 312).
    access_policy: Arc<dyn AccessPolicy>,
    events: Arc<EventBus>,
}

impl fmt::Debug for GroupManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupManager").finish_non_exhaustive()
    }
}

impl GroupManager {
    /// The manager of the groups `groups` keeps, their members' records read from `stores`,
    /// announced on `events` and asked by `access_policy`.
    pub(crate) fn new(
        groups: Arc<Lifecycle<Group>>,
        stores: &EntityStores,
        events: Arc<EventBus>,
        access_policy: Arc<dyn AccessPolicy>,
    ) -> Self {
        Self { users: Arc::clone(&stores.users), groups, access_policy, events }
    }

    /// Makes the team `spec` asks for, of the user `ctx` acts for - in the global scope or their
    /// own -, with nobody in it yet (`CreateGroup`).
    ///
    /// # Errors
    /// `Invalid` for a name that does not fit, or a `StoreError` - `PermissionDenied` for who may
    /// make none (`owner_of_new`, issue 641), `NameTaken`, and `Validation` for a scope a team does
    /// not lie in.
    pub async fn create(&self, ctx: &SecurityContext, spec: GroupSpec) -> GroupResult<Group> {
        let owner = self.groups.store().owner_of_new(ctx)?;
        let GroupSpec { name, scope } = spec;
        let mut group = Group::team(ScopedName::new(&name, scope)?, owner);
        self.groups.create(ctx, &mut group).await?;
        info!(group = %group.id, by = %ctx.caller_id, "Group created");
        Ok(group)
    }

    /// Renames team `id` on behalf of `ctx` (`UpdateGroup`), announced as every kind's rename is
    /// (`EntityChange::Renamed`, issue 638).
    ///
    /// # Errors
    /// `Invalid` if `name` is no name, otherwise as [`Self::update`] - `NameTaken` among it.
    pub async fn rename(
        &self,
        ctx: &SecurityContext,
        id: GroupId,
        name: &str,
    ) -> GroupResult<Group> {
        self.update(ctx, id, TeamChange::Renamed(Name::new(name)?)).await
    }

    /// Makes `members` the members of team `id`, on behalf of `ctx`
    /// (`UpdateGroup`): who is no longer among them no longer reads what was
    /// shared with it.
    ///
    /// # Errors
    /// `UnknownMember` for a user that does not exist, otherwise as
    /// [`Self::update`].
    pub async fn set_members(
        &self,
        ctx: &SecurityContext,
        id: GroupId,
        members: Vec<UserId>,
    ) -> GroupResult<Group> {
        self.update(ctx, id, TeamChange::Members(members)).await
    }

    /// Applies `change` to team `id` on behalf of `ctx` - its new name, or its new members: stored,
    /// which is where the permission is checked (`UpdateGroup`), then announced to whoever reads
    /// it, before and after. Whether the new members exist is asked of others, in the
    /// kernel's name, so changing the team is asked before (issue 312): who may not change it
    /// learns nothing of who exists. Written meanwhile elsewhere, the team is read again and
    /// changed once more (issue 492).
    ///
    /// # Errors
    /// `NotFound` if there is none the caller may read, `NotATeam` for a group that is no team,
    /// `UnknownMember` for a user that does not exist, or whatever the store reports.
    async fn update(
        &self,
        ctx: &SecurityContext,
        id: GroupId,
        change: TeamChange,
    ) -> GroupResult<Group> {
        let change = &change;
        let (mut told, group) = self
            .groups
            .store()
            .change(ctx, id, |mut group: Group| async move {
                if !group.is_team() {
                    return Err(GroupError::NotATeam(id));
                }
                let told: Vec<ActorId> = group.members.clone();
                match change {
                    TeamChange::Renamed(name) => group.rename(name.clone()),
                    TeamChange::Members(members) => {
                        self.access_policy
                            .require(
                                ctx,
                                ActionType::update(Group::KIND, &group.security_attributes),
                                StoreError::PermissionDenied,
                            )
                            .await?;
                        let users = self.users.as_ref();
                        let existing =
                            existing_users(users, members, GroupError::UnknownMember).await?;
                        group.members = existing.into_iter().map(ActorId::User).collect();
                    }
                }
                Ok((told, group))
            })
            .await?;
        // Who left is told too: they read it no longer once it is stored.
        told.retain(|actor| !group.has_member(*actor));
        let event = match change {
            TeamChange::Renamed(name) => GlobalEvent::renamed::<Group>(&id, name),
            TeamChange::Members(_) => {
                GlobalEvent::updated::<Group>(&id, &GroupUpdateEvent::MembersChanged)
            }
        };
        self.events.announce_also_to(event, &group, told.into_iter().map(Subject::Actor));
        info!(group = %id, by = %ctx.caller_id, "Group changed");
        Ok(group)
    }

    /// Deletes team `id` (`DeleteGroup`): marked, kept; who it was shared
    /// with through it reads it no longer. `false` if there was none the
    /// caller could see.
    ///
    /// # Errors
    /// `NotATeam` for a group that is no team, or whatever the store
    /// reports, `PermissionDenied` included.
    pub async fn delete(&self, ctx: &SecurityContext, id: GroupId) -> GroupResult<bool> {
        let Some(group) = self.groups.store().get(ctx, id).await.optional()? else {
            return Ok(false);
        };
        if !group.is_team() {
            return Err(GroupError::NotATeam(id));
        }
        if !self.groups.delete(ctx, &group, &Removal::now(ctx.caller_id)).await? {
            return Ok(false);
        }
        info!(group = %id, by = %ctx.caller_id, "Group deleted");
        Ok(true)
    }

    /// Takes the deletion of team `id` back (`Restore`). Returns the team
    /// as it is restored.
    ///
    /// # Errors
    /// `NotFound` if it is not deleted or not the caller's to restore,
    /// `NotATeam` for a group that is no team, which comes back with what
    /// it belongs to, or whatever else the store reports - `NameTaken`
    /// among it.
    pub async fn restore(&self, ctx: &SecurityContext, id: GroupId) -> GroupResult<Group> {
        let Deleted { entity: deleted, .. } = self.groups.store().get_deleted(ctx, id).await?;
        if !deleted.is_team() {
            return Err(GroupError::NotATeam(id));
        }
        let group = self.groups.restore(ctx, id).await?;
        info!(group = %id, by = %ctx.caller_id, "Group restored");
        Ok(group)
    }

    /// Removes the deleted team `id` for good (`Purge`, asked by the store).
    /// Announces nothing, as no purge does. `false` if there was nothing
    /// deleted the caller could see.
    ///
    /// # Errors
    /// `NotATeam` for a group that is no team, which goes with what it
    /// belongs to, `PermissionDenied`, or whatever the store reports.
    pub async fn purge(&self, ctx: &SecurityContext, id: GroupId) -> GroupResult<bool> {
        let Some(Deleted { entity: deleted, .. }) =
            self.groups.store().get_deleted(ctx, id).await.optional()?
        else {
            return Ok(false);
        };
        if !deleted.is_team() {
            return Err(GroupError::NotATeam(id));
        }
        let purged = self.groups.purge(ctx, id).await?;
        if purged {
            info!(group = %id, by = %ctx.caller_id, "Group purged");
        }
        Ok(purged)
    }
}

/// What the tests do with groups past the kernel's own API: the one lifecycle of groups, which a
/// test gives the controllers it makes itself (`ChannelRuntime::outside_a_session`).
#[cfg(any(test, feature = "test-support"))]
impl GroupManager {
    /// The lifecycle of groups, as the controllers of sessions, channels and projects are given it.
    pub(crate) fn lifecycle(&self) -> &Arc<Lifecycle<Group>> {
        &self.groups
    }
}

/// The groups of the participants of a session or a channel, and of the members of a session's own
/// project, which go and come back with it (issues 348, 467): written in the kernel's name by what
/// deletes and restores the session or channel - the act that was permitted -, as what changes its
/// participants writes them, and announced as a team is (issue 319). Never in the caller's: a
/// session or channel that is there has the group of its participants there as well, whatever the
/// caller may do with groups.
impl GroupManager {
    /// Stores `participants` as the group of the participants of a session or channel, or of the
    /// members of a project, in the kernel's name (`keep_participants`): made or restored, it is
    /// announced; that its members changed is not.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn keep_participants(&self, participants: Group) -> StoreResult<()> {
        keep_participants(&self.groups, participants).await
    }

    /// Takes the group of participants or members `id`, made a moment ago and not to be kept, back
    /// in the kernel's name - marked deleted and announced so, as its making was announced, then
    /// purged -, as what it was made for cannot be made after all. Nothing for none.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn discard_participants(&self, id: GroupId) -> StoreResult<()> {
        let system = SecurityContext::system();
        match self.groups.store().get(&system, id).await.optional()? {
            Some(group) => self.groups.discard(&group).await,
            None => Ok(()),
        }
    }

    /// Removes the group of participants or members `id` for good in the kernel's name, marked
    /// deleted first if it is not - as what it belongs to is purged, or its making is taken back.
    /// Announces nothing, as no purge does. `false` if there was none.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn purge_participants(&self, id: GroupId) -> StoreResult<bool> {
        self.groups.purge_for_good(id).await
    }

    /// Deletes the groups of the participants that lie in `holders` or within them - of a session,
    /// its channels and its own project's members (issue 467), or of a channel -, as what holds
    /// them is deleted, marked with `removal`, its mark (issue 469): all of them or, if one fails,
    /// none - those deleted before are restored again, so that what holds them, which is then
    /// kept, keeps its members. Each is announced as it is deleted, and restored as it is restored
    /// again (`Lifecycle`).
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn delete_participants(
        &self,
        holders: &[Scope],
        removal: &Removal,
    ) -> StoreResult<()> {
        let system = SecurityContext::system();
        let mut deleted: Vec<Group> = Vec::new();
        for group in self.groups.store().list(&system, &lying_in(holders)).await?.items {
            match self.groups.delete(&system, &group, removal).await {
                Ok(true) => deleted.push(group),
                // Deleted meanwhile by another - with a channel, say -: not this deletion's.
                Ok(false) => {}
                Err(e) => {
                    for group in &deleted {
                        if let Err(undo) = self.groups.restore(&system, group.id).await {
                            warn!(group = %group.id, "The group of participants could not be deleted and not be restored again: {undo}");
                        }
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Restores the groups of the participants that lie in `holders` or within them and carry
    /// `removal`, the mark of what holds them - deleted with it, not with a channel deleted before
    /// it (issue 469) -, as that is restored: all of them or, if one fails, none - those restored
    /// before are marked again with `removal`, so that they come back with what holds them once it
    /// is restored. Each is announced as it is restored, and deleted as it is marked again
    /// (`Lifecycle`).
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn restore_participants(
        &self,
        holders: &[Scope],
        removal: &Removal,
    ) -> StoreResult<()> {
        let system = SecurityContext::system();
        let mut restored = Vec::new();
        for group in self
            .groups
            .store()
            .list_deleted_with(&system, removal.id, &lying_in(holders))
            .await?
            .items
        {
            match self.groups.restore(&system, group.id).await {
                Ok(group) => restored.push(group),
                Err(e) => {
                    for group in &restored {
                        if let Err(undo) = self.groups.delete(&system, group, removal).await {
                            warn!(group = %group.id, "The group of participants could not be restored and not be deleted again: {undo}");
                        }
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

/// What lies in one of `holders` or within it.
fn lying_in(holders: &[Scope]) -> Query<GroupField> {
    Query::filtered(Filter::any_of(holders.iter().map(Filter::lying_within)))
}

/// What a change of a team is (`GroupManager::update`): its new name, or its new members.
enum TeamChange {
    Renamed(Name),
    Members(Vec<UserId>),
}
