//! Agents' notes through the whole kernel as an agent reaches them, with both plugins of the notes.
//!
//! They run in the world of the security suite (`caelumora_kernel::testing`), with its ownership
//! policy, recording what it is asked, and alice, bob and carol. The tests of an action that acts
//! in someone's name assert what it asks, as the suite does for the kernel's.
#![expect(clippy::expect_used, reason = "test code: what fails here fails the test that runs it")]

use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{calling, register_scripted, saying};
use caelumora_api::command::CommandError;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::AgentId;
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::event::EntityChange;
use caelumora_domain::inquiry::InquiryReply;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::Invoker;
use caelumora_domain::testing::eventually;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_kernel::session::channel::testing::as_command_error;
use caelumora_kernel::session::view::Viewer;
use caelumora_kernel::session::{ChannelSpec, SessionLoop};
use caelumora_kernel::testing::{approval_put, call_answered, quiet, World};
use caelumora_notes::plugin::NotesPlugin;
use caelumora_notes::testing::{board, noted, personality_with, released, said_openly, stored};
use caelumora_notes_agent::component::notes::NOTES_KIND;
use caelumora_notes_agent::component::private_notes::PRIVATE_NOTES_KIND;
use caelumora_notes_agent::plugin::NotesAgentPlugin;
use caelumora_notes_domain::note::{AgentNotes, NoteId, NoteKind};
use caelumora_notes_domain::NOTES_CHANGED;
use std::sync::Arc;
use std::time::Duration;

/// The world with agents' notes, whose model "noting" writes the note `text` once it is asked, then
/// says it noted it.
async fn world_noting(text: &str) -> World {
    let note = calling("write_note", serde_json::json!({ "text": text }));
    let answer = Message {
        role: MessageRole::Assistant,
        content: Some("noted".to_string()),
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    };
    World::with(
        vec![Arc::new(NotesPlugin)],
        vec![Arc::new(InternalAgents), Arc::new(NotesAgentPlugin)],
        |registry| register_scripted(registry, "noting", vec![note, answer]),
    )
    .await
}

/// alice's agent `helper`, which notes with its model "noting", in a session alice shares with bob
/// and he opened.
async fn with_a_noter(world: &World) -> (Arc<SessionLoop>, AgentId) {
    let noting = personality_with(world, "noting", "noting", &[NOTES_KIND]).await;
    let helper = world.agent("helper", world.alice, &noting).await;
    let session = world.shared_session(&[helper], &[]).await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    (session, helper)
}

/// bob asks `helper` in the main channel of `session` to note, and waits until its turn committed
/// what it noted.
async fn ask_to_note(world: &World, session: &SessionLoop, helper: AgentId) {
    let main = &session.channels()[0];
    main.user_actor(world.bob)
        .expect("he takes part")
        .send_message(None, Some("@helper note this".to_string()), None, Vec::new())
        .await
        .expect("sent");
    eventually(Duration::from_secs(5), "noted once the turn completes", async || {
        (!stored(world, helper, main.id()).await.public.current().is_empty()).then_some(())
    })
    .await;
}

