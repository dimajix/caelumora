//! The one writer of skills (issue 22): it makes, changes, deletes,
//! restores and purges them - stored first, then announced. Reading them is
//! the views' (`view::SkillView`). Those of a session's scope go with the
//! session (`scoped`), by the lifecycle the manager holds.
//!
//! A skill belongs to whoever it is made for - the principal of the context
//! it is made in, a user, or the system for the seed's - and lies in the
//! global scope, its owner's or a session's. Who may read, change and use
//! it is the policy's; that its owner is cleared for its classification is
//! asked here, as for a workspace, so that nobody writes what they could
//! not read. A skill named by its id is reached by the store, as the views
//! reach it: read and cleared for (issues 312, 322).

use crate::extension::{SkillError, SkillResult};
use crate::skill::{Skill, SkillBody, SkillId, SkillUpdateEvent};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{EventPublisher, GlobalEvent};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::store::{StoreResultExt, Updatable};
use caelumora_domain::value::name::{Name, Named, ScopedName};
use caelumora_domain::value::text::{Described, Description};
use caelumora_kernel::event::EventBus;
use caelumora_kernel::lifecycle::Lifecycle;
use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityQuestions};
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
    events: Arc<EventBus>,
    /// What may flow where, and who is cleared for what (issue 304).
    confidentiality: Arc<dyn ConfidentialityPolicy>,
}

impl fmt::Debug for SkillManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SkillManager").finish_non_exhaustive()
    }
}

impl SkillManager {
    /// Who may do what is asked by the store of `skills`, which every write goes through - the
    /// clearance for a skill reached included (issue 322); the manager asks the flow alone (issue
    /// 304), announcing on `events`.
    pub fn new(
        skills: Arc<Lifecycle<Skill>>,
        events: Arc<EventBus>,
        confidentiality: Arc<dyn ConfidentialityPolicy>,
    ) -> Self {
        Self { skills, events, confidentiality }
    }

    /// The store of skills, which the views read (`SkillView`, the `SkillReader`).
    pub(crate) fn store(&self) -> &dyn EntityStore<Skill> {
        self.skills.store().as_ref()
    }

    /// Whether the one `ctx` acts for is cleared for `classification`: what
    /// they write they can read - the flow, the `ConfidentialityPolicy`'s
    /// (issue 304), asked before the store asks their permission: it tells
    /// them nothing of others (issue 312).
    fn require_flow(
        &self,
        ctx: &SecurityContext,
        classification: &Classification,
    ) -> SkillResult<()> {
        self.confidentiality.require_cleared_for(ctx, classification, || SkillError::NotCleared)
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
        self.confidentiality
            .require_classifiable(&skill.classification, || SkillError::ClassificationRefused)?;
        self.require_flow(ctx, &skill.classification)?;
        // Making it asked before the session is read, in the caller's name, who learns nothing
        // they could not read; the store asks again.
        self.skills.require_creatable(ctx, &skill).await?;
        self.skills.create(ctx, &mut skill).await?;
        info!(skill = %skill.id, by = %ctx.caller_id, "Skill created");
        Ok(skill)
    }

    /// Renames skill `id` on behalf of `ctx` (`UpdateSkill`).
    ///
    /// # Errors
    /// As [`Self::update`].
    pub async fn rename(
        &self,
        ctx: &SecurityContext,
        id: SkillId,
        name: &str,
    ) -> SkillResult<Skill> {
        self.update(ctx, id, SkillChange::Renamed(Name::new(name)?)).await
    }

    /// Says anew what skill `id` is for, which it cannot be without (`Skill::describe`).
    ///
    /// # Errors
    /// As [`Self::update`].
    pub async fn describe(
        &self,
        ctx: &SecurityContext,
        id: SkillId,
        description: &str,
    ) -> SkillResult<Skill> {
        let description = Description::optional(Some(description))?;
        self.update(ctx, id, SkillChange::Described(description)).await
    }

    /// Writes anew what skill `id` tells the model. A turn that loaded it
    /// keeps what it loaded.
    ///
    /// # Errors
    /// As [`Self::update`].
    pub async fn rewrite(
        &self,
        ctx: &SecurityContext,
        id: SkillId,
        body: &str,
    ) -> SkillResult<Skill> {
        self.update(ctx, id, SkillChange::Update(SkillUpdateEvent::BodyChanged(body.to_string())))
            .await
    }

    /// Reclassifies skill `id` as a whole; the one `ctx` acts for must be
    /// cleared for the new classification.
    ///
    /// # Errors
    /// As [`Self::update`].
    pub async fn reclassify(
        &self,
        ctx: &SecurityContext,
        id: SkillId,
        classification: Classification,
    ) -> SkillResult<Skill> {
        self.update(
            ctx,
            id,
            SkillChange::Update(SkillUpdateEvent::ClassificationChanged(classification)),
        )
        .await
    }

    /// Applies `change` to skill `id` on behalf of `ctx`: reached by the
    /// store, stored, which is where the permission is checked
    /// (`UpdateSkill`), then announced. A new classification is validated
    /// and its flow asked before. Written meanwhile elsewhere, the skill is
    /// read again and changed once more (issue 492).
    ///
    /// # Errors
    /// `NotFound` if there is none the caller may read or is cleared for,
    /// `Invalid` if what `change` says does not fit, `ClassificationRefused`
    /// or `NotCleared` for a classification, or whatever the store reports.
    async fn update(
        &self,
        ctx: &SecurityContext,
        id: SkillId,
        change: SkillChange,
    ) -> SkillResult<Skill> {
        if let SkillChange::Update(SkillUpdateEvent::ClassificationChanged(classification)) =
            &change
        {
            self.confidentiality
                .require_classifiable(classification, || SkillError::ClassificationRefused)?;
            self.require_flow(ctx, classification)?;
        }
        let change = &change;
        let (had, skill) = self
            .skills
            .store()
            .change(ctx, id, |mut skill: Skill| async move {
                // Announced to who reaches it as it was, too: who no longer does
                // learns so (issue 312).
                let had = skill.classification.clone();
                match change {
                    SkillChange::Renamed(name) => skill.rename(name.clone()),
                    SkillChange::Described(description) => skill.describe(description.clone())?,
                    SkillChange::Update(update) => skill.apply(update)?,
                }
                Ok::<_, SkillError>((had, skill))
            })
            .await?;
        let event = match change {
            SkillChange::Renamed(name) => GlobalEvent::renamed::<Skill>(&id, name),
            SkillChange::Described(description) => {
                GlobalEvent::described::<Skill>(&id, description.as_ref())
            }
            SkillChange::Update(update) => GlobalEvent::updated::<Skill>(&id, update),
        };
        self.events.publish_classified(
            event,
            skill.security_attributes.clone(),
            &[had, skill.classification.clone()],
        );
        info!(skill = %id, by = %ctx.caller_id, "Skill changed");
        Ok(skill)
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

/// What a change of a skill is (`SkillManager::update`): its new name or its description, alike
/// for every kind (issue 638), or what its update event says.
enum SkillChange {
    Renamed(Name),
    Described(Option<Description>),
    Update(SkillUpdateEvent),
}
