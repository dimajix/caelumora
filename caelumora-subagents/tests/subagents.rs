//! Sub-agents through the whole kernel (issue 558): the plugin and the library joined to the world
//! of the security suite (`caelumora_kernel::testing`), an agent starting a sub-agent by its tool,
//! given back what it answered, asking it again and ending it through the writer bound to its work.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use caelumora_agents::external::testing::{register_remote, ScriptedExternalAgent};
use caelumora_agents::external::{ExternalAgentError, ExternalEvent};
use caelumora_agents::library::AgentsLibrary;
use caelumora_agents::testing::{
    agent_runtime, calling, prompts_with, register_answering, register_scripted, work_for, Answer,
};
use caelumora_agents::tool::ToolProvider;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::library::Library;
use caelumora_api::operation::tool_text;
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope};
use caelumora_domain::agent::{
    Agent, AgentChannelState, AgentId, Personality, PersonalityId, PersonalityKind,
};
use caelumora_domain::channel::{ThreadId, ThreadOrigin};
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::config::AppConfig;
use caelumora_domain::external_agent::TaskId;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::Invoker;
use caelumora_domain::query::Query;
use caelumora_domain::role::RoleId;
use caelumora_domain::scope::Scope;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::work::TurnId;
use caelumora_kernel::channel::{ChannelLoop, ThreadSpec};
use caelumora_kernel::component::testing::{built, descriptor};
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{
    approval_put, call_answered, participant_runtime_in, World, STAFF,
};
use caelumora_subagents::component::{
    ASK_SUBAGENT, END_SUBAGENT, START_SUBAGENT, SUBAGENTS_KIND, SUBAGENT_SHORT_FORM,
};
use caelumora_subagents::extension::{SubAgentError, SubAgentWriter};
use caelumora_subagents::library::SubagentsLibrary;
use caelumora_subagents::plugin::SubagentsPlugin;
use caelumora_subagents::{NAMESPACE, PROMPTS, SUBAGENTS};
use std::sync::Arc;
use tokio::sync::Semaphore;

fn said(text: &str) -> Message {
    Message {
        role: MessageRole::Assistant,
        content: Some(text.to_string()),
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    }
}

/// The world with sub-agents, whose model "leading" answers `leading`, one per call, and then
/// none - a turn that calls it again never ends -, whose model "researching" answers what it is
/// given, whose model "remarking" remarks on a tool it calls before it answers - "found it", if it
/// was given its brief framed as one (issue 619) -, and whose model "silent" answers nothing.
async fn world(leading: Vec<Answer>) -> World {
    configured_world(leading, |_| Ok(()), |_| {}).await
}

/// The world `world` makes, with the kind "remote" too: `remote`, the remote agent an external
/// personality's agents are (issue 591).
async fn world_with_remote(leading: Vec<Answer>, remote: Arc<ScriptedExternalAgent>) -> World {
    let register = |registry: &mut ComponentRegistry| register_remote(registry, "remote", remote);
    configured_world(leading, register, |_| {}).await
}

/// The world `world` makes, with the kinds `register` registers too, its configuration changed by
/// `configure` before the kernel is built.
async fn configured_world(
    leading: Vec<Answer>,
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice>,
    configure: impl FnOnce(&mut AppConfig),
) -> World {
    let libraries: [&dyn Library; 2] = [&AgentsLibrary, &SubagentsLibrary];
    let register = |registry: &mut ComponentRegistry| -> Result<(), RegisteredTwice> {
        register(registry)?;
        register_answering(registry, "leading", leading)?;
        register_scripted(registry, "researching", vec![said("found it"), said("found more")])?;
        let remark = Message {
            content: Some("First I look around.".to_string()),
            ..calling("look_around", serde_json::json!({}))
        };
        let remarked: Answer = Box::new(move |_| remark.clone());
        let answered: Answer = Box::new(|messages| {
            let framed = messages.iter().filter_map(|m| m.content.as_deref());
            match framed.into_iter().any(|text| text.contains("gave you this brief")) {
                true => said("found it"),
                false => said("not told it was a brief"),
            }
        });
        register_answering(registry, "remarking", vec![remarked, answered])?;
        register_answering(registry, "silent", Vec::new())?;
        Ok(())
    };
    World::configured(&[&SubagentsPlugin], &libraries, register, configure).await
}

/// What the model "leading" answers to start a researcher, ask it again in the turn that reads
/// its first answer, and leave it without a word in the turn that reads its second.
fn leading_a_researcher() -> Vec<Answer> {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start = calling(
        START_SUBAGENT,
        serde_json::json!({ "personality": "researcher", "brief": "Find it." }),
    );
    let ask_again: Answer = Box::new(|messages| {
        let thread = started(messages);
        calling(ASK_SUBAGENT, serde_json::json!({ "thread": thread, "text": "And more?" }))
    });
    vec![
        fixed(start),
        fixed(said("started")),
        ask_again,
        fixed(said("asked")),
        fixed(said("thanks")),
    ]
}

/// The result of the tool `name`, as the model was given it among `messages`.
fn result_of(messages: &[Message], name: &str) -> serde_json::Value {
    let results = messages.iter().flat_map(|message| &message.tool_results);
    let mut called = results.filter(|result| result.tool_name == name);
    let result = called.find_map(|result| serde_json::from_str(&result.content).ok());
    result.unwrap()
}

/// The thread `start_subagent` returned, as the model was given its result among `messages`.
fn started(messages: &[Message]) -> ThreadId {
    serde_json::from_value(result_of(messages, START_SUBAGENT)["thread"].clone()).unwrap()
}

/// The personality `name` of `owner`, with `components` and of `kind`.
async fn personality(
    world: &World,
    name: &str,
    owner: UserId,
    kind: PersonalityKind,
    components: Vec<ComponentDescriptor>,
) -> Personality {
    let mut personality = Personality {
        kind,
        components: ComponentConfig { component_nodes: components },
        ..world.personality(name, Some(owner), &[]).await
    };
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.update(&World::system(), &mut personality).await.unwrap();
    personality
}

/// The writer of sub-agents bound to the work of `actor` in `main`, asked by `user`.
async fn writer_of(
    main: &Arc<ChannelLoop>,
    actor: ActorId,
    user: UserId,
) -> Arc<dyn SubAgentWriter> {
    let runtime = agent_runtime(participant_runtime_in(main, actor));
    let internal = Classification::general(Confidentiality::Internal);
    let work = runtime.work(&work_for(ActorId::User(user), internal));
    work.writer::<dyn SubAgentWriter>().await.unwrap()
}

