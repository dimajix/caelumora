//! `GroupManager`: making, deleting, restoring and purging teams (issue 286), whose attributes
//! their controllers change (`TeamController`, issue 677); the groups of participants and members
//! go with their session, channel or project by the same lifecycle, as their companions
//! (`ParticipantGroups`, issues 348, 467, 639), which it makes once and hands to the lifecycles and
//! the documents of those kinds alike (`participant_groups`). It tells of the groups an access
//! list names what the writing of a document asks (`NamedGroups`).

use super::participants::ParticipantGroups;
use super::{GroupError, GroupResult, GroupSpec};
use async_trait::async_trait;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::removal::Removal;
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_domain::value::name::ScopedName;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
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

/// The groups an access list names, as their owner tells of them: readable by whom their store lets
/// read them (`GetGroup`), and gone once their store keeps none - neither there nor deleted -,
/// looked for in the kernel's name (`EntityStore::get_kept`). The one of the instance, which the
/// writing of every document asks, the plugins' too (`KernelBuilder::named_groups`).
#[async_trait]
impl NamedGroups for GroupManager {
    async fn readable(&self, ctx: &SecurityContext, id: GroupId) -> StoreResult<bool> {
        Ok(self.groups.store().get(ctx, id).await.optional()?.is_some())
    }

    async fn is_gone(&self, id: GroupId) -> StoreResult<bool> {
        Ok(self.groups.store().get_kept(&SecurityContext::system(), id).await?.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::user::UserId;
    use caelumora_security::Policies;
    use caelumora_store::documents::Document;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::{EntityStores, Persistence, PersistenceBackend};
    use serde_json::Value;

    /// Issue 347: a group is gone once its store keeps none - not while it is there or deleted,
    /// since it comes back with what it belongs to -, and one whose being gone cannot be told, as
    /// its document cannot be read, is told as the store's error; a group is readable by whom the
    /// store lets read it, not one deleted or never made.
    #[tokio::test]
    async fn a_group_is_gone_once_its_store_keeps_none() {
        let memory = Arc::new(MemoryStore::new());
        let stores = Persistence::over(Arc::<MemoryStore>::clone(&memory)).unwrap();
        let groups = EntityStores::open(&stores, &Policies::permitting_all()).unwrap().groups;
        let manager = GroupManager::permitting(&groups, Arc::new(()));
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

        assert!(!manager.is_gone(there.id).await.unwrap(), "there");
        assert!(!manager.is_gone(deleted.id).await.unwrap(), "deleted, it may come back");
        assert!(manager.is_gone(purged.id).await.unwrap(), "purged");
        assert!(manager.is_gone(GroupId::new()).await.unwrap(), "never made");
        assert!(manager.is_gone(unreadable.id).await.is_err(), "not to be told");

        assert!(manager.readable(&system, there.id).await.unwrap(), "there");
        assert!(!manager.readable(&system, deleted.id).await.unwrap(), "deleted");
        assert!(!manager.readable(&system, GroupId::new()).await.unwrap(), "never made");
    }
}
