//! Skills as a viewer reaches them: among the skills they may read, the node of a skill
//! (`SkillView`, an `EntityView` of the kernel's views) and what else the plugin's views offer
//! (`SkillViews`).
//!
//! What an agent's work loads is the reader's (`WorkSkillReader`), what it writes the writer's
//! (`WorkSkillWriter`), each in the context of the work's views. A node decides nothing: whoever
//! changes or loads it asks again.

use crate::access::USE;
use crate::manager::SkillManager;
use async_trait::async_trait;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::scope::{found_from, Scope};
use caelumora_domain::value::name::Name;
use caelumora_kernel::session::view::{EntityView, Views};
use caelumora_security::{AccessQuestions, Verb};
use caelumora_skills_domain::extension::{SkillError, SkillReader, SkillResult, SkillWriter};
use caelumora_skills_domain::skill::{Skill, SkillBody, SkillId, SkillSnapshot};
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

/// What a work reads of skills, through the views of the work in their viewer's name: the reader,
/// which the plugin binds.
pub(crate) struct WorkSkillReader {
    views: Views,
    manager: Arc<SkillManager>,
}

impl WorkSkillReader {
    /// What the work of `views` reads of the skills `manager` keeps.
    pub fn of_work(views: Views, manager: Arc<SkillManager>) -> Self {
        Self { views, manager }
    }
}

