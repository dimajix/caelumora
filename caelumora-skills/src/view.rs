//! Skills as a viewer reaches them (issue 22): among the skills they may read - the node of a skill
//! (`SkillView`, an `EntityView` of the kernel's views, issue 640) and what else the plugin's views
//! offer (`SkillViews`, issue 323). What an agent's work loads and writes is the `SkillReader`'s
//! and the `SkillWriter`'s (`extension`, issue 516), which the views serve. A node decides nothing:
//! whoever changes or loads it asks again.

use crate::access::USE;
use crate::extension::{SkillError, SkillReader, SkillResult, SkillWriter};
use crate::manager::SkillManager;
use crate::skill::{Skill, SkillBody, SkillId, SkillSnapshot};
use async_trait::async_trait;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::{found_from, Scope};
use caelumora_domain::value::name::Name;
use caelumora_kernel::session::view::{EntityView, Views};
use caelumora_security::{AccessQuestions, Verb};
use caelumora_store::EntityStore;
use std::sync::Arc;

/// What the kernel's `Views` offer of skills beside their nodes (issue 323), from the plugin.
pub trait SkillViews {
    /// The one writer of skills, which the plugin offers as a service.
    ///
    /// # Errors
    /// `NotJoined` if the kernel was built without the plugin.
    fn skill_manager(&self) -> SkillResult<&Arc<SkillManager>>;
}

impl SkillViews for Views {
    fn skill_manager(&self) -> SkillResult<&Arc<SkillManager>> {
        self.service::<SkillManager>().ok_or(SkillError::NotJoined)
    }
}

/// A skill as the viewer reached it (issue 640): among those the store lists for them - their own,
/// those shared with them, the system's -, that they are cleared for.
#[derive(Clone)]
pub struct SkillView {
    views: Views,
    skill: Skill,
}

#[async_trait]
impl EntityView for SkillView {
    type Entity = Skill;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Skill>> {
        let manager = views.skill_manager().map_err(|e| ViewError::failed(e, "reaching skills"))?;
        Ok(manager.store())
    }

    async fn of(views: Views, skill: Skill) -> Self {
        Self { views, skill }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    fn entity(&self) -> &Skill {
        &self.skill
    }
}

impl SkillView {
    pub fn name(&self) -> &str {
        self.skill.name.name.as_str()
    }

    /// What it tells the model: what loading it gives.
    pub fn body(&self) -> &SkillBody {
        &self.skill.body
    }

    pub async fn snapshot(&self) -> SkillSnapshot {
        SkillSnapshot {
            id: self.skill.id,
            name: self.name().to_string(),
            scope: self.views.scope_snapshot(&self.skill.name.scope).await,
            description: self.skill.description.clone(),
            classification: self.skill.classification.clone(),
            owner: self.skill.security_attributes.owner_id,
            can_change: self.may_change().await,
        }
    }
}

/// The reader of the views of a piece of work, in their viewer's name: what the plugin binds.
#[async_trait]
impl SkillReader for Views {
    async fn usable_skills(&self) -> SkillResult<Vec<Skill>> {
        let Some(place) = self.viewer().place() else { return Ok(Vec::new()) };
        let context = self.context();
        let here = Scope::ChannelScope { session_id: place.session.id, channel_id: place.channel };
        let owner = context.principal_id.as_user_id();
        // Those seen from here, which the store is asked for alone (issue 293).
        let seen = Query::filtered(Filter::seen_from(&here, owner));
        let skills = self.skill_manager()?.store().list(context, &seen).await?.items;
        let mut usable = Vec::with_capacity(skills.len());
        for skill in skills {
            if self
                .access_policy()
                .may::<Skill>(context, Verb::Custom(&USE), &skill.security_attributes)
                .await
                && self.confidentiality().may_publish(
                    context,
                    &skill.classification,
                    &place.classification,
                )
            {
                usable.push(skill);
            }
        }
        Ok(found_from(&usable, &here, owner).into_iter().cloned().collect())
    }

    async fn usable_skill_named(&self, name: &str) -> SkillResult<Skill> {
        let not_found = || SkillError::NoSkillNamed(name.to_string());
        let wanted = Name::new(name).map_err(|_| not_found())?;
        SkillReader::usable_skills(self)
            .await?
            .into_iter()
            .find(|skill| skill.name.name == wanted)
            .ok_or_else(not_found)
    }
}

/// The writer of the views of a piece of work, in their viewer's name: what the plugin binds.
#[async_trait]
impl SkillWriter for Views {
    fn owner_scope(&self) -> Option<Scope> {
        let user_id = self.context().principal_id.as_user_id()?;
        Some(Scope::UserScope { user_id })
    }

    async fn create(
        &self,
        name: &str,
        scope: Scope,
        description: &str,
        body: &str,
        classification: Classification,
    ) -> SkillResult<Skill> {
        let manager = self.skill_manager()?;
        manager.create(self.context(), name, scope, description, body, classification).await
    }

    async fn reclassify(&self, id: SkillId, classification: Classification) -> SkillResult<()> {
        let ctx = self.context();
        self.skill_manager()?
            .controller(ctx, id)
            .await?
            .set_classification(ctx, classification)
            .await
    }

    async fn describe(&self, id: SkillId, description: &str) -> SkillResult<()> {
        let ctx = self.context();
        self.skill_manager()?.controller(ctx, id).await?.set_description(ctx, description).await
    }

    async fn rewrite(&self, id: SkillId, body: &str) -> SkillResult<()> {
        let ctx = self.context();
        self.skill_manager()?.controller(ctx, id).await?.set_body(ctx, body).await
    }
}
