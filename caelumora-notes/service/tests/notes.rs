//! The service of agents' notes through the whole kernel, without the plugin of their agent side.
//!
//! The plugin runs in the world of the security suite (`caelumora_kernel::testing`), with agents to
//! take part. The tests of an action that acts in someone's name assert what it asks, as the suite
//! does for the kernel's.

use caelumora_agent_body::testing::{agent_runtime, work_for};
use caelumora_agent_internal::testing::{register_scripted, InternalAgents};
use caelumora_agent_internal::tool::{
    FixedTools, Invocation, Tool, ToolError, ToolOutput, ToolProvider, ToolResult,
};
use caelumora_agent_internal::turn::Turn;
use caelumora_api::command::CommandError;
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::operation::Operation;
use caelumora_api::reader::ViewError;
use caelumora_domain::actor::ActorId;
use caelumora_domain::command::CommandVisibility;
use caelumora_domain::component::ComponentDescriptor;
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::config::AppConfig;
use caelumora_domain::ledger::Change;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::operation::{OperationDescription, Parameter, Parameters};
use caelumora_domain::removal::Removal;
use caelumora_domain::testing::eventually;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::turn::{StagedChange, StagedChanges};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_kernel::session::channel::testing::as_command_error;
use caelumora_kernel::session::view::Viewer;
use caelumora_kernel::session::ChannelSpec;
use caelumora_kernel::testing::{
    call_answered, participant_runtime_in, permissions, quiet, Script, ScriptedAgents, World,
};
use caelumora_notes::command::AGENT_NOTES_KIND;
use caelumora_notes::plugin::NotesPlugin;
use caelumora_notes::testing::{board, noted, personality_with, released, said_openly, stored};
use caelumora_notes::view::SessionAgentNotes;
use caelumora_notes_domain::extension::{NotesReader, NotesWriter};
use caelumora_notes_domain::note::{AgentNotes, AgentNotesId, NoteChange, NoteId, NoteKind};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

/// `config` with `/channel notes` among the commands of every session.
fn with_agent_notes(config: &mut AppConfig) {
    let agent_notes = ComponentDescriptor::new("agent-notes", AGENT_NOTES_KIND);
    config.commands.component_nodes.push(agent_notes);
}

