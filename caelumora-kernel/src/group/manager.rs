//! `GroupManager`: making, deleting, restoring and purging teams (issue 286), whose attributes
//! their controllers change (`TeamController`, issue 677); the groups of participants and members
//! go with their session, channel or project by the same lifecycle, as their companions
//! (`ParticipantGroups`, issues 348, 467, 639), which it makes once and hands to the lifecycles and
//! the documents of those kinds alike (`participant_groups`).

use super::participants::ParticipantGroups;
use super::{GroupError, GroupResult, GroupSpec};
use crate::lifecycle::Lifecycle;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::removal::Removal;
use caelumora_domain::store::StoreResultExt;
use caelumora_domain::value::name::ScopedName;
use caelumora_security::SecurityContext;
use caelumora_store::Deleted;
use std::fmt;
use std::sync::Arc;
use tracing::info;

/// The one maker of teams (issue 286), holding the one lifecycle of groups and the companion by
/// which the groups of participants follow sessions, channels and projects.
pub struct GroupManager {
    /// The lifecycle of groups: each made, deleted, restored and purged by it, announced as each is
    /// (issue 593) - the one there is.
    groups: Arc<Lifecycle<Group>>,
    /// The companion by which the group of the participants of a session, a channel or a project
    /// follows it, made once (issues 639, 677): given to the lifecycles and the documents of those
    /// kinds alike (`participant_groups`).
    participant_groups: Arc<ParticipantGroups>,
}

impl fmt::Debug for GroupManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupManager").finish_non_exhaustive()
    }
}

impl GroupManager {
    /// The manager of the groups `groups` keeps, and of the companion by which the groups of
    /// participants follow sessions, channels and projects (issues 639, 677).
    pub(crate) fn new(groups: Arc<Lifecycle<Group>>) -> Self {
        Self { participant_groups: Arc::new(ParticipantGroups::new(&groups)), groups }
    }

    /// The companion by which the groups of participants follow what they belong to - a
    /// session's, a channel's, a project's members' -: the one their lifecycles and their
    /// documents are given, and by which the controllers of sessions and channels let someone go
    /// from the group first (`ParticipantGroups::removing`).
    pub(crate) fn participant_groups(&self) -> Arc<ParticipantGroups> {
        Arc::clone(&self.participant_groups)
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
