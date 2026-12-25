//! What the tests of agents' notes share, behind the feature `test-support` as the kernel's
//! `testing` is.
//!
//! In the world of the security suite: notes stored, noted and read on the board, a message said
//! and a note released openly, and a personality with components.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use crate::view::AgentNotesBoard;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{AgentId, Personality};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::history::Takes;
use caelumora_domain::ledger::Change;
use caelumora_domain::message::MessageId;
use caelumora_domain::testing::eventually;
use caelumora_domain::user::UserId;
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::session::view::Viewer;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::World;
use caelumora_notes_domain::note::{AgentNotes, AgentNotesId, NoteKind};
use std::time::Duration;

/// The notes of `agent` in `channel` as they are stored, read as the system; none stored, empty.
pub async fn stored(world: &World, agent: AgentId, channel: ChannelId) -> AgentNotes {
    let notes = world.entity_store::<AgentNotes>();
    match notes.get(&World::system(), AgentNotesId::of(agent, channel)).await {
        Ok(notes) => notes,
        Err(_) => AgentNotes::new(agent, channel, ActorId::System),
    }
}

/// Notes `texts` as `agent`'s of `kind` in `channel`, each of a number reserved in its ledger, at
/// the channel's default classification, as its turns would have committed them; owned by alice.
pub async fn noted(
    world: &World,
    agent: AgentId,
    channel: ChannelId,
    kind: NoteKind,
    texts: &[&str],
) {
    let store = world.entity_store::<AgentNotes>();
    let system = World::system();
    let found = store.get(&system, AgentNotesId::of(agent, channel)).await.ok();
    let made = found.is_none();
    let owner = ActorId::User(world.alice);
    let mut notes = found.unwrap_or_else(|| AgentNotes::new(agent, channel, owner));
    for text in texts {
        let id = notes.ledger_mut(kind).reserve();
        let classification = Classification::CHANNEL_DEFAULT;
        notes.ledger_mut(kind).push(
            Change::Add { id, text: (*text).to_string(), classification },
            (),
            MessageId::new(),
        );
    }
    if made {
        store.create(&system, &mut notes).await.unwrap();
    } else {
        store.update(&system, &mut notes).await.unwrap();
    }
}

/// What the notes of `channel` of `session` read as `user` sees them: each agent with the texts of
/// its notes.
pub async fn board(
    world: &World,
    user: ActorId,
    session: &SessionLoop,
    channel: ChannelId,
) -> Vec<(ActorId, Vec<String>)> {
    let ActorId::User(user) = user else { unreachable!("a user") };
    let view = world
        .kernel
        .views(Viewer::new(World::as_user(user)))
        .channel(session.id(), channel)
        .await
        .unwrap();
    let published = view.notes().await.unwrap();
    published
        .into_iter()
        .map(|p| (p.agent, p.notes.into_iter().map(|n| n.text).collect()))
        .collect()
}

/// Says `text` in `channel` as `user`, released to everyone (`Classification::PUBLIC`), once its
/// history holds it.
pub async fn said_openly(channel: &ChannelLoop, user: UserId, text: &str) {
    channel
        .user_actor(user)
        .expect("the user takes part")
        .send_message(None, Some(text.to_string()), Some(Classification::PUBLIC), Vec::new())
        .await
        .expect("sent");
    eventually(Duration::from_secs(5), "in the history", async || {
        channel
            .visible_messages(ActorId::User(user), Takes::Channel)
            .await
            .iter()
            .any(|message| message.content.as_deref() == Some(text))
            .then_some(())
    })
    .await;
}

/// Adds `text`, released to everyone (`Classification::PUBLIC`), to the notes `agent` published in
/// `channel`, which it noted before.
pub async fn released(world: &World, agent: AgentId, channel: ChannelId, text: &str) {
    let store = world.entity_store::<AgentNotes>();
    let system = World::system();
    let mut notes = store.get(&system, AgentNotesId::of(agent, channel)).await.unwrap();
    let id = notes.ledger_mut(NoteKind::Public).reserve();
    let classification = Classification::PUBLIC;
    let added = Change::Add { id, text: text.to_string(), classification };
    notes.public.push(added, (), MessageId::new());
    store.update(&system, &mut notes).await.unwrap();
}

/// The personality `name` of the world, with the model `model` and the components of `kinds`.
pub async fn personality_with(
    world: &World,
    name: &str,
    model: &str,
    kinds: &[&str],
) -> Personality {
    let mut nodes = vec![ComponentDescriptor::new("model", model)];
    nodes.extend(kinds.iter().map(|kind| ComponentDescriptor::new(kind, kind)));
    let mut personality = Personality {
        components: ComponentConfig { component_nodes: nodes },
        ..world.personality(name, None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut personality)
        .await
        .unwrap();
    personality
}
