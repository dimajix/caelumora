//! `GroupManager`: making, deleting, restoring and purging teams, and handing out their
//! controllers.
//!
//! The attributes of a team are changed by its controller (`TeamController`). The groups of
//! participants and members go with their session, channel or project by the same lifecycle, as
//! their dependent parts (`ParticipantGroups`).
//!
//! It tells of the groups an access list names what the writing of a document asks (`NamedGroups`).

use super::{GroupError, GroupResult, GroupSpec, TeamController};
use async_trait::async_trait;
use caelumora_domain::event::EventPublisher;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::removal::Removal;
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_domain::value::name::ScopedName;
use caelumora_entity::document::{NamedGroups, NamedUsers, StoredDocument};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_security::{AccessPolicy, Policies, SecurityContext};
use caelumora_store::Deleted;
use std::fmt;
use std::sync::Arc;
use tracing::info;

/// The one maker of teams, by the one lifecycle of groups; it hands out the teams' controllers.
pub struct GroupManager {
    /// The lifecycle of groups: each made, deleted, restored and purged by it, announced as each is
    /// (issue 593) - the one there is.
    groups: Arc<Lifecycle<Group>>,
    /// The users, asked whether each member a team is given exists.
    users: Arc<dyn NamedUsers>,
    /// Where a change of a team is announced.
    events: Arc<dyn EventPublisher>,
    /// Asked whether a team may be changed ahead of the store, by its controller.
    access_policy: Arc<dyn AccessPolicy>,
}

impl fmt::Debug for GroupManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupManager").finish_non_exhaustive()
    }
}

impl GroupManager {
    /// The manager of the groups `groups` keeps, a change of a team announced on `events`.
    ///
    /// `users` tells whether a member a team is given exists. `policies` are asked by a team's
    /// controller where it asks ahead of the store.
    pub fn new(
        groups: Arc<Lifecycle<Group>>,
        users: Arc<dyn NamedUsers>,
        events: Arc<dyn EventPublisher>,
        policies: &Policies,
    ) -> Self {
        Self { groups, users, events, access_policy: Arc::clone(policies.access_policy()) }
    }

    /// The controller of team `id`, handed to `ctx` only if it reaches the team, read and cleared
    /// for as the views reach it.
    ///
    /// It is made anew at every hand-out, since nothing of a team is live. Whoever changes the team
    /// through it is asked as they do.
    ///
    /// # Errors
    /// `NotFound` if there is no such group, and equally if `ctx` does not reach it; `NotATeam`
    /// for a group that is no team, which changes with what it belongs to; whatever else the store
    /// reports.
    pub async fn controller(
        self: &Arc<Self>,
        ctx: &SecurityContext,
        id: GroupId,
    ) -> GroupResult<TeamController> {
        let store = self.groups.store();
        let team = store.get(ctx, id).await?;
        if !team.is_team() {
            return Err(GroupError::NotATeam(id));
        }
        let document = StoredDocument::new(
            &team,
            Arc::clone(store),
            Arc::<Self>::clone(self),
            Arc::clone(&self.access_policy),
            Arc::clone(&self.events),
        );
        Ok(TeamController::new(document, Arc::clone(&self.users)))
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

/// The groups an access list names, as their owner tells of them.
///
/// A group is readable by whom its store lets read it (`GetGroup`). It is gone once its store keeps
/// none, neither there nor deleted, looked for in the kernel's name (`EntityStore::get_kept`).
/// There is one in the instance, which the writing of every document asks, the plugins' too
/// (`KernelBuilder::named_groups`).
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
    use caelumora_store::documents::Document;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::{EntityStores, Persistence, PersistenceBackend};
    use serde_json::Value;

    /// A group is gone once its store keeps none, not while it is there or deleted, since it comes
    /// back with what it belongs to; one whose being gone cannot be told, as its document cannot be
    /// read, is told as the store's error; a group is readable by whom the store lets read it, not
    /// one deleted or never made.
    #[tokio::test]
    async fn a_group_is_gone_once_its_store_keeps_none() {
        let memory = Arc::new(MemoryStore::new());
        let stores = Persistence::over(Arc::<MemoryStore>::clone(&memory)).unwrap();
        let stores = EntityStores::open(&stores, &Policies::permitting_all()).unwrap();
        let manager = GroupManager::permitting(&stores, Arc::new(()));
        let groups = stores.groups;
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