/// The board holds the notes of the agents taking part
/// ([581](../../../issues/581-the-notes-of-an-agent-that-left-fall-off-the-board.md)): one that
/// left takes its notes along, one deleted takes them along while it rests in the channel and
/// brings them back restored; an agent whose personality is gone still counts.
#[tokio::test]
async fn an_agent_that_no_longer_takes_part_takes_its_notes_off_the_board() {
    let world = World::with(
        vec![Arc::new(NotesPlugin)],
        vec![Arc::new(ScriptedAgents(Script::Answers("ok".to_string())))],
        |_| Ok(()),
    )
    .await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let leaver = world.agent("leaver", world.alice, &plain).await;
    let rester = world.agent("rester", world.alice, &plain).await;
    let session = world.shared_session(&[leaver, rester], &[]).await;
    let main = session.channels()[0].id();
    noted(&world, leaver, main, NoteKind::Public, &["noted before it left"]).await;
    noted(&world, rester, main, NoteKind::Public, &["noted by the rester"]).await;
    let alice = ActorId::User(world.alice);
    let agents = |board: Vec<(ActorId, Vec<String>)>| -> Vec<ActorId> {
        board.into_iter().filter(|(_, notes)| !notes.is_empty()).map(|(agent, _)| agent).collect()
    };
    let both = [ActorId::Agent(leaver), ActorId::Agent(rester)];
    assert_eq!(agents(board(&world, alice, &session, main).await), both);

    let system = World::system();
    let personalities = &world.kernel.entity_stores().personalities;
    assert!(personalities.delete(&system, plain.id, &Removal::now(alice)).await.unwrap());
    assert_eq!(agents(board(&world, alice, &session, main).await), both, "its personality gone");

    let hers = World::as_user(world.alice);
    session.channels()[0].remove_participant(&hers, ActorId::Agent(leaver)).await.unwrap();
    assert_eq!(
        agents(board(&world, alice, &session, main).await),
        [ActorId::Agent(rester)],
        "the leaver took its notes along"
    );
    assert_eq!(
        stored(&world, leaver, main).await.public.current()[0].text,
        "noted before it left",
        "kept for its return"
    );
    let stores = world.kernel.entity_stores();
    assert!(stores.agents.delete(&system, rester, &Removal::now(alice)).await.unwrap());
    assert!(
        agents(board(&world, alice, &session, main).await).is_empty(),
        "resting, the rester too"
    );
    stores.agents.restore(&system, rester).await.unwrap();
    assert_eq!(
        agents(board(&world, alice, &session, main).await),
        [ActorId::Agent(rester)],
        "and brings them back restored"
    );
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// A channel's board read entry by entry - by an agent reading from a channel less classified -
/// holds the notes released to where it reads from, each agent named as their author, of a channel
/// it reaches: one of which a message was released (issue 655). Where none of its notes is
/// released, it is empty; a channel of which no message was released is not reached at all,
/// whatever of its notes was - so that nothing can be probed.
#[tokio::test]
async fn a_board_read_entry_by_entry_holds_what_was_released_and_else_answers_as_absent() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let other = world.agent("other", world.alice, &global).await;
    let session = world.shared_session(&[helper, other], &[]).await;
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
    let unsaid = session.create_channel(&hers, spec("unsaid", Classification::CHANNEL_DEFAULT));
    let unsaid = unsaid.await.unwrap().id();
    noted(&world, helper, main.id(), NoteKind::Public, &["noted internally"]).await;
    released(&world, helper, main.id(), "noted openly").await;
    noted(&world, other, main.id(), NoteKind::Public, &["noted by the other"]).await;
    noted(&world, helper, closed.id(), NoteKind::Public, &["noted in closed"]).await;
    noted(&world, helper, unsaid, NoteKind::Public, &["noted in unsaid"]).await;
    released(&world, helper, unsaid, "released where nothing was said").await;
    said_openly(&main, world.alice, "said openly in main").await;
    said_openly(&closed, world.alice, "said openly in closed").await;

    let runtime = agent_runtime(participant_runtime_in(&open, ActorId::Agent(helper)));
    let work = runtime.work(&work_for(ActorId::User(world.alice), open.classification()));
    let reader = work.reader::<dyn NotesReader>().await.unwrap();
    let read = reader.published_in(main.id()).await.expect("released there");
    let named: Vec<(ActorId, &str, Vec<&str>)> = read
        .iter()
        .map(|p| (p.agent, p.name.as_str(), p.notes.iter().map(|n| n.text.as_str()).collect()))
        .collect();
    assert_eq!(
        named,
        [(ActorId::Agent(helper), "helper", vec!["noted openly"])],
        "what was released alone, named as its author's - not the other, of which nothing was"
    );
    assert!(
        reader.published_in(closed.id()).await.unwrap().is_empty(),
        "no note released: an empty board"
    );
    assert!(
        matches!(reader.published_in(unsaid).await, Err(ViewError::ChannelNotFound { .. })),
        "no message released: not reached, though a note was"
    );
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// An agent's private notes across the channels of a session (issue 233) are read as what it saw:
/// by its owner, by the channels' names and without one noting nothing; not by another
/// participant.
#[tokio::test]
async fn an_agents_private_notes_are_read_from_every_channel_of_the_session_by_its_owner() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let hers = World::as_user(world.alice);
    let participants = vec![ActorId::User(world.alice), ActorId::Agent(helper)];
    let channel_of = async |name: &str| {
        let spec = ChannelSpec {
            participants: participants.clone(),
            components: quiet(),
            ..ChannelSpec::new(name)
        };
        session.create_channel(&hers, spec).await.expect("hers to make").id()
    };
    let zeta = channel_of("zeta").await;
    let _quiet = channel_of("quiet").await;
    let alpha = channel_of("alpha").await;
    noted(&world, helper, zeta, NoteKind::Private, &["noted in zeta"]).await;
    noted(&world, helper, alpha, NoteKind::Private, &["noted in alpha"]).await;
    let read = |user| {
        let world = &world;
        let session = session.id();
        async move {
            world
                .kernel
                .views(Viewer::new(World::as_user(user)))
                .session(session)
                .await
                .unwrap()
                .private_notes_of(helper)
                .await
        }
    };

    let found = read(world.alice).await.expect("alice made the agent");
    let found: Vec<_> = found
        .iter()
        .map(|found| (found.channel.name().as_str(), found.notes[0].text.as_str()))
        .collect();
    assert_eq!(found, [("alpha", "noted in alpha"), ("zeta", "noted in zeta")]);
    assert!(
        matches!(read(world.bob).await, Err(ViewError::Forbidden { .. })),
        "not by bob, who takes part"
    );
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// An agent reads its private notes of the session's other channels through itself, as far as they
/// may be copied to where it reads from - also of a channel it left -, and its own ledgers of the
/// channel it reads from, with the numbers given (`NotesReader`).
#[tokio::test]
async fn an_agent_reads_its_own_notes_and_its_private_notes_of_other_channels_through_itself() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let hers = World::as_user(world.alice);
    let main = Arc::clone(&session.channels()[0]);
    let participants = vec![ActorId::User(world.alice), ActorId::Agent(helper)];
    let spec = ChannelSpec { participants, components: quiet(), ..ChannelSpec::new("side") };
    let side = session.create_channel(&hers, spec).await.expect("hers to make");
    noted(&world, helper, side.id(), NoteKind::Private, &["noted aside"]).await;
    noted(&world, helper, main.id(), NoteKind::Public, &["first", "second"]).await;
    side.remove_participant(&hers, ActorId::Agent(helper)).await.unwrap();

    let runtime = agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper)));
    let work = runtime.work(&work_for(ActorId::User(world.alice), main.classification()));
    let reader = work.reader::<dyn NotesReader>().await;
    let reader = reader.expect("its notes are read here");
    let elsewhere = reader.own_private_elsewhere().await;
    assert_eq!(
        elsewhere.iter().map(|c| (c.name.as_str(), c.notes[0].text.as_str())).collect::<Vec<_>>(),
        [("side", "noted aside")],
        "of a channel it left too"
    );
    let own = reader.own(NoteKind::Public);
    assert_eq!(own.current().len(), 2);
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// An agent's notes go with it when it is purged, and those noted in a channel with the channel
/// when its session is purged (`Dependent`).
#[tokio::test]
async fn notes_go_with_their_agent_and_with_their_channel_when_purged() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let other = world.agent("other", world.alice, &global).await;
    let session = world.shared_session(&[helper, other], &[]).await;
    let main = session.channels()[0].id();
    noted(&world, helper, main, NoteKind::Public, &["of the helper"]).await;
    noted(&world, other, main, NoteKind::Private, &["of the other"]).await;
    let hers = World::as_user(world.alice);
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
    let agents = world.kernel.agent_manager();
    let system = World::system();

    assert!(agents.delete(&hers, helper).await.unwrap());
    assert!(!stored(&world, helper, main).await.public.current().is_empty(), "kept while deleted");
    assert!(agents.purge(&system, helper).await.unwrap());
    assert!(stored(&world, helper, main).await.public.current().is_empty(), "purged with it");

    assert!(world.kernel.delete_session(&hers, session.id()).await.unwrap());
    assert!(!stored(&world, other, main).await.private.current().is_empty(), "kept while deleted");
    assert!(world.kernel.purge_session(&system, session.id()).await.unwrap());
    assert!(stored(&world, other, main).await.private.current().is_empty(), "purged with it");
    let notes = world.entity_store::<AgentNotes>();
    assert!(notes.get_deleted(&system, AgentNotesId::of(other, main)).await.is_err());
}

