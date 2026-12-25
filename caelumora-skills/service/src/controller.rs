//! `SkillController`: the one writer of a skill's attributes (issue 677) - its name, what it is
//! for, what it tells the model and how it is classified -, writing it as stored, since nothing
//! holds a skill live (`StoredDocument`). Its manager makes, deletes, restores and purges skills,
//! and hands their controllers out.

use caelumora_domain::confidentiality::Classification;
use caelumora_entity::document::StoredDocument;
use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityQuestions};
use caelumora_security::SecurityContext;
use caelumora_skills_domain::extension::{SkillError, SkillResult};
use caelumora_skills_domain::skill::{Skill, SkillUpdateEvent};
use std::sync::Arc;

/// The writer of one skill, as stored: each change begun from the skill as stored, then stored -
/// which is where the store asks its verb (`UpdateSkill`) -, and announced to who reaches it as it
/// was classified as the change began and as it is (issue 312).
#[derive(Debug)]
pub struct SkillController {
    document: StoredDocument<Skill>,
    /// What may flow where, and who is cleared for what (issue 304): asked of a new
    /// classification.
    confidentiality: Arc<dyn ConfidentialityPolicy>,
}

impl SkillController {
    /// The writer of `document`, whose new classifications `confidentiality` judges.
    pub(crate) fn new(
        document: StoredDocument<Skill>,
        confidentiality: Arc<dyn ConfidentialityPolicy>,
    ) -> Self {
        Self { document, confidentiality }
    }

    /// Renames the skill `name` on behalf of `ctx` (`UpdateSkill`), as every kind is renamed
    /// (`Writing::rename`).
    ///
    /// # Errors
    /// `NotFound` if `ctx` does not reach it, or what the store reports - `Invalid` for a name
    /// that is none, `NameTaken`, `PermissionDenied` among it.
    pub async fn set_name(&self, ctx: &SecurityContext, name: &str) -> SkillResult<()> {
        self.document.write(ctx).await?.rename(name).await?;
        Ok(())
    }

    /// Says anew what the skill is for, which it cannot be without (`Skill::describe`), on behalf
    /// of `ctx` (`UpdateSkill`), as every kind is described (`Writing::describe`).
    ///
    /// # Errors
    /// `NotFound` if `ctx` does not reach it, or what the store reports - `Invalid` for a
    /// description that does not fit or is empty, `PermissionDenied` among it.
    pub async fn set_description(
        &self,
        ctx: &SecurityContext,
        description: &str,
    ) -> SkillResult<()> {
        self.document.write(ctx).await?.describe(Some(description)).await?;
        Ok(())
    }

    /// Writes anew what the skill tells the model, on behalf of `ctx` (`UpdateSkill`). A turn that
    /// loaded it keeps what it loaded.
    ///
    /// # Errors
    /// `NotFound` if `ctx` does not reach it, or what the store reports - `Invalid` for a body
    /// that does not fit, `PermissionDenied` among it.
    pub async fn set_body(&self, ctx: &SecurityContext, body: &str) -> SkillResult<()> {
        self.update(ctx, SkillUpdateEvent::BodyChanged(body.to_string())).await
    }

    /// Classifies the skill as a whole as `classification`, on behalf of `ctx` (`UpdateSkill`):
    /// one that may be given (`require_classifiable`), for which the one `ctx` acts for is
    /// cleared - what they write they can read (issue 304) -, both asked before the store asks
    /// their permission, which tells them nothing of others (issue 312).
    ///
    /// # Errors
    /// `ClassificationRefused`, `NotCleared`, `NotFound` if `ctx` does not reach it, or what the
    /// store reports, `PermissionDenied` among it.
    pub async fn set_classification(
        &self,
        ctx: &SecurityContext,
        classification: Classification,
    ) -> SkillResult<()> {
        require_classification(self.confidentiality.as_ref(), ctx, &classification)?;
        self.update(ctx, SkillUpdateEvent::ClassificationChanged(classification)).await
    }

    /// Applies `update` on behalf of `ctx`, stored and announced as the skill's own change.
    ///
    /// # Errors
    /// As `Writing::apply`.
    async fn update(&self, ctx: &SecurityContext, update: SkillUpdateEvent) -> SkillResult<()> {
        let mut writing = self.document.write(ctx).await?;
        let skill = writing.apply(&update).await?;
        writing.announce_update(&update, &skill);
        Ok(())
    }
}

/// Requires that a skill may be classified `classification` (`require_classifiable`) and that
/// whoever `ctx` acts for is cleared for it - what they write they can read: the flow, the
/// `ConfidentialityPolicy`'s (issue 304) -, asked before the store asks their permission, which
/// tells them nothing of others (issue 312): as a skill is made, and as it is reclassified.
///
/// # Errors
/// `ClassificationRefused` or `NotCleared`.
pub(crate) fn require_classification(
    policy: &dyn ConfidentialityPolicy,
    ctx: &SecurityContext,
    classification: &Classification,
) -> SkillResult<()> {
    policy.require_classifiable(classification, || SkillError::ClassificationRefused)?;
    policy.require_cleared_for(ctx, classification, || SkillError::NotCleared)
}
