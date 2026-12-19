//! The one maker of skills (issue 22): it makes, deletes, restores and purges them - stored
//! first, then announced -, and hands out their controllers, which change them
//! (`SkillController`, issue 677). Reading them is the views' (`view::SkillView`). Those of a
//! session's scope go with the session (`scoped`), by the lifecycle the manager holds.
//!
//! A skill belongs to whoever it is made for - the principal of the context
//! it is made in, a user, or the system for the seed's - and lies in the
//! global scope, its owner's or a session's. Who may read, change and use
//! it is the policy's; that its owner is cleared for its classification is
//! asked here, as for a workspace, so that nobody writes what they could
//! not read. A skill named by its id is reached by the store, as the views
//! reach it: read and cleared for (issues 312, 322).

use crate::controller::{require_classification, SkillController};
use crate::extension::SkillResult;
use crate::skill::{Skill, SkillBody, SkillId};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::EventPublisher;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::store::StoreResultExt;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_entity::document::{NamedGroups, StoredDocument};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_kernel::event::EventBus;
use caelumora_security::Policies;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::fmt;
use std::sync::Arc;
use tracing::info;

pub struct SkillManager {
    /// The lifecycle of skills: each made, deleted and restored by it, announced as each is (issue
    /// 593), put into a scope only while its holder is there (issue 458), and going with the
    /// holders of their scopes (`KernelBuilder::scoped_lifecycle`).
    skills: Arc<Lifecycle<Skill>>,
    /// The groups the skills' lists name: the controllers prune their lists of those gone.
    groups: Arc<dyn NamedGroups>,
    events: Arc<EventBus>,
    /// Who may do what, which the controllers' documents ask where they ask ahead of the store,
    /// and what may flow where and who is cleared for what (issue 304).
    policies: Policies,
}

impl fmt::Debug for SkillManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SkillManager").finish_non_exhaustive()
    }
}

impl SkillManager {
    /// The manager of the skills in `skills`, announcing on `events`.
    ///
    /// Who may do what is asked by the store of `skills`, which every write goes through, the
    /// clearance for a skill reached included. It is asked of `policies` by a controller's document
    /// where it asks ahead of the store. The manager and the controllers ask `policies` themselves
    /// what may flow where. `groups` tells whether a group a skill's list names is gone.
    pub fn new(
        skills: Arc<Lifecycle<Skill>>,
        groups: Arc<dyn NamedGroups>,
        events: Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        Self { skills, groups, events, policies: policies.clone() }
    }

    /// The store of skills, which the views read (`SkillView`, the `SkillReader`).
    pub(crate) fn store(&self) -> &dyn EntityStore<Skill> {
        self.skills.store().as_ref()
    }

    /// Makes a skill of the one `ctx` acts for - a user, or the system - of
    /// `name` in `scope`, for what `description` says, telling `body`,
    /// classified `classification` (`CreateSkill`, asked by its lifecycle before the holder of its
    /// scope is read, and by the store again).
    ///
    /// # Errors
    /// `Invalid` for a name, description or body that does not fit, `ClassificationRefused`,
    /// `NotCleared`, or a `StoreError` - `PermissionDenied` for who may make none
    /// (`owner_of_new`, issue 641), `NameTaken`, and `Validation` for a scope a skill does not lie
    /// in.
    pub async fn create(
        &self,
        ctx: &SecurityContext,
        name: &str,
        scope: Scope,
        description: &str,
        body: &str,
        classification: Classification,
    ) -> SkillResult<Skill> {
        let owner = self.skills.store().owner_of_new(ctx)?;
        let mut skill = Skill::new(
            ScopedName::new(name, scope)?,
            Description::new(description)?,
            SkillBody::new(body)?,
            classification,
            owner,
        );
        let confidentiality = self.policies.confidentiality().as_ref();
        require_classification(confidentiality, ctx, &skill.classification)?;
        // Making it asked before the session is read, in the caller's name, who learns nothing
        // they could not read; the store asks again.
        self.skills.require_creatable(ctx, &skill).await?;
        self.skills.create(ctx, &mut skill).await?;
        info!(skill = %skill.id, by = %ctx.caller_id, "Skill created");
        Ok(skill)
    }

    /// The controller of skill `id` (issue 677), handed out to `ctx` only if it reaches the
    /// skill - read and cleared for, as the views reach it -; whoever changes the skill through it
    /// is asked as they do.
    ///
    /// # Errors
    /// `NotFound` if there is no such skill, and equally if `ctx` does not reach it; whatever else
    /// the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        id: SkillId,
    ) -> SkillResult<SkillController> {
        let skill = self.skills.store().get(ctx, id).await?;
        let groups = Arc::clone(&self.groups);
        let events: Arc<dyn EventPublisher> = Arc::<EventBus>::clone(&self.events);
        let policy = Arc::clone(self.policies.access_policy());
        let store = Arc::clone(self.skills.store());
        let document = StoredDocument::new(&skill, store, groups, policy, events);
        Ok(SkillController::new(document, Arc::clone(self.policies.confidentiality())))
    }

    /// Deletes skill `id` (`DeleteSkill`): marked, kept. `false` if there
    /// was none the caller could reach, by the store.
    ///
    /// # Errors
    /// Whatever the store reports, `PermissionDenied` included.
    pub async fn delete(&self, ctx: &SecurityContext, id: SkillId) -> SkillResult<bool> {
        let Some(skill) = self.skills.store().get(ctx, id).await.optional()? else {
            return Ok(false);
        };
        if !self.skills.delete(ctx, &skill, &Removal::now(ctx.caller_id)).await? {
            return Ok(false);
        }
        info!(skill = %id, by = %ctx.caller_id, "Skill deleted");
        Ok(true)
    }

    /// Takes the deletion of skill `id` back (`Restore`), if what holds its
    /// scope is still there (issue 458). Returns the skill as it is restored.
    ///
    /// # Errors
    /// `NotFound` if it is not deleted, not the caller's to restore or its
    /// purge is begun (issue 492), or if what holds its scope is gone, or
    /// whatever else the store reports - `NameTaken` among it.
    pub async fn restore(&self, ctx: &SecurityContext, id: SkillId) -> SkillResult<Skill> {
        let skill = self.skills.restore(ctx, id).await?;
        info!(skill = %id, by = %ctx.caller_id, "Skill restored");
        Ok(skill)
    }

    /// Removes the deleted skill `id` for good by its lifecycle (`Purge`, asked by the store:
    /// nothing is done before, issue 304). Announces nothing, as no purge does. `false` if there
    /// was nothing deleted the caller could see.
    ///
    /// # Errors
    /// `PermissionDenied`, or whatever the store reports.
    pub async fn purge(&self, ctx: &SecurityContext, id: SkillId) -> SkillResult<bool> {
        let purged = self.skills.purge(ctx, id).await?;
        if purged {
            info!(skill = %id, by = %ctx.caller_id, "Skill purged");
        }
        Ok(purged)
    }
}