#[async_trait]
impl SkillReader for WorkSkillReader {
    async fn usable_skills(&self) -> SkillResult<Vec<Skill>> {
        let views = &self.views;
        let Some(place) = views.viewer().place() else { return Ok(Vec::new()) };
        let context = views.context();
        let here = Scope::ChannelScope { session_id: place.session.id, channel_id: place.channel };
        let owner = context.principal_id.as_user_id();
        // Those seen from here, which the store is asked for alone (issue 293).
        let seen = Query::filtered(Filter::seen_from(&here, owner));
        let skills = self.manager.store().list(context, &seen).await?.items;
        let mut usable = Vec::with_capacity(skills.len());
        for skill in skills {
            if views
                .access_policy()
                .may::<Skill>(context, Verb::Custom(&USE), &skill.security_attributes)
                .await
                && views.confidentiality().may_publish(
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
        self.usable_skills()
            .await?
            .into_iter()
            .find(|skill| skill.name.name == wanted)
            .ok_or_else(not_found)
    }
}

/// What a work writes of its owner's skills, in the context of the work's views: the writer, which
/// the plugin binds.
pub(crate) struct WorkSkillWriter {
    views: Views,
    manager: Arc<SkillManager>,
}

impl WorkSkillWriter {
    /// What the work of `views` writes of the skills `manager` keeps.
    pub fn of_work(views: Views, manager: Arc<SkillManager>) -> Self {
        Self { views, manager }
    }
}

#[async_trait]
impl SkillWriter for WorkSkillWriter {
    fn owner_scope(&self) -> Option<Scope> {
        let user_id = self.views.context().principal_id.as_user_id()?;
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
        let ctx = self.views.context();
        self.manager.create(ctx, name, scope, description, body, classification).await
    }

    async fn reclassify(&self, id: SkillId, classification: Classification) -> SkillResult<()> {
        let ctx = self.views.context();
        self.manager.controller(ctx, id).await?.set_classification(ctx, classification).await
    }

    async fn describe(&self, id: SkillId, description: &str) -> SkillResult<()> {
        let ctx = self.views.context();
        self.manager.controller(ctx, id).await?.set_description(ctx, description).await
    }

    async fn rewrite(&self, id: SkillId, body: &str) -> SkillResult<()> {
        let ctx = self.views.context();
        self.manager.controller(ctx, id).await?.set_body(ctx, body).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::SkillsPlugin;
    use caelumora_agent_internal::testing::InternalAgents;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::confidentiality::{Confidentiality, Place};
    use caelumora_domain::privacy::SessionPrivacy;
    use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
    use caelumora_domain::session::SessionId;
    use caelumora_domain::value::name::ScopedName;
    use caelumora_domain::value::text::Description;
    use caelumora_kernel::session::view::Viewer;
    use caelumora_kernel::testing::{World, STAFF};
    use caelumora_security::SecurityContext;

    /// The one writer of skills of `world`.
    fn manager(world: &World) -> Arc<SkillManager> {
        Arc::clone(world.kernel.services().get::<SkillManager>().expect("a service of the plugin"))
    }

    /// The world with skills, and with agents.
    async fn world() -> World {
        World::configured(
            vec![Arc::new(SkillsPlugin)],
            vec![Arc::new(InternalAgents)],
            |_| Ok(()),
            |_| {},
        )
        .await
    }

    #[tokio::test]
    async fn an_agent_loads_the_skills_its_owner_may_use_that_flow_into_its_channel_the_innermost_of_each_name(
    ) {
        let world = world().await;
        let (alice, bob) = (world.alice, world.bob);
        let personality = world.personality("plain", None, &[]).await;
        let helper = world.agent("helper", bob, &personality).await;
        let (session_id, channel) = (SessionId::new(), ChannelId::new());
        let skill = |name: &str, scope: Scope, owner: ActorId, classification: Classification| {
            Skill::new(
                ScopedName::new(name, scope).unwrap(),
                Description::new(format!("{name}, described")).unwrap(),
                SkillBody::new(format!("{name}: how it is done")).unwrap(),
                classification,
                owner,
            )
        };
        let secret = Classification::general(Confidentiality::StrictlyConfidential);
        for mut made in [
            skill("notes", Scope::GlobalScope, ActorId::System, Classification::CHANNEL_DEFAULT),
            skill(
                "notes",
                Scope::SessionScope { session_id },
                ActorId::User(bob),
                Classification::CHANNEL_DEFAULT,
            ),
            skill(
                "deploy",
                Scope::UserScope { user_id: bob },
                ActorId::User(bob),
                Classification::CHANNEL_DEFAULT,
            ),
            skill("secret", Scope::UserScope { user_id: bob }, ActorId::User(bob), secret),
            skill(
                "hers",
                Scope::GlobalScope,
                ActorId::User(alice),
                Classification::CHANNEL_DEFAULT,
            ),
            Skill {
                security_attributes: SecurityAttributes::owned_by(ActorId::User(alice))
                    .granting(Subject::Actor(ActorId::User(bob)), Grant::Read),
                ..skill(
                    "review",
                    Scope::GlobalScope,
                    ActorId::User(alice),
                    Classification::CHANNEL_DEFAULT,
                )
            },
            skill(
                "elsewhere",
                Scope::SessionScope { session_id: SessionId::new() },
                ActorId::User(bob),
                Classification::CHANNEL_DEFAULT,
            ),
        ] {
            world.entity_store::<Skill>().create(&World::system(), &mut made).await.unwrap();
        }

        let context = SecurityContext::new(ActorId::User(bob))
            .next(ActorId::Agent(helper), ActorId::User(bob), ActorId::User(bob))
            .with_roles(vec![*STAFF], None);
        let from = Place {
            channel,
            classification: Classification::CHANNEL_DEFAULT,
            session: SessionPrivacy { id: session_id, ..SessionPrivacy::default() },
        };
        let read = |viewer| WorkSkillReader::of_work(world.kernel.views(viewer), manager(&world));
        let views = read(Viewer::from_place(context, from));
        let usable: Vec<(String, Scope)> = views
            .usable_skills()
            .await
            .unwrap()
            .iter()
            .map(|s| (s.name.name.to_string(), s.name.scope.clone()))
            .collect();
        assert_eq!(usable, [
            ("deploy".to_string(), Scope::UserScope { user_id: bob }),
            ("notes".to_string(), Scope::SessionScope { session_id }),
            ("review".to_string(), Scope::GlobalScope),
        ], "its owner's, the session's before the global one of a name, one shared with him; not one above the channel, not another's, not another session's");
        assert_eq!(
            views.usable_skill_named("Notes").await.unwrap().body.as_str(),
            "notes: how it is done",
            "found as names are compared"
        );
        for absent in ["secret", "hers", "elsewhere", "nothing", ""] {
            assert!(
                matches!(views.usable_skill_named(absent).await, Err(SkillError::NoSkillNamed(_))),
                "{absent:?} answers as absent"
            );
        }
        let of_a_user = read(Viewer::new(World::as_user(bob))).usable_skills().await.unwrap();
        assert!(of_a_user.is_empty(), "a user loads none: skills are loaded into turns");
    }
}
