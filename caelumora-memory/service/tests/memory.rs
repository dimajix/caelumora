//! The service of agents' memory through the whole kernel, without the plugin of its agent side.
//!
//! The plugin runs in the world of the security suite (`caelumora_kernel::testing`), with agents to
//! take part. The tests of an action that acts in someone's name assert what it asks, as the suite
//! does for the kernel's.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use caelumora_agent_body::testing::{agent_runtime, work_for};
use caelumora_agent_internal::testing::InternalAgents;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::ledger::Change;
use caelumora_domain::message::MessageId;
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::removal::Removal;
use caelumora_domain::turn::{StagedChange, StagedChanges};
use caelumora_kernel::testing::{participant_runtime_in, World};
use caelumora_memory::plugin::MemoryPlugin;
use caelumora_memory::testing::stored;
use caelumora_memory_domain::extension::MemoryWriter;
use caelumora_memory_domain::memory::{
    AgentMemory, AgentMemoryId, MemoryChange, MemoryId, MemoryOrigin,
};
use std::sync::Arc;

/// The world with the service of agents' memory, and agents whose model runs here.
async fn world() -> World {
    World::with(vec![Arc::new(MemoryPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await
}

/// Stores `text` as what `agent` remembers, written in `channel` of the session `session`, of a
/// number reserved in its ledger, at the channel's default classification, as its turns would
/// have committed it; owned by alice.
async fn remembered(
    world: &World,
    agent: AgentId,
    channel: ChannelId,
    session: SessionPrivacy,
    text: &str,
) {
    let store = world.entity_store::<AgentMemory>();
    let mut memory = AgentMemory::new(agent, ActorId::User(world.alice));
    let id = memory.ledger.reserve();
    let classification = Classification::CHANNEL_DEFAULT;
    let added = Change::Add { id, text: text.to_string(), classification };
    memory.ledger.push(added, MemoryOrigin { channel, session }, MessageId::new());
    store.create(&World::system(), &mut memory).await.unwrap();
}

/// An agent's memory is its owner's, kept apart from the agent (issue 518): it goes with the agent
/// when the agent is purged, and not before.
#[tokio::test]
async fn an_agents_memory_goes_with_it_when_it_is_purged() {
    let world = world().await;
    let plain = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &plain).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = session.channels()[0].id();
    remembered(&world, helper, main, session.privacy(), "bob likes tea").await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let alice = World::as_user(world.alice);
    let agents = world.kernel.agent_manager();
    assert!(agents.delete(&alice, helper).await.unwrap());
    assert_eq!(stored(&world, helper).await.len(), 1, "kept while the agent is deleted");
    let memories = world.entity_store::<AgentMemory>();
    let removal = Removal::now(World::system().caller_id);
    let his = World::as_user(world.bob);
    let deleted = memories.delete(&his, AgentMemoryId::of(helper), &removal).await.unwrap();
    assert!(!deleted, "not his to see, nor to delete");
    assert_eq!(stored(&world, helper).await.len(), 1);

    assert!(agents.purge(&World::system(), helper).await.unwrap());
    assert!(stored(&world, helper).await.is_empty(), "purged with it");
    let system = World::system();
    assert!(
        memories.get_deleted(&system, AgentMemoryId::of(helper)).await.is_err(),
        "nothing left of it"
    );
}

/// What reclassifying an entry of an agent's memory asks (issues 133, 518): the kernel's verb
/// `RECLASSIFY` of the memory (`ReclassifyMemory`) - its owner's, so the agent's for them -, asked
/// as the tool asks it and again as the turn's change is committed, with the memory read and
/// changed in the agent's name.
#[tokio::test]
async fn reclassifying_an_entry_asks_the_memorys_owner_as_the_tool_asks_and_as_it_is_committed() {
    let world = world().await;
    let plain = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &plain).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = &session.channels()[0];
    remembered(&world, helper, main.id(), session.privacy(), "bob likes tea").await;
    let runtime = agent_runtime(participant_runtime_in(main, ActorId::Agent(helper)));
    let work = runtime.work(&work_for(ActorId::User(world.bob), main.classification()));
    let public = Classification::PUBLIC;
    let mut staged = StagedChanges::default();
    let reclassify = Change::Reclassify { id: MemoryId(1), classification: public.clone() };
    staged.push(&MemoryChange(reclassify)).unwrap();

    let (_, asked) = world
        .asked(async {
            let writer = work.writer::<dyn MemoryWriter>().await;
            assert!(writer.expect("its writer").may_reclassify(&public).await, "hers to release");
            let after = MessageId::new();
            work.commit_staged(&staged, MemoryChange::KIND, after).await.expect("done");
        })
        .await;
    let asked = asked.lines();
    let reclassifying = [
        "alice as helper, asked by bob: GetSession(alice's) yes",
        "alice as helper, asked by bob: GetMemory(alice's) yes",
        "alice as helper, asked by bob: ReclassifyMemory(alice's) yes",
        "alice as helper, asked by bob: Publish yes",
    ];
    let storing = [
        "alice as helper, asked by bob: GetMemory(alice's) yes",
        "alice as helper, asked by bob: UpdateMemory(alice's) yes",
    ];
    let expected: Vec<&str> =
        reclassifying.iter().chain(&reclassifying).chain(&storing).copied().collect();
    assert_eq!(asked, expected, "as the tool asks, then as it is committed and stored");
    assert_eq!(stored(&world, helper).await[0].classification, public);
}
