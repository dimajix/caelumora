//! What the tests of skills share, behind the feature `test-support` as the kernel's `testing` is:
//! the plugins of the platform, the skills' manager and store, and a session with an agent.
#![expect(clippy::expect_used, reason = "test code: what fails here fails the test that runs it")]

use crate::manager::SkillManager;
use crate::plugin::SkillsPlugin;
use caelumora_domain::agent::AgentId;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::World;
use caelumora_microkernel::Plugin;
use caelumora_skills_domain::skill::Skill;
use caelumora_store::EntityStore;
use std::sync::Arc;

/// The plugins of the platform of a world with skills: theirs.
pub fn platform() -> Vec<Arc<dyn Plugin>> {
    vec![Arc::new(SkillsPlugin)]
}

/// The one writer of skills of `world`.
pub fn manager(world: &World) -> Arc<SkillManager> {
    Arc::clone(world.kernel.services().get::<SkillManager>().expect("a service of the plugin"))
}

/// The store of skills of `world`, as the plugin has it.
pub fn store(world: &World) -> Arc<dyn EntityStore<Skill>> {
    world.entity_store::<Skill>()
}

/// A session of alice and bob with alice's agent `helper`, in a channel
/// classified internal.
pub async fn with_an_agent(world: &World) -> (Arc<SessionLoop>, AgentId) {
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    (world.shared_session(&[helper], &[]).await, helper)
}
