//! How skills are joined to a program: as the service `skills` of the microkernel, which makes
//! their `SkillManager` (`SkillsPlugin`).
//!
//! It offers the kernel the manager among its services, what the views and the routes reach it by,
//! the lifecycle of skills as a kind the holders of scopes hold, the `SkillReader` and the
//! `SkillWriter` bound to every piece of work, what the component reaches skills by, and the
//! section `skills` of the seed files.

use crate::manager::{lifecycle_of_skills, SkillManager};
use crate::view::{WorkSkillReader, WorkSkillWriter};
use anyhow::Result;
use async_trait::async_trait;
use caelumora_api::component::Services;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::scoped::{HeldKind, ScopeHolders};
use caelumora_events::bus::EventBus;
use caelumora_groups::GroupManager;
use caelumora_kernel::kernel::WorkExtensions;
use caelumora_kernel::seed::{create_unless_taken, unread_in, SeedSection};
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_security::Policies;
use caelumora_skills_domain::extension::{SkillReader, SkillWriter};
use caelumora_skills_domain::skill::Skill;
use caelumora_skills_domain::SKILLS;
use caelumora_store::{EntityStore, Persistence};
use serde_json::Value;
use std::fmt;
use std::sync::Arc;
use tracing::{info, warn};

/// The service `skills`: the manager of skills, over a lifecycle asking its policies, announced on
/// its event bus and guarded by the holders of scopes it binds, the kernel's, which hold the skills
/// in turn.
///
/// | Service | Uses | Binds | Provides |
/// |---|---|---|---|
/// | `skills` | `Persistence`, `EventBus`, `Policies`, `GroupManager` | `dyn ScopeHolders` | `Services`, `dyn HeldKind`, `WorkExtensions`, `dyn SeedSection` |
///
/// It provides the manager as `Services`, which the kernel offers every kind that is not of the
/// agent side, the views and the routes.
#[derive(Debug, Default)]
pub struct SkillsPlugin;

impl Plugin for SkillsPlugin {
    fn name(&self) -> &'static str {
        SKILLS
    }

    /// Registers the service `skills`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(SKILLS, made)
                .uses::<Persistence>()
                .uses::<EventBus>()
                .uses::<Policies>()
                .uses::<GroupManager>()
                .binds::<dyn ScopeHolders>()
                .provides::<Services>(Reach::SERVICES)
                .provides::<dyn HeldKind>(Reach::SERVICES)
                .provides::<WorkExtensions>(Reach::SERVICES)
                .provides::<dyn SeedSection>(Reach::SERVICES),
        )
    }
}

/// The manager of the skills kept in the stores the wiring hands; the lifecycle it keeps them by;
/// the reader and the writer bound to every piece of work; and the section of the seed that seeds
/// skills into the same store.
///
/// # Errors
/// As `Wiring::get` and `Wiring::binding`; if the store of skills cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let store = persistence.entity_store::<Skill>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let holders: Arc<dyn ScopeHolders> = Arc::new(wiring.binding::<dyn ScopeHolders>()?);
    let events = wiring.get::<EventBus>()?;
    let policy = Arc::clone(policies.access_policy());
    let lifecycle = Arc::new(lifecycle_of_skills(&store, &events, policy, &holders));
    let groups: Arc<dyn NamedGroups> = wiring.get::<GroupManager>()?;
    let confidentiality = Arc::clone(policies.confidentiality());
    let manager = Arc::new(SkillManager::new(Arc::clone(&lifecycle), groups, confidentiality));
    let (reading, writing) = (Arc::clone(&manager), Arc::clone(&manager));
    let extensions = WorkExtensions::new()
        .reader::<dyn SkillReader, _, _>(move |session| {
            let manager = Arc::clone(&reading);
            async move {
                let read = WorkSkillReader::of_work(session.views().clone(), manager);
                Some(Arc::new(read) as Arc<dyn SkillReader>)
            }
        })
        .writer::<dyn SkillWriter, _, _>(move |session| {
            let manager = Arc::clone(&writing);
            async move {
                let write = WorkSkillWriter::of_work(session.views().clone(), manager);
                Some(Arc::new(write) as Arc<dyn SkillWriter>)
            }
        });
    let held: Arc<dyn HeldKind> = lifecycle;
    let seeded: Arc<dyn SeedSection> = Arc::new(SeededSkills(store));
    Ok(Provided::new()
        .with(Arc::new(Services::empty().with(manager)))
        .with(held)
        .with(Arc::new(extensions))
        .with(seeded))
}

/// The skills of the system a seed file holds (issue 22), in the global
/// scope, found by every agent with the `skills` component.
struct SeededSkills(Arc<dyn EntityStore<Skill>>);

impl fmt::Debug for SeededSkills {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeededSkills").finish_non_exhaustive()
    }
}

#[async_trait]
impl SeedSection for SeededSkills {
    fn name(&self) -> &str {
        SKILLS
    }

    /// Seeds the skills of `section`, and logs the fields a skill writes that it does not keep
    /// (`unread_in`).
    async fn seed(&self, section: Value) -> Result<()> {
        let skills: Vec<Skill> = serde_json::from_value(section.clone())?;
        for unread in unread_in("skill", Some(&section), &skills, |skill| &skill.name) {
            warn!("The seed writes fields not read, of {unread}");
        }
        for mut skill in skills {
            if create_unless_taken(self.0.as_ref(), &mut skill).await? {
                info!("Seeded skill {} ({})", skill.name, skill.id);
            }
        }
        Ok(())
    }
}