/// A session of alice's with a lead of hers, whose agents do not answer - no turn ends, so that no
/// sub-agent is let go meanwhile -, and a personality "researcher" to start them of: the session,
/// its main channel and the lead.
async fn silent_lead(world: &World) -> (Arc<SessionLoop>, Arc<ChannelLoop>, ActorId) {
    let silent = || vec![ComponentDescriptor::new("model", "leading")];
    let internal = PersonalityKind::Internal;
    personality(world, "researcher", world.alice, internal, silent()).await;
    let leading = personality(world, "leading", world.alice, internal, silent()).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    (session, main, ActorId::Agent(lead))
}

/// The world `world` makes with `max_open` and `max_depth` as the plugin's section of the
/// configuration.
async fn limited_world(leading: Vec<Answer>, max_open: usize, max_depth: usize) -> World {
    let limits = serde_json::json!({ "max_open": max_open, "max_depth": max_depth });
    let configure = |config: &mut AppConfig| {
        config.plugins.insert(SUBAGENTS.to_string(), limits);
    };
    configured_world(leading, |_| Ok(()), configure).await
}

/// Issue 558: an agent starts a sub-agent of a personality its tool lists - a new agent, named by
/// an adjective and the personality, in a thread of its own at the call -, is given back to read
/// what it answered, and asks it again in the turn that read it (issue 598), and is given that back
/// too, each result telling it that nothing more is needed until the answer (issue 616); the turn
/// that reads the second answer leaves it without a word, which lets it go: the session follower
/// closes its thread with it - let go, the agent deleted -, and nothing is left to ask or to end. A
/// thread without one of the work's is none to ask.
#[tokio::test]
async fn an_agent_starts_a_sub_agent_asks_it_again_as_it_reads_its_answer_and_lets_it_go() {
    let world = world(leading_a_researcher()).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let alice = world.alice;
    let internal = PersonalityKind::Internal;
    personality(&world, "researcher", alice, internal, vec![model("researching")]).await;
    let subagents = ComponentDescriptor {
        params: serde_json::json!({ "personalities": ["researcher"] }),
        ..ComponentDescriptor::new("subagents", SUBAGENTS_KIND)
    };
    let leading =
        personality(&world, "leading", alice, internal, vec![model("leading"), subagents]).await;
    let lead_id = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead_id], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead_id);

    main.user_actor(world.alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    let given_back = |text: &'static str| {
        move |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, message, .. }
                    if *recipient == lead && message.content.as_deref() == Some(text)
            )
        }
    };
    // The lead's turn that reads the second answer ends without a word: the thread is closed.
    let closed = |e: &Envelope| {
        matches!(
            e.event,
            ActorEvent::ThreadClosed { .. } if e.context.sender_id != lead
        )
    };
    let entries = main.history_once(|entries| entries.iter().any(closed)).await;
    let thread = entries
        .iter()
        .find_map(|e| match &e.event {
            ActorEvent::ThreadOpened { thread, .. } if e.context.sender_id == lead => Some(*thread),
            _ => None,
        })
        .expect("opened by the lead");
    let briefs: Vec<(ActorId, Option<&str>)> = entries
        .iter()
        .filter_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message }
                if e.context.sender_id == ActorId::Delegate(thread)
                    && message.sender_id == lead =>
            {
                Some((*recipient, message.content.as_deref()))
            }
            _ => None,
        })
        .collect();
    let texts: Vec<Option<&str>> = briefs.iter().map(|(_, text)| *text).collect();
    assert_eq!(texts, [Some("Find it."), Some("And more?")], "asked again as it read the first");
    let second = entries.iter().position(given_back("found more")).expect("given back");
    let finished = entries[second..]
        .iter()
        .position(
            |e| matches!(e.event, ActorEvent::TurnFinished { .. } if e.context.sender_id == lead),
        )
        .expect("the turn that read it ended");
    let closing = entries[second..].iter().position(closed).expect("closed");
    assert!(finished < closing, "closed once the turn that read it ended: {entries:?}");
    let sub_agent = briefs[0].0.as_agent_id().expect("an agent");
    let agents = world.entity_store::<Agent>();
    let deleted = agents.get_deleted(&World::system(), sub_agent).await.expect("deleted");
    let name = deleted.entity.name.name.to_string();
    assert!(name.ends_with("-researcher"), "an adjective and the personality: {name}");
    assert!(!main.channel().lists(ActorId::Agent(sub_agent)), "let go");
    let state = world.store.state_store().get::<AgentChannelState>((lead_id, main.id())).await;
    let messages = state.unwrap().unwrap().record.transcript.messages(ThreadId::line(main.id()));
    let prompts = prompts_with(NAMESPACE, PROMPTS);
    let told = |key| tool_text(&prompts, NAMESPACE, SUBAGENTS_KIND, key, ()).unwrap();
    let start = result_of(&messages, START_SUBAGENT);
    assert_eq!(start["started"], told("started"), "the result says what to do meanwhile");
    let ask = result_of(&messages, ASK_SUBAGENT);
    assert_eq!(ask["thread"], start["thread"], "asked the one started");
    assert_eq!(ask["asked"], told("asked"), "the result says what to do meanwhile");

    let writer = writer_of(&main, lead, world.alice).await;
    let refused = writer
        .ask(thread, "Still there?".to_string(), ThreadId::line(main.id()), TurnId::new())
        .await
        .unwrap_err();
    assert!(matches!(refused, SubAgentError::NoSubAgent(_)), "none to ask: {refused}");
    let refused = writer.end(thread, ThreadId::line(main.id())).await.unwrap_err();
    assert!(matches!(refused, SubAgentError::NoSubAgent(_)), "nor to end: {refused}");

    let origin = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let refused =
        writer.start("nobody", origin, "Find it.".to_string(), TurnId::new()).await.unwrap_err();
    assert!(matches!(refused, SubAgentError::UnknownPersonality(_)), "{refused}");
    let elsewhere = ThreadId::new();
    let refused = writer
        .ask(elsewhere, "Hello?".to_string(), ThreadId::line(main.id()), TurnId::new())
        .await
        .unwrap_err();
    assert!(matches!(refused, SubAgentError::NoSubAgent(_)), "{refused}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 591: an agent starts a sub-agent of an external personality, whose remote agent is given
/// the brief and takes a task on that outlives the request: the agent is given back that the answer
/// follows - the brief stays open over the turn that reads it, no word of the agent's being due -,
/// then the task's later end as the answer, and the turn that reads that leaves the sub-agent
/// without a word, which lets it go.
#[tokio::test]
async fn an_external_sub_agent_s_late_answer_is_given_back_to_the_agent_that_started_it() {
    let reset = ExternalAgentError::Connection {
        endpoint: "https://remote.example".to_string(),
        reason: "reset".to_string(),
    };
    let request = vec![Ok(ExternalEvent::Started(TaskId("t-1".to_string()))), Err(reset)];
    let task_end = vec![
        Ok(ExternalEvent::Message("found far away".to_string())),
        Ok(ExternalEvent::Completed),
    ];
    // The request is answered at once, the task followed after it only once let.
    let gate = Arc::new(Semaphore::new(1));
    let remote = ScriptedExternalAgent::answering(vec![request]).resuming(vec![task_end]);
    let remote = Arc::new(remote.gated(Arc::clone(&gate)));
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start = calling(
        START_SUBAGENT,
        serde_json::json!({ "personality": "remote", "brief": "Find it." }),
    );
    let leading =
        vec![fixed(start), fixed(said("started")), fixed(said("noted")), fixed(said("thanks"))];
    let world = world_with_remote(leading, Arc::clone(&remote)).await;
    let alice = world.alice;
    let remote_agent = vec![ComponentDescriptor::new("remote", "remote")];
    let external = PersonalityKind::External;
    let mut remote_one = personality(&world, "remote", alice, external, remote_agent).await;
    // Cleared as its owner, for the channels of the world: an external personality that names no
    // roles is limited to what is public.
    remote_one.roles = Some(vec![*STAFF]);
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.update(&World::system(), &mut remote_one).await.unwrap();
    let subagents = ComponentDescriptor {
        params: serde_json::json!({ "personalities": ["remote"] }),
        ..ComponentDescriptor::new("subagents", SUBAGENTS_KIND)
    };
    let components = vec![ComponentDescriptor::new("model", "leading"), subagents];
    let internal = PersonalityKind::Internal;
    let leading = personality(&world, "leading", alice, internal, components).await;
    let lead_id = world.agent("lead", alice, &leading).await;
    let session = world.session_of(&[], &[lead_id], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead_id);

    main.user_actor(alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    // Where the lead answered being told that the answer follows, once the turn that read it ended.
    let noted = |entries: &[Envelope]| {
        let said = entries.iter().position(|e| {
            matches!(
                &e.event,
                ActorEvent::CompleteMessageGenerated(message)
                    if message.content.as_deref() == Some("noted")
            )
        });
        let ended = |e: &Envelope| {
            matches!(
                &e.event,
                ActorEvent::TurnFinished { .. } if e.context.sender_id == lead
            )
        };
        said.filter(|at| entries[*at..].iter().any(ended))
    };
    main.history_once(|entries| noted(entries).is_some()).await;
    gate.add_permits(1);
    let closed = |e: &Envelope| {
        matches!(
            e.event,
            ActorEvent::ThreadClosed { .. } if e.context.sender_id != lead
        )
    };
    let entries = main.history_once(|entries| entries.iter().any(closed)).await;
    let given_back: Vec<(usize, Option<&str>)> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, e)| match &e.event {
            ActorEvent::GivenToRead { recipient, message }
                if *recipient == lead && matches!(e.context.sender_id, ActorId::Delegate(_)) =>
            {
                Some((at, message.content.as_deref()))
            }
            _ => None,
        })
        .collect();
    let prompts = prompts_with(NAMESPACE, PROMPTS);
    let follows = prompts.render("kernel.delegation_deferred", ()).unwrap();
    let texts: Vec<Option<&str>> = given_back.iter().map(|(_, text)| *text).collect();
    assert_eq!(texts, [Some(follows.as_str()), Some("found far away")], "told it follows, then it");
    let closing = entries.iter().position(closed).unwrap();
    assert!(
        noted(&entries).unwrap() < given_back[1].0 && given_back[1].0 < closing,
        "the brief stayed open over the turn that read that it follows: {entries:?}"
    );
    let sent: Vec<String> =
        remote.sent.lock().unwrap()[0].1.said.iter().map(|said| said.text.clone()).collect();
    let briefed = sent.iter().any(|text| text.contains("Find it."));
    assert!(briefed, "its remote agent is given the brief: {sent:?}");
    world.kernel.stop_session(&World::as_user(alice), session.id()).await.unwrap();
}