/// `/channel notes` (issue 574) shows what the agents noted in a channel, read as the channel's, by
/// their authors, each note with its number, an agent that noted nothing left out; in a channel
/// where nothing is noted, that nothing is.
#[tokio::test]
async fn channel_notes_shows_what_the_agents_noted_by_their_authors() {
    // Agents that run, so that they take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::configured(
        vec![Arc::new(NotesPlugin) as _],
        vec![Arc::new(answering)],
        |_| Ok(()),
        with_agent_notes,
    )
    .await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let helper = world.agent("helper", world.alice, &plain).await;
    let scout = world.agent("scout", world.alice, &plain).await;
    let runner = world.agent("runner", world.alice, &plain).await;
    let session = world.shared_session(&[helper, scout, runner], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let notes = ["The build needs Rust 1.80.", "Tests run with nextest."];
    noted(&world, helper, main.id(), NoteKind::Public, &notes).await;
    noted(&world, runner, main.id(), NoteKind::Public, &["Deploys on Fridays are off."]).await;
    noted(&world, scout, main.id(), NoteKind::Private, &["Its own."]).await;
    let alice = main.user_actor(world.alice).unwrap();

    let reply = alice.execute_command(None, "channel notes").await.expect("hers to read");
    assert_eq!(reply.visibility, CommandVisibility::Private, "answered to her alone");
    let board = "Noted in main:\n\n\
                 helper:\n\
                 - #1 The build needs Rust 1.80.\n\
                 - #2 Tests run with nextest.\n\n\
                 runner:\n\
                 - #1 Deploys on Fridays are off.";
    assert_eq!(reply.output.as_deref(), Some(board), "scout, who published nothing, left out");
    let named = alice.execute_command(None, "channel notes main").await.unwrap().output.unwrap();
    assert_eq!(named, board, "the channel named, the same");
    let side = ChannelSpec { components: quiet(), ..ChannelSpec::new("side") };
    session.create_channel(&World::as_user(world.alice), side).await.expect("hers to make");
    let other = alice.execute_command(None, "channel notes side").await.unwrap().output.unwrap();
    assert_eq!(other, "Nothing is noted in side.", "another channel named, not this one");
    let nowhere = alice.execute_command(None, "channel notes nowhere").await.expect_err("none");
    assert!(
        matches!(as_command_error(&nowhere), CommandError::InvalidArguments { .. }),
        "a channel that names nothing: {nowhere}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/channel notes` (issue 574) asks nothing reading the channel does not ask: bob, who reads
/// alice's channel, is shown what her agent noted in it, as the web UI shows it him; of a channel
/// he may not read, he is told what he is told of one that does not exist.
#[tokio::test]
async fn channel_notes_asks_what_reading_the_channel_asks() {
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::configured(
        vec![Arc::new(NotesPlugin) as _],
        vec![Arc::new(answering)],
        |_| Ok(()),
        with_agent_notes,
    )
    .await;
    let hers = world.personality("hers", Some(world.alice), &[]).await;
    let helper = world.agent("helper", world.alice, &hers).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    noted(&world, helper, main.id(), NoteKind::Public, &["noted for all"]).await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let private = ChannelSpec { components: quiet(), ..ChannelSpec::new("private") };
    session.create_channel(&World::as_user(world.alice), private).await.expect("hers to make");
    let bob = main.user_actor(world.bob).unwrap();

    for line in ["channel notes", "channel notes main"] {
        let (reply, asked) = world.asked(bob.execute_command(None, line)).await;
        let told = reply.expect("his to read").output.expect("answered to him");
        assert!(told.contains("helper:\n- #1 noted for all"), "/{line}: {told}");
        assert_eq!(
            asked.permissions(),
            // Beside reading the channel, as its view does, the notes read ask nothing more.
            permissions(&["bob: ShowCommand(alice's) yes", "bob: ExecuteCommand(alice's) yes"]),
            "/{line}: {asked:#?}"
        );
        let of_the_notes = asked.lines().into_iter().filter(|line| line.contains("Notes"));
        assert_eq!(of_the_notes.count(), 0, "/{line}: nothing of the notes: {asked:#?}");
    }
    let refused = |name: &'static str| {
        let bob = &bob;
        async move {
            let refused = bob.execute_command(None, &format!("channel notes {name}")).await;
            match as_command_error(&refused.expect_err("unusable")) {
                CommandError::InvalidArguments { reason, .. } => reason.replace(name, "_"),
                other => panic!("refused as invalid, not {other:?}"),
            }
        }
    };
    assert_eq!(
        refused("private").await,
        refused("nowhere").await,
        "one he may not read, as one that does not exist"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent knows its private notes of a channel it left through itself, by the flow rule alone,
/// also where its owner may not read that channel; its owner, reading through the channels, does
/// not reach them there.
#[tokio::test]
async fn an_agent_knows_its_private_notes_of_a_channel_its_owner_may_not_read() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.bob, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let hers = World::as_user(world.alice);
    let main = Arc::clone(&session.channels()[0]);
    let participants = vec![ActorId::User(world.alice), ActorId::Agent(helper)];
    let spec = ChannelSpec { participants, components: quiet(), ..ChannelSpec::new("hers") };
    let hers_alone = session.create_channel(&hers, spec).await.expect("hers to make");
    noted(&world, helper, hers_alone.id(), NoteKind::Private, &["noted in hers"]).await;
    noted(&world, helper, main.id(), NoteKind::Private, &["noted in main"]).await;
    hers_alone.remove_participant(&hers, ActorId::Agent(helper)).await.unwrap();

    let runtime = agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper)));
    let work = runtime.work(&work_for(ActorId::User(world.bob), main.classification()));
    let reader = work.reader::<dyn NotesReader>().await.unwrap();
    let known: Vec<_> = reader.own_private_elsewhere().await.into_iter().map(|c| c.name).collect();
    assert_eq!(known, ["hers"], "through itself, though bob may not read it");
    let by_owner = world
        .kernel
        .views(Viewer::new(World::as_user(world.bob)))
        .session(session.id())
        .await
        .unwrap()
        .private_notes_of(helper)
        .await
        .expect("his agent");
    let channels: Vec<_> = by_owner.iter().map(|found| found.channel.name().to_string()).collect();
    assert_eq!(channels, ["main"], "bob reaches them through the channels he reads");
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// What a turn staged of its notes the plugin checks as it commits it, all or none: a new note of a
/// number given or never reserved, or a change of a note that does not stand, is refused;
/// reclassifying asks the policy for the note's author, as the tool asks it.
#[tokio::test]
async fn a_change_of_notes_not_the_turns_to_make_is_refused_as_it_is_committed() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |_| Ok(())).await;
    let plain = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &plain).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = &session.channels()[0];
    noted(&world, helper, main.id(), NoteKind::Public, &["bob likes tea"]).await;
    let runtime = agent_runtime(participant_runtime_in(main, ActorId::Agent(helper)));
    let work = runtime.work(&work_for(ActorId::User(world.bob), main.classification()));
    let commit = |change: Change<NoteId>| {
        let work = &work;
        async move {
            let mut staged = StagedChanges::default();
            staged.push(&NoteChange { kind: NoteKind::Public, change }).unwrap();
            work.commit_staged(&staged, NoteChange::KIND, MessageId::new()).await
        }
    };
    let text = |id| Change::Add {
        id: NoteId(id),
        text: "again".to_string(),
        classification: Classification::CHANNEL_DEFAULT,
    };

    let writer = work.writer::<dyn NotesWriter>().await;
    let writer = writer.expect("its writer");
    let fresh = writer.reserve_id(NoteKind::Public).await.unwrap();
    assert_eq!(fresh, NoteId(2), "counted on from the notes as stored");
    commit(text(1)).await.expect_err("number 1 was given");
    commit(text(9)).await.expect_err("number 9 was never reserved");
    commit(Change::Remove { id: NoteId(7) }).await.expect_err("there is no note 7");
    let update = |id| Change::Update {
        id: NoteId(id),
        text: "changed".to_string(),
        classification: Classification::CHANNEL_DEFAULT,
    };
    commit(update(7)).await.expect_err("nor to update");
    let reclassify = Change::Reclassify { id: NoteId(7), classification: Classification::PUBLIC };
    commit(reclassify).await.expect_err("nor to reclassify");
    let above = Change::Add {
        id: fresh,
        text: "secret".to_string(),
        classification: Classification::general(Confidentiality::Confidential),
    };
    commit(above).await.expect_err("classified above the work");
    let mut both = StagedChanges::default();
    for change in [text(2), text(2)] {
        both.push(&NoteChange { kind: NoteKind::Public, change }).unwrap();
    }
    let twice = work.commit_staged(&both, NoteChange::KIND, MessageId::new());
    twice.await.expect_err("number 2 added twice, and the good first change not kept either");
    let standing = stored(&world, helper, main.id()).await.public.current();
    assert_eq!(standing.len(), 1, "nothing of it: all or none");
    assert_eq!(standing[0].text, "bob likes tea");
    commit(text(2)).await.expect("a number reserved and never given");
    let (allowed, asked) =
        world.asked(async { writer.may_reclassify(&Classification::PUBLIC).await }).await;
    let asked = asked.lines();
    assert!(allowed, "the author's to release");
    let reclassify = |line: &String| line.contains("ReclassifyNote(") && line.ends_with(" yes");
    assert!(asked.iter().any(reclassify), "asked of the policy: {asked:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An operation of the agent's that notes what it is given in its turn - and with `fail`, reserves
/// a number and then fails, so that nothing of it may stay: what a turn stages of the notes,
/// through the API a component stages by.
#[derive(Debug)]
struct Noting(OperationDescription);

impl Operation for Noting {
    fn description(&self) -> &OperationDescription {
        &self.0
    }
}

#[async_trait::async_trait]
impl Tool for Noting {
    async fn execute(
        &self,
        invocation: &Invocation<'_>,
        turn: &Turn<'_>,
    ) -> ToolResult<ToolOutput> {
        let failed = |reason: String| ToolError::ExecutionFailed(reason);
        let writer =
            turn.writer::<dyn NotesWriter>().await.ok_or_else(|| failed("no notes".into()))?;
        let id = writer.reserve_id(NoteKind::Public).await.map_err(|e| failed(e.to_string()))?;
        let classification = turn.situation().label();
        let text = invocation.arguments["text"].as_str().unwrap_or_default();
        let change = Change::Add { id, text: format!("jotted {text}"), classification };
        let jotted = ToolOutput::from(Value::String("Jotted.".to_string()))
            .stage(&NoteChange { kind: NoteKind::Public, change })?;
        if text == "fail" {
            return Err(failed("it was told to".to_string()));
        }
        Ok(jotted)
    }
}

/// What a turn staged of the notes is committed only when the turn completes: of an agent's
/// operation carried out, what it noted stands; of one that failed, which brings nothing to take
/// over (issue 667), nothing, and the number it reserved is not given again.
#[tokio::test]
async fn what_a_turn_given_up_noted_is_not_committed() {
    let world =
        World::with(vec![Arc::new(NotesPlugin)], vec![Arc::new(InternalAgents)], |registry| {
            register_scripted(registry, "silent", vec![Message::new(Classification::PUBLIC)])?;
            registry.register(
                ComponentKind::new("test_noting").provides::<dyn ToolProvider>(),
                |_descriptor, _context| {
                    let jot = Noting(OperationDescription {
                        summary: Some("Jots.".to_string()),
                        parameters: Parameters::new([Parameter::optional("text")]),
                        ..OperationDescription::new(OperationName::fixed("jot"))
                    });
                    let tools = FixedTools::new("Jots.".to_string(), vec![Arc::new(jot)]);
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn ToolProvider>(Arc::new(tools));
                    Ok(facets)
                },
            )?;
            Ok(())
        })
        .await;
    let jotting = personality_with(&world, "jotting", "silent", &["test_noting"]).await;
    let helper = world.agent("helper", world.alice, &jotting).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();
    let texts = || async {
        let notes = stored(&world, helper, main.id()).await;
        notes.public.current().into_iter().map(|n| (n.id.0, n.text)).collect::<Vec<_>>()
    };

    alice.execute_command(None, "jot @helper this").await.expect("sent to the agent");
    call_answered(&mut hers).await;
    let committed = |expected: Vec<(u32, String)>, what| async move {
        let held = async || (texts().await == expected).then_some(());
        eventually(Duration::from_secs(5), what, held).await;
    };
    committed(vec![(1, "jotted this".to_string())], "committed with its turn").await;
    alice.execute_command(None, "jot @helper fail").await.expect("sent to the agent");
    let failed = call_answered(&mut hers).await;
    assert_eq!(failed.status, ToolResultStatus::Failed, "{failed:?}");
    alice.execute_command(None, "jot @helper again").await.expect("sent to the agent");
    call_answered(&mut hers).await;
    let after = vec![(1, "jotted this".to_string()), (3, "jotted again".to_string())];
    committed(after, "nothing of the failed one; 2 was reserved by it").await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