/// What an agent notes the plugin commits when its turn completes - in the agent's name, with its
/// owner's rights, asked by whoever asked it -, numbered in its ledger, and announces it to whoever
/// reads the channel, who reads it on its board. The number is reserved in the same name, which
/// makes the notes (`CreateNotes`) before the commit changes them (`UpdateNotes`); the channel's
/// readers are told of the commit alone.
#[tokio::test]
async fn what_an_agent_notes_is_committed_with_its_turn_and_read_on_the_channels_board() {
    let world = world_noting("bob likes tea").await;
    let (session, helper) = with_a_noter(&world).await;
    let main = session.channels()[0].id();
    let mut events = world.kernel.event_bus().subscribe_all();

    let (_, asked) = world.asked(ask_to_note(&world, &session, helper)).await;
    let asked = asked.lines();
    let notes = stored(&world, helper, main).await;
    let standing = notes.public.current();
    assert_eq!((standing[0].id, standing[0].text.as_str()), (NoteId(1), "bob likes tea"));
    assert!(notes.private.current().is_empty(), "published, not kept for itself");
    let helpers: Vec<&String> = asked.iter().filter(|line| line.contains("as helper")).collect();
    assert!(
        helpers.iter().all(|line| line.starts_with("alice as helper, asked by bob:")),
        "with her rights, asked by him: {asked:?}"
    );
    let writes: Vec<&str> = helpers
        .iter()
        .filter_map(|line| line.strip_prefix("alice as helper, asked by bob: "))
        .filter(|asked| asked.starts_with("Create") || asked.starts_with("Update"))
        .collect();
    assert_eq!(
        writes,
        ["CreateNotes(alice's) yes", "UpdateNotes(alice's) yes"],
        "made by the number reserved, changed by the commit: {asked:?}"
    );
    let events = events.drain().await;
    let changes: Vec<&EntityChange> = events
        .iter()
        .filter_map(|event| event.about::<AgentNotes>().map(|(_, change)| change))
        .collect();
    assert_eq!(
        changes,
        [&EntityChange::Created, &EntityChange::Updated(serde_json::Value::Null)],
        "made by the number reserved, changed by the commit"
    );
    let told = events.iter().filter(|event| {
        matches!(&event.change, EntityChange::Custom { name, .. } if *name == NOTES_CHANGED)
    });
    assert_eq!(told.count(), 1, "the channel's readers are told of the commit alone");
    assert_eq!(
        board(&world, ActorId::User(world.bob), &session, main).await,
        [(ActorId::Agent(helper), vec!["bob likes tea".to_string()])],
        "read as the channel's, by bob"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `read_notes` without a channel reads the boards of every channel the agent reaches (issue 655):
/// of one read entry by entry those notes released to where it reads from - none of one whose board
/// releases none, which is listed empty.
#[tokio::test]
async fn read_notes_reads_of_every_channel_it_reaches_what_was_released() {
    let reading = calling("read_notes", serde_json::json!({}));
    let world = World::configured(
        vec![Arc::new(NotesPlugin) as _],
        vec![Arc::new(InternalAgents), Arc::new(NotesAgentPlugin)],
        |registry| register_scripted(registry, "reading", vec![reading, saying("read")]),
        |_| {},
    )
    .await;
    let personality = personality_with(&world, "reading", "reading", &[NOTES_KIND]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let session = world.shared_session(&[helper], &[]).await;
    let hers = World::as_user(world.alice);
    let main = Arc::clone(&session.channels()[0]);
    let participants = vec![ActorId::User(world.alice), ActorId::Agent(helper)];
    let spec = |name: &str, classification| ChannelSpec {
        participants: participants.clone(),
        components: quiet(),
        classification,
        ..ChannelSpec::new(name)
    };
    let open = session.create_channel(&hers, spec("open", Classification::PUBLIC)).await.unwrap();
    let closed = session.create_channel(&hers, spec("closed", Classification::CHANNEL_DEFAULT));
    let closed = closed.await.unwrap();
    noted(&world, helper, main.id(), NoteKind::Public, &["noted internally"]).await;
    released(&world, helper, main.id(), "noted openly").await;
    noted(&world, helper, closed.id(), NoteKind::Public, &["noted in closed"]).await;
    said_openly(&main, world.alice, "said openly in main").await;
    said_openly(&closed, world.alice, "said openly in closed").await;

    open.user_actor(world.alice)
        .expect("she takes part")
        .send_message(None, Some("@helper read the notes".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let result = eventually(Duration::from_secs(5), "the call's result is recorded", async || {
        open.history_entries().await.into_iter().find_map(|entry| {
            entry.event.said().and_then(|message| message.tool_results.first().cloned())
        })
    })
    .await;
    assert_eq!(result.status, ToolResultStatus::Ok, "not failed: {}", result.content);
    assert!(result.content.contains("noted openly"), "what main released: {}", result.content);
    assert!(
        !result.content.contains("noted internally"),
        "not what it did not: {}",
        result.content
    );
    assert!(
        result.content.contains("closed") && !result.content.contains("noted in closed"),
        "closed listed, without its notes: {}",
        result.content
    );
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// Issue 645: reading the notes of a channel is an agent's model's alone - a person reads a
/// channel's board in their own name, by `/channel notes`, the REST server and the web UI: a line
/// that names the agent with `read_notes` is no operation of the agent's for them, unknown as the
/// agent has others a person may invoke (writing a note).
#[tokio::test]
async fn a_person_does_not_have_an_agent_read_the_notes() {
    let world = World::with(
        vec![Arc::new(NotesPlugin)],
        vec![Arc::new(InternalAgents), Arc::new(NotesAgentPlugin)],
        |registry| {
            register_scripted(registry, "silent", vec![Message::new(Classification::PUBLIC)])?;
            Ok(())
        },
    )
    .await;
    let noting = personality_with(&world, "noting", "silent", &[NOTES_KIND]).await;
    let helper = world.agent("helper", world.alice, &noting).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    noted(&world, helper, main.id(), NoteKind::Public, &["tea"]).await;
    let alice = main.user_actor(world.alice).unwrap();

    let refused = alice.execute_command(None, "read notes @helper").await;
    let refused = refused.expect_err("no operation of the agent's for her");
    assert!(matches!(as_command_error(&refused), CommandError::Unknown(_)), "{refused}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/private-notes` (issues 574, 645, 651) is a person's operation, whose result its invoker sees,
/// as what the agent saw, and whoever may read the agent's context: alice, who answers for her
/// `helper`, has it run unasked and is shown its private notes; bob, who takes part but does not
/// answer for it, has his put to her, and is shown them once she approved it - and nothing of
/// hers. Reading the history, each finds their own call whole, alice his as well, as she may read
/// helper's context, and he nothing of hers.
#[tokio::test]
async fn an_agents_private_notes_are_shown_to_whoever_invoked_them_and_reads_its_context() {
    let world = World::with(
        vec![Arc::new(NotesPlugin)],
        vec![Arc::new(InternalAgents), Arc::new(NotesAgentPlugin)],
        |registry| {
            register_scripted(registry, "silent", vec![Message::new(Classification::PUBLIC)])?;
            Ok(())
        },
    )
    .await;
    let noting = personality_with(&world, "noting", "silent", &[PRIVATE_NOTES_KIND]).await;
    let helper = world.agent("helper", world.alice, &noting).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    noted(&world, helper, main.id(), NoteKind::Private, &["secret"]).await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let alice = main.user_actor(world.alice).unwrap();
    let bob = main.user_actor(world.bob).unwrap();
    let (mut hers, mut his) = (alice.watch(), bob.watch());
    let listed = "In this channel:\n- #1 secret";

    alice.execute_command(None, "private-notes @helper").await.expect("hers");
    let hers_answered = call_answered(&mut hers).await;
    assert_eq!(hers_answered.invoker, Invoker::Person(world.alice), "hers: {hers_answered:?}");
    assert!(hers_answered.content.contains(listed), "shown to her whole: {hers_answered:?}");

    bob.execute_command(None, "private-notes @helper").await.expect("his to ask for");
    let approval = approval_put(&mut hers).await;
    alice
        .answer(approval, InquiryReply::Approval { approved: true })
        .await
        .expect("hers to approve");
    // Of hers he was given nothing: the first call answered he is shown is his own.
    let his_answered = call_answered(&mut his).await;
    assert_eq!(his_answered.invoker, Invoker::Person(world.bob), "his own: {his_answered:?}");
    assert!(his_answered.content.contains(listed), "shown to him once approved: {his_answered:?}");

    let results = |user| {
        let (kernel, session, channel) = (&world.kernel, session.id(), main.id());
        async move {
            let view = kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap();
            let page = view.history_page(None, 50).await.unwrap();
            page.events()
                .filter_map(|event| match event {
                    ActorEvent::CompleteMessageGenerated(message) => {
                        Some(message.tool_results.clone())
                    }
                    _ => None,
                })
                .flatten()
                .map(|result| (result.invoker, result.content))
                .collect::<Vec<_>>()
        }
    };
    let whole_of = |seen: &[(Invoker, String)], user| {
        let by = Invoker::Person(user);
        seen.iter().any(|(invoker, content)| *invoker == by && content.contains(listed))
    };
    let on_hers = results(world.alice).await;
    assert!(whole_of(&on_hers, world.alice), "her own call whole on her page: {on_hers:?}");
    assert!(whole_of(&on_hers, world.bob), "and his, as she reads helper's context: {on_hers:?}");
    let on_his = results(world.bob).await;
    assert!(whole_of(&on_his, world.bob), "his own call whole on his page: {on_his:?}");
    assert!(
        on_his.iter().all(|(by, _)| *by != Invoker::Person(world.alice)),
        "nothing of hers: {on_his:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