/// Issue 558: the agent of a participant who does not own the session starts a sub-agent - made by
/// its owner, founded into the thread and delegated to in the kernel's name -, without the right to
/// change the session or the channel; and it alone asks or ends it, not another of the same owner.
#[tokio::test]
async fn an_agent_of_one_who_does_not_own_the_session_starts_a_sub_agent() {
    // A lead that does not answer: the sub-agents' work is its writer's alone.
    let world = world(Vec::new()).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let bob = world.bob;
    let internal = PersonalityKind::Internal;
    personality(&world, "researcher", bob, internal, vec![model("researching")]).await;
    let leading = personality(&world, "leading", bob, internal, vec![model("leading")]).await;
    let lead = world.agent("bobs-lead", world.bob, &leading).await;
    let other = world.agent("bobs-other", world.bob, &leading).await;
    let session = world.shared_session(&[lead, other], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead);

    let writer = writer_of(&main, lead, world.bob).await;
    let origin = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let (started, asked) = world
        .asked(writer.start("researcher", origin, "Find it.".to_string(), TurnId::new()))
        .await;
    let asked = asked.lines();
    started.expect("started");
    for line in [
        "bob as bobs-lead: CreateAgent(bob's) yes",
        "bob as bobs-lead: OpenThreadChannel(alice's) yes",
    ] {
        assert!(asked.contains(&line.to_string()), "{line}: {asked:?}");
    }
    assert!(
        !asked.iter().any(|line| line.contains(": Update")),
        "neither the session nor the channel is changed in bob's name: {asked:?}"
    );

    let thread = main
        .history_entries()
        .await
        .iter()
        .find_map(|e| match &e.event {
            ActorEvent::ThreadOpened { thread, .. } => Some(*thread),
            _ => None,
        })
        .expect("opened");
    let theirs = writer_of(&main, ActorId::Agent(other), world.bob).await;
    let refused = theirs
        .ask(thread, "Mine now?".to_string(), ThreadId::line(main.id()), TurnId::new())
        .await
        .unwrap_err();
    assert!(matches!(refused, SubAgentError::NoSubAgent(_)), "not another's to ask: {refused}");
    let refused = theirs.end(thread, ThreadId::line(main.id())).await.unwrap_err();
    assert!(matches!(refused, SubAgentError::NoSubAgent(_)), "nor to end: {refused}");
    let (ended, asked) = world.asked(writer.end(thread, ThreadId::line(main.id()))).await;
    let asked = asked.lines();
    ended.expect("ended by bob's agent");
    for asks in [": LeaveSession(", ": DeleteAgent("] {
        assert!(asked.iter().any(|line| line.contains(asks)), "{asks}: {asked:?}");
    }
    assert!(
        !asked.iter().any(|line| line.contains(": Update")),
        "ended without changing the session or the channel in bob's name: {asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 642: an agent taking part in a channel its owner may not read starts a sub-agent there -
/// opening its thread is acting in the conversation, which a participant does as itself -, while
/// its owner reaches not even the session.
#[tokio::test]
async fn an_agent_whose_owner_may_not_read_the_channel_starts_a_sub_agent_in_it() {
    // A lead that does not answer: the sub-agents' work is its writer's alone.
    let world = world(Vec::new()).await;
    let carol = world.carol;
    let silent = || vec![ComponentDescriptor::new("model", "leading")];
    let internal = PersonalityKind::Internal;
    personality(&world, "researcher", carol, internal, silent()).await;
    // Hers, shared with alice, who takes the lead into her session.
    let mut leading = Personality {
        kind: internal,
        components: ComponentConfig { component_nodes: silent() },
        ..world.personality("leading", Some(carol), &[world.alice]).await
    };
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.update(&World::system(), &mut leading).await.unwrap();
    let lead = world.agent("carols-lead", carol, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let origin = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };

    let writer = writer_of(&main, ActorId::Agent(lead), carol).await;
    let (started, asked) = world
        .asked(writer.start("researcher", origin, "Find it.".to_string(), TurnId::new()))
        .await;
    let asked = asked.lines();
    started.expect("started");
    let opening = "carol as carols-lead: OpenThreadChannel(alice's) yes".to_string();
    assert!(asked.contains(&opening), "{asked:?}");

    let hers = World::as_user(carol);
    let (refused, asked) =
        world.asked(session.open_thread(&hers, main.id(), ThreadSpec::new(origin))).await;
    refused.expect_err("carol does not read the channel");
    assert_eq!(asked.lines(), ["carol: GetSession(alice's) no"], "nor reaches its session");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 558: the personality of a sub-agent is found as the kernel finds one by name from the
/// work's channel - the innermost its owner may read, one of the channel's over a global one; one
/// they may not read is none.
#[tokio::test]
async fn a_personality_is_found_from_the_channel_innermost_first() {
    // A lead that does not answer: the sub-agents' work is its writer's alone.
    let world = world(Vec::new()).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    let outer =
        personality(&world, "researcher", world.alice, internal, vec![model("researching")]).await;
    personality(&world, "secret", world.bob, internal, vec![model("researching")]).await;
    let leading =
        personality(&world, "leading", world.alice, internal, vec![model("leading")]).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead);
    let place = Scope::ChannelScope { session_id: session.id(), channel_id: main.id() };
    let mut inner = Personality {
        id: PersonalityId::new(),
        name: ScopedName::new("researcher", place).unwrap(),
        ..outer
    };
    let personalities = &world.kernel.entity_stores().personalities;
    personalities.create(&World::system(), &mut inner).await.unwrap();

    let writer = writer_of(&main, lead, world.alice).await;
    let origin = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let refused =
        writer.start("secret", origin, "Find it.".to_string(), TurnId::new()).await.unwrap_err();
    assert!(matches!(refused, SubAgentError::UnknownPersonality(_)), "not hers: {refused}");
    let thread = writer
        .start("researcher", origin, "Find it.".to_string(), TurnId::new())
        .await
        .expect("started");
    let sub_agent = main.delegation(thread).await.and_then(|held| held.recipient.as_agent_id());
    let agents = world.entity_store::<Agent>();
    let stored = agents.get(&World::system(), sub_agent.expect("started")).await.unwrap();
    assert_eq!(stored.personality_id, inner.id, "the channel's researcher, not the global one");

    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 593: starting a sub-agent is one procedure, undone if a step fails - here opening its
/// thread, at a thread that is not open, after its agent was made: no agent of it is left.
#[tokio::test]
async fn a_start_that_fails_leaves_no_agent() {
    // A lead that does not answer: the sub-agents' work is its writer's alone.
    let world = world(Vec::new()).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    personality(&world, "researcher", world.alice, internal, vec![model("researching")]).await;
    let leading =
        personality(&world, "leading", world.alice, internal, vec![model("leading")]).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let writer = writer_of(&main, ActorId::Agent(lead), world.alice).await;
    let agents = || async {
        let listed = world.entity_store::<Agent>().list(&World::system(), &Query::all()).await;
        listed.unwrap().items.len()
    };
    let before = agents().await;

    let nowhere = ThreadOrigin { thread: ThreadId::new(), message: MessageId::new() };
    writer
        .start("researcher", nowhere, "Find it.".to_string(), TurnId::new())
        .await
        .expect_err("not open");
    assert_eq!(agents().await, before, "the agent it made is deleted again");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 591: an external personality that names no roles is limited to what is public - started
/// as a sub-agent in an internal channel, it is refused as its thread takes it in - told as a
/// failure, since the writer does not ask it before -, and no agent of it is left.
#[tokio::test]
async fn an_external_sub_agent_cleared_for_what_is_public_alone_is_refused_and_leaves_no_agent() {
    let world = world_with_remote(Vec::new(), Arc::new(ScriptedExternalAgent::default())).await;
    let alice = world.alice;
    let external = PersonalityKind::External;
    let remote_agent = vec![ComponentDescriptor::new("remote", "remote")];
    personality(&world, "remote", alice, external, remote_agent).await;
    let internal = PersonalityKind::Internal;
    let model = vec![ComponentDescriptor::new("model", "leading")];
    let leading = personality(&world, "leading", alice, internal, model).await;
    let lead = world.agent("lead", alice, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let writer = writer_of(&main, ActorId::Agent(lead), alice).await;
    let agents = || async {
        let listed = world.entity_store::<Agent>().list(&World::system(), &Query::all()).await;
        listed.unwrap().items.len()
    };
    let before = agents().await;

    let origin = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let refused =
        writer.start("remote", origin, "Find it.".to_string(), TurnId::new()).await.unwrap_err();
    let not_cleared =
        matches!(&refused, SubAgentError::Failed(told) if told.contains("not cleared"));
    assert!(not_cleared, "refused as it is taken in: {refused:?}");
    assert_eq!(agents().await, before, "the agent it made is deleted again");
    world.kernel.stop_session(&World::as_user(alice), session.id()).await.unwrap();
}

/// Issue 558: starting a sub-agent asks for approval only where the component is configured so;
/// asking and ending one never do; a component without a personality to start is no component.
#[tokio::test]
async fn starting_a_sub_agent_asks_for_approval_as_configured() {
    let world = world(Vec::new()).await;
    let tools = async |params: serde_json::Value| {
        built::<dyn ToolProvider>(&world.kernel, descriptor("subagents", SUBAGENTS_KIND, params))
            .await
    };
    let asks = async |mode: serde_json::Value| {
        let params =
            serde_json::json!({ "personalities": ["researcher"], "requires_approval": mode });
        let provider = tools(params).await.unwrap();
        provider.tools().iter().map(|tool| tool.description().requires_approval).collect::<Vec<_>>()
    };
    assert_eq!(asks(serde_json::json!(true)).await, [true, false, false], "start alone");
    assert_eq!(asks(serde_json::json!("unless_read_only")).await, [true, false, false]);
    assert_eq!(asks(serde_json::json!(false)).await, [false, false, false]);
    let unconfigured = tools(serde_json::json!({ "personalities": ["researcher"] })).await.unwrap();
    assert!(!unconfigured.tools()[0].description().requires_approval, "unless configured");
    assert!(tools(serde_json::json!({ "personalities": [] })).await.is_err(), "one to start");
}

/// Issue 616: an agent ends a sub-agent by its tool in the turn that read its answer, and is told
/// so with the thread it ended - repeated here by its model -; the thread is closed.
#[tokio::test]
async fn an_agent_ends_a_sub_agent_by_its_tool_and_is_told_so() {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start = calling(
        START_SUBAGENT,
        serde_json::json!({ "personality": "researcher", "brief": "Find it." }),
    );
    let end: Answer = Box::new(|messages| {
        calling(END_SUBAGENT, serde_json::json!({ "thread": started(messages) }))
    });
    let repeat: Answer = Box::new(|messages| {
        let ended = result_of(messages, END_SUBAGENT);
        let same = ended["thread"] == result_of(messages, START_SUBAGENT)["thread"];
        said(if same { ended["ended"].as_str().unwrap_or_default() } else { "another thread" })
    });
    let world = world(vec![fixed(start), fixed(said("started")), end, repeat]).await;
    let (session, main, _) = commanded_lead(&world, "researching").await;

    main.user_actor(world.alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    let prompts = prompts_with(NAMESPACE, PROMPTS);
    let told = tool_text(&prompts, NAMESPACE, SUBAGENTS_KIND, "ended", ()).unwrap();
    main.thread_said_in(&told).await;
    let closed = |e: &Envelope| matches!(&e.event, ActorEvent::ThreadClosed { .. });
    assert!(main.history_entries().await.iter().any(closed), "its thread closed");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// How the calls of `ask_subagent` among `messages` ended, in the order called: "ok", or the status
/// they failed with and what the model was told.
fn asked(messages: &[Message]) -> Vec<String> {
    let results = messages.iter().flat_map(|message| &message.tool_results);
    let called = results.filter(|result| result.tool_name == ASK_SUBAGENT);
    let told = called.map(|result| {
        serde_json::from_str::<serde_json::Value>(&result.content).unwrap_or_default()
    });
    let ended = told.map(|told| match (told["status"].as_str(), told["message"].as_str()) {
        (Some(status), Some(message)) => format!("{status}: {message}"),
        (Some(status), None) => status.to_string(),
        (None, _) => "ok".to_string(),
    });
    ended.collect()
}

/// Why `ask_subagent` is refused in the turn that gave the sub-agent a brief.
fn briefed_already() -> String {
    let prompts = prompts_with(NAMESPACE, PROMPTS);
    tool_text(&prompts, NAMESPACE, SUBAGENTS_KIND, "briefed_already", ()).unwrap()
}

/// Whether `ended`, how a call of `ask_subagent` ended (`asked`), is its refusal in the turn that
/// gave the sub-agent a brief.
fn refused_as_briefed(ended: &str) -> bool {
    ended.starts_with("failed: ") && ended.ends_with(&briefed_already())
}

/// Issue 616: an agent that asks its sub-agent again in the turn that started it is refused - the
/// answer cannot come before the turn ends -, told so as a failure with what to do instead, and
/// nothing more is delegated.
#[tokio::test]
async fn an_agent_asking_in_the_turn_that_started_its_sub_agent_is_refused_and_told_why() {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start = calling(
        START_SUBAGENT,
        serde_json::json!({ "personality": "researcher", "brief": "Find it." }),
    );
    let ask: Answer = Box::new(|messages| {
        let asking = serde_json::json!({ "thread": started(messages), "text": "Are you done?" });
        calling(ASK_SUBAGENT, asking)
    });
    let judge: Answer = Box::new(|messages| {
        let refused = matches!(asked(messages).as_slice(), [ended] if refused_as_briefed(ended));
        said(if refused { "refused" } else { "asked" })
    });
    let world = world(vec![fixed(start), ask, judge]).await;
    let (session, main, lead) = commanded_lead(&world, "silent").await;

    main.user_actor(world.alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    main.thread_said_in("refused").await;
    let opened = main.history_entries().await.into_iter().find_map(|e| match e.event {
        ActorEvent::ThreadOpened { thread, .. } if e.context.sender_id == ActorId::Agent(lead) => {
            Some(thread)
        }
        _ => None,
    });
    let delegation = main.delegation(opened.expect("opened")).await.expect("delegated");
    let briefs: Vec<_> = delegation.briefs.iter().map(|b| b.message.content.as_deref()).collect();
    assert_eq!(briefs, [Some("Find it.")], "the brief alone, unanswered");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 616: in a step of the turn that read its answer, a sub-agent is asked once - the second
/// call for it refused -, whatever brief another one was given in the turn.
#[tokio::test]
async fn a_sub_agent_is_asked_once_in_a_turn_whatever_another_is_given() {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let starting = || {
        let start = serde_json::json!({ "personality": "researcher", "brief": "Find it." });
        calling(START_SUBAGENT, start).tool_calls
    };
    let start = Message { tool_calls: starting(), ..said("") };
    // Another sub-agent started, then the first asked twice, in one step.
    let start_and_ask_twice: Answer = Box::new(move |messages| {
        let asking = |text: &str| serde_json::json!({ "thread": started(messages), "text": text });
        let calls = [
            starting(),
            calling(ASK_SUBAGENT, asking("And more?")).tool_calls,
            calling(ASK_SUBAGENT, asking("Anything else?")).tool_calls,
        ];
        let mut calls = calls.concat();
        for (id, call) in calls.iter_mut().enumerate() {
            call.id = Some(id.to_string());
        }
        Message { tool_calls: calls, ..said("") }
    });
    let judge: Answer = Box::new(|messages| {
        let asked_once = matches!(
            asked(messages).as_slice(),
            [first, second] if first == "ok" && refused_as_briefed(second)
        );
        said(if asked_once { "asked once" } else { "asked otherwise" })
    });
    let answers = vec![fixed(start), fixed(said("started")), start_and_ask_twice, judge];
    let world = world(answers).await;
    let (session, main, _) = commanded_lead(&world, "researching").await;

    main.user_actor(world.alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    main.thread_said_in("asked once").await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 690: a sub-agent is asked and ended from the thread it was started in alone, where what
/// it answers is given back - so that a turn of its giver elsewhere cannot brief it while the turn
/// that started it waits, which would then pass the guard of issue 616 with a brief of its own.
#[tokio::test]
async fn a_sub_agent_is_asked_and_ended_from_where_it_was_started_alone() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = silent_lead(&world).await;
    let writer = writer_of(&main, lead, world.alice).await;
    let line = ThreadId::line(main.id());
    let origin = ThreadOrigin { thread: line, message: MessageId::new() };
    let waiting = TurnId::new();
    let thread = writer.start("researcher", origin, "Find it.".to_string(), waiting).await;
    let thread = thread.expect("started in the line");

    let elsewhere = ThreadId::new();
    let asked = writer.ask(thread, "And there?".to_string(), elsewhere, TurnId::new()).await;
    assert!(matches!(asked, Err(SubAgentError::NotWhereStarted(_))), "not elsewhere: {asked:?}");
    let asked = writer.ask(thread, "Done?".to_string(), line, waiting).await;
    assert!(
        matches!(asked, Err(SubAgentError::BriefedInTurn(_))),
        "the turn that started it, going on, still gives it one brief: {asked:?}"
    );
    let ended = writer.end(thread, elsewhere).await;
    assert!(
        matches!(ended, Err(SubAgentError::NotWhereStarted(_))),
        "nor ended elsewhere: {ended:?}"
    );
    writer.end(thread, line).await.expect("ended from where it was started");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 616: what a sub-agent is given before it answered waits behind its brief, and is answered
/// after it, on its own: both answers are given back, one after the other.
#[tokio::test]
async fn what_a_sub_agent_is_asked_before_it_answered_is_answered_after_it() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = commanded_lead(&world, "researching").await;
    let lead = ActorId::Agent(lead);
    let writer = writer_of(&main, lead, world.alice).await;
    let origin = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let thread = writer
        .start("researcher", origin, "Find it.".to_string(), TurnId::new())
        .await
        .expect("started");
    writer
        .ask(thread, "And more?".to_string(), ThreadId::line(main.id()), TurnId::new())
        .await
        .expect("waits behind the brief");

    let given_back = |entries: &[Envelope]| -> Vec<Option<String>> {
        let given = entries.iter().filter_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message, .. } if *recipient == lead => {
                Some(message.content.clone())
            }
            _ => None,
        });
        given.collect()
    };
    let entries = main.history_once(|entries| given_back(entries).len() == 2).await;
    let answers = [Some("found it".to_string()), Some("found more".to_string())];
    assert_eq!(given_back(&entries), answers, "each on its own, in order");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 597: unless the operator allows more, a sub-agent starts none of its own - refused before
/// anything is made.
#[tokio::test]
async fn a_sub_agent_starts_none_of_its_own_by_default() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = silent_lead(&world).await;
    let line = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };

    let led = writer_of(&main, lead, world.alice).await;
    let thread = led
        .start("researcher", line, "Find it.".to_string(), TurnId::new())
        .await
        .expect("started");
    let sub_agent = main.delegation(thread).await.expect("delegated").recipient;
    let theirs = writer_of(&main, sub_agent, world.alice).await;
    let origin = ThreadOrigin { thread, message: MessageId::new() };
    let refused = theirs.start("researcher", origin, "And you?".to_string(), TurnId::new()).await;
    assert!(matches!(refused, Err(SubAgentError::TooDeep(1))), "{refused:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 597: sub-agents are started within the limits of the plugin's section of the
/// configuration - no deeper than `max_depth`, no more open at once in a tree than `max_open`,
/// each refused before an agent is made -; one ended makes room for another.
#[tokio::test]
async fn sub_agents_are_started_within_the_limits_the_operator_set() {
    let world = limited_world(Vec::new(), 2, 2).await;
    let (session, main, lead) = silent_lead(&world).await;
    let agents = || async {
        let listed = world.entity_store::<Agent>().list(&World::system(), &Query::all()).await;
        listed.unwrap().items.len()
    };
    let deleted = || async {
        let agents = world.entity_store::<Agent>();
        let listed = agents.list_deleted(&World::system(), &Query::all()).await;
        listed.unwrap().items.len()
    };
    let origin = |thread| ThreadOrigin { thread, message: MessageId::new() };
    let line = origin(ThreadId::line(main.id()));
    let brief = || "Find it.".to_string();

    let led = writer_of(&main, lead, world.alice).await;
    let first = led.start("researcher", line, brief(), TurnId::new()).await.expect("started");
    let first_agent = main.delegation(first).await.expect("delegated").recipient;
    let firsts = writer_of(&main, first_agent, world.alice).await;
    let second =
        firsts.start("researcher", origin(first), brief(), TurnId::new()).await.expect("two deep");
    let second_agent = main.delegation(second).await.expect("delegated").recipient;
    let seconds = writer_of(&main, second_agent, world.alice).await;
    let before = (agents().await, deleted().await);

    let refused = seconds.start("researcher", origin(second), brief(), TurnId::new()).await;
    assert!(matches!(refused, Err(SubAgentError::TooDeep(2))), "{refused:?}");
    let refused = led.start("researcher", line, brief(), TurnId::new()).await;
    assert!(matches!(refused, Err(SubAgentError::TooMany(2))), "two open in the tree: {refused:?}");
    assert_eq!((agents().await, deleted().await), before, "no agent made, nor deleted again");

    firsts.end(second, first).await.expect("ended");
    led.start("researcher", line, brief(), TurnId::new()).await.expect("room for another");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 597: a sub-agent let go - left without a word in the turn that read its answer (issue
/// 598) - counts no more, though its thread is not closed yet: here with nobody to close it.
#[tokio::test]
async fn a_sub_agent_let_go_counts_no_more() {
    let world = limited_world(leading_a_researcher(), 1, 1).await.unfollowed();
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    personality(&world, "researcher", world.alice, internal, vec![model("researching")]).await;
    let subagents = ComponentDescriptor {
        params: serde_json::json!({ "personalities": ["researcher"] }),
        ..ComponentDescriptor::new("subagents", SUBAGENTS_KIND)
    };
    let components = vec![model("leading"), subagents];
    let leading = personality(&world, "leading", world.alice, internal, components).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead);

    main.user_actor(world.alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    // The lead's turn that read the second answer ended: its delegation let go.
    let read_the_second = |entries: &[Envelope]| {
        let given_back = entries.iter().position(|e| {
            matches!(
                &e.event,
                ActorEvent::GivenToRead { recipient, message, .. }
                    if *recipient == lead && message.content.as_deref() == Some("found more")
            )
        });
        given_back.is_some_and(|at| {
            entries[at..].iter().any(|e| {
                matches!(
                    e.event,
                    ActorEvent::TurnFinished { .. } if e.context.sender_id == lead
                )
            })
        })
    };
    let entries = main.history_once(read_the_second).await;
    let thread = entries
        .iter()
        .find_map(|e| match &e.event {
            ActorEvent::ThreadOpened { thread, .. } if e.context.sender_id == lead => Some(*thread),
            _ => None,
        })
        .expect("opened by the lead");
    let delegation = main.delegation(thread).await.expect("not closed: nobody closes it");
    assert!(delegation.is_let_go(), "let go");

    let line = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let led = writer_of(&main, lead, world.alice).await;
    led.start("researcher", line, "Find more.".to_string(), TurnId::new())
        .await
        .expect("the one let go not counted");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 597: a sub-agent is cleared no wider than the agent that starts it - of a lead limited to
/// a role, one of a personality that limits nothing, or that names another role besides, even one
/// its owner does not hold, is refused; one limited as the lead is, started.
#[tokio::test]
async fn a_sub_agent_is_cleared_no_wider_than_the_agent_that_starts_it() {
    let world = world(Vec::new()).await;
    let silent = || vec![ComponentDescriptor::new("model", "leading")];
    let limited = async |name: &str, roles: Option<Vec<RoleId>>| {
        let internal = PersonalityKind::Internal;
        let mut limited = Personality {
            roles,
            ..personality(&world, name, world.alice, internal, silent()).await
        };
        let personalities = &world.kernel.entity_stores().personalities;
        personalities.update(&World::system(), &mut limited).await.unwrap();
        limited
    };
    let leading = limited("leading", Some(vec![*STAFF])).await;
    limited("unlimited", None).await;
    limited("other", Some(vec![*STAFF, RoleId::new()])).await;
    limited("staff", Some(vec![*STAFF])).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let line = ThreadOrigin { thread: ThreadId::line(main.id()), message: MessageId::new() };
    let writer = writer_of(&main, ActorId::Agent(lead), world.alice).await;

    for wider in ["unlimited", "other"] {
        let refused = writer.start(wider, line, "Find it.".to_string(), TurnId::new()).await;
        assert!(matches!(refused, Err(SubAgentError::ClearedWider(_))), "{wider}: {refused:?}");
    }
    writer
        .start("staff", line, "Find it.".to_string(), TurnId::new())
        .await
        .expect("limited as the lead");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A session of alice's with a lead of hers, that starts sub-agents of "researcher", "assistant"
/// and "research assistant" - personalities nobody has, but the first - by its tools and its
/// command, and a "researcher" of hers, whose model is `researching`: the session, its main
/// channel and the lead.
async fn commanded_lead(
    world: &World,
    researching: &str,
) -> (Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    personality(world, "researcher", world.alice, internal, vec![model(researching)]).await;
    let subagents = ComponentDescriptor {
        params: serde_json::json!({
            "personalities": ["researcher", "assistant", "research assistant"]
        }),
        ..ComponentDescriptor::new("subagents", SUBAGENTS_KIND)
    };
    let components = vec![model("leading"), subagents];
    let leading = personality(world, "leading", world.alice, internal, components).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.shared_session(&[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    (session, main, lead)
}

/// Issues 596, 645: an agent's owner has it start a sub-agent by `/subagent`, the short form of
/// `start_subagent` - her call, which the agent makes in a turn of its own, the thread hanging at
/// the message carrying it, in the line it was issued in -; what the sub-agent answers is given
/// back to the agent there, which responds, and, leaving it without a word, lets it go.
#[tokio::test]
async fn an_owner_has_an_agent_start_a_sub_agent_by_command() {
    let thanks: Answer = Box::new(|_| said("thanks"));
    let world = world(vec![thanks]).await;
    let (session, main, lead_id) = commanded_lead(&world, "researching").await;
    let lead = ActorId::Agent(lead_id);
    let line = ThreadId::line(main.id());
    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();

    let line_of_command = format!("{SUBAGENT_SHORT_FORM} @lead researcher Find it.");
    alice.execute_command(None, &line_of_command).await.expect("hers");
    let started = call_answered(&mut hers).await;
    assert!(started.status.is_ok() && started.content.contains("thread"), "{started:?}");
    let closed = |e: &Envelope| {
        matches!(
            e.event,
            ActorEvent::ThreadClosed { .. } if e.context.sender_id != lead
        )
    };
    let entries = main.history_once(|entries| entries.iter().any(closed)).await;
    let (thread, origin) = entries
        .iter()
        .find_map(|e| match &e.event {
            ActorEvent::ThreadOpened { thread, origin } if e.context.sender_id == lead => {
                Some((*thread, *origin))
            }
            _ => None,
        })
        .expect("opened by the lead");
    assert_eq!(origin.thread, line, "where the command was issued");
    let brief = entries.iter().any(|e| {
        matches!(
            &e.event,
            ActorEvent::GivenToRead { message, .. }
                if e.context.sender_id == ActorId::Delegate(thread)
                    && message.sender_id == lead
                    && message.content.as_deref() == Some("Find it.")
        )
    });
    assert!(brief, "the brief delegated by the lead: {entries:?}");
    let given_back = entries.iter().position(|e| {
        matches!(
            &e.event,
            ActorEvent::GivenToRead { recipient, message, .. }
                if *recipient == lead && message.content.as_deref() == Some("found it")
        )
    });
    assert!(given_back.is_some(), "given back to the lead: {entries:?}");
    assert_eq!(main.thread_said_in("thanks").await, line, "the lead responded in the line");
    let state = world.store.state_store().get::<AgentChannelState>((lead_id, main.id())).await;
    let messages = state.unwrap().unwrap().record.transcript.messages(line);
    let calling =
        messages.iter().find(|m| m.id == origin.message).expect("hung at the call's message");
    let [call] = calling.tool_calls.as_slice() else { panic!("her call: {calling:?}") };
    assert_eq!(
        (calling.sender_id, call.invoker, call.function_name.as_str()),
        (lead, Invoker::Person(world.alice), START_SUBAGENT),
        "the lead's, on her word"
    );
    let arguments = serde_json::json!({ "personality": "researcher", "brief": "Find it." });
    assert_eq!(call.arguments, arguments, "as her line gave them");
    let recorded = entries.iter().any(|e| {
        matches!(
            &e.event,
            ActorEvent::CompleteMessageGenerated(message) if message.id == origin.message
        )
    });
    assert!(recorded, "the call recorded: {entries:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 619: a sub-agent is given its brief framed as one, and of the turn it answers it in, the
/// agent that started it is given back the answer alone, not the remark it made before calling a
/// tool.
#[tokio::test]
async fn a_sub_agent_gives_back_its_answer_without_its_remarks() {
    let thanks: Answer = Box::new(|_| said("thanks"));
    let world = world(vec![thanks]).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    personality(&world, "remarker", world.alice, internal, vec![model("remarking")]).await;
    let subagents = ComponentDescriptor {
        params: serde_json::json!({ "personalities": ["remarker"] }),
        ..ComponentDescriptor::new("subagents", SUBAGENTS_KIND)
    };
    let components = vec![model("leading"), subagents];
    let leading = personality(&world, "leading", world.alice, internal, components).await;
    let lead_id = world.agent("lead", world.alice, &leading).await;
    let session = world.shared_session(&[lead_id], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead_id);

    let alice = main.user_actor(world.alice).unwrap();
    let line_of_command = format!("{SUBAGENT_SHORT_FORM} @lead remarker Find it.");
    alice.execute_command(None, &line_of_command).await.expect("hers");
    let closed = |e: &Envelope| {
        matches!(
            e.event,
            ActorEvent::ThreadClosed { .. } if e.context.sender_id != lead
        )
    };
    let entries = main.history_once(|entries| entries.iter().any(closed)).await;
    let given_back: Vec<Option<&str>> = entries
        .iter()
        .filter_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message, .. } if *recipient == lead => {
                Some(message.content.as_deref())
            }
            _ => None,
        })
        .collect();
    assert_eq!(given_back, [Some("found it")], "the answer alone: {entries:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issues 596, 645: arguments that name no personality the component lists, or give no brief, are
/// answered as invalid, saying what is wanted - a line gives the personality as its first word, so
/// not one whose name holds a space -; a start the kernel refuses opens no thread; and bob, who
/// takes part but does not answer for the agent, has his `/subagent` put to whoever does - nothing
/// starts meanwhile.
#[tokio::test]
async fn a_sub_agent_is_started_by_command_on_a_listed_personality_alone() {
    // A lead that does not answer: a call wakes nobody.
    let world = world(Vec::new()).await;
    let (session, main, lead_id) = commanded_lead(&world, "researching").await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");

    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();
    for (args, wanted) in [
        ("nobody Find it.", "'nobody' is none of the personalities to start a sub-agent of"),
        ("researcher", "it takes <personality> <brief>"),
        // Listed, but a line gives its first word alone.
        ("research assistant Find it.", "'research' is none of the personalities"),
        // Listed, but a personality nobody has, which the kernel does not find.
        ("assistant Find it.", "no personality 'assistant'"),
    ] {
        let line = format!("{SUBAGENT_SHORT_FORM} @lead {args}");
        alice.execute_command(None, &line).await.expect("sent");
        let answered = call_answered(&mut hers).await;
        assert!(
            !answered.status.is_ok() && answered.content.contains(wanted),
            "{line}: {answered:?}"
        );
        let told = &answered.content;
        assert!(!told.contains("research assistant"), "{line}: what a line gives alone: {told}");
    }
    let bob = main.user_actor(world.bob).unwrap();
    let line = format!("{SUBAGENT_SHORT_FORM} @lead researcher Find it.");
    bob.execute_command(None, &line).await.expect("his to ask for");
    approval_put(&mut hers).await;

    let entries = main.history_entries().await;
    let opened = entries.iter().any(|e| matches!(&e.event, ActorEvent::ThreadOpened { .. }));
    assert!(!opened, "no thread opened: {entries:?}");
    let state = world.store.state_store().get::<AgentChannelState>((lead_id, main.id())).await;
    let transcript = state.unwrap().unwrap().record.transcript;
    let given = transcript.messages(ThreadId::line(main.id()));
    assert!(given.iter().all(|m| m.sender_id != ActorId::User(world.alice)), "{given:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 596: what the writer refuses a start by `/subagent` - here a depth the operator allows
/// none at - is answered as a refusal, as the tool answers its model, not as a failure.
#[tokio::test]
async fn a_start_by_command_refused_is_answered_as_a_refusal() {
    let world = limited_world(Vec::new(), 5, 0).await;
    let (session, main, _) = commanded_lead(&world, "researching").await;
    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();

    let line = format!("{SUBAGENT_SHORT_FORM} @lead researcher Find it.");
    alice.execute_command(None, &line).await.expect("sent");
    let answered = call_answered(&mut hers).await;
    assert_eq!(answered.status, ToolResultStatus::Forbidden, "a refusal, not a failure");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
