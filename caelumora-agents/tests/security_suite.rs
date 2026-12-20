//! The agents' part of the security suite (issues 198, 370): what agents do in someone's name -
//! their tool calls, commands, readings and the answers of agents that run elsewhere - tested in
//! the world of the kernel's suite with the agents' library (`caelumora_agents::testing`). As the
//! kernel's part: users with different permissions doing different things, through the whole
//! kernel - the stores checking with the ownership policy, the `SessionRegister`, running channels
//! and the views - as a frontend would. What the system starts from is put into the store as the
//! system, as a setup would; everything a user does goes through the public API, in that user's
//! name.
//!
//! The policy records every question it is asked (`Recorder`): a test of an action asserts the
//! permissions asked in a user's name (`Checks::permissions`), which the action needs, and the
//! questions in order only where the order is its point (issue 633); the order every action keeps
//! is checked over each record. Each test names the scenario or action of issue 198 it checks; the
//! issue says what is expected and why.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use anyhow::Error;
use async_trait::async_trait;
use caelumora_agents::components::channel_history::CHANNEL_HISTORY_KIND;
use caelumora_agents::external::{
    ExternalAgent, ExternalAgentResult, ExternalEvent, ExternalStream, OutboundMessage,
};
use caelumora_agents::library::AgentsLibrary;
use caelumora_agents::testing as agent_testing;
use caelumora_agents::testing::{
    about_invoking_operations, calling, register_scripted, ONCE_MODEL_KIND,
};
use caelumora_agents::tool::sleep::SLEEP_KIND;
use caelumora_agents::tool::{FixedTools, Invocation, Tool, ToolOutput, ToolProvider, ToolResult};
use caelumora_agents::turn::Turn;
use caelumora_api::command::CommandError;
use caelumora_api::component::{ComponentFacets, ComponentKind, Params};
use caelumora_api::model::{LanguageModelClient, ModelProfileProvider, ModelResult};
use caelumora_api::operation::Operation;
use caelumora_api::reader::ViewError;
use caelumora_api::workspace::WorkspaceError;
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope, Rejection};
use caelumora_domain::agent::{
    Agent, AgentChannelState, AgentId, HearsDuringTurn, HearsFrom, OthersWords, Personality,
    PersonalityKind,
};
use caelumora_domain::approval::{
    Approval, ApprovalDecision, ApprovalRule, ApprovalRuleId, ApprovalStatus, ApprovalStrategy,
    ArgumentMatcher, Reach, RuleDecision, ToolMatcher,
};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::channel::{ChannelId, HistoryAccess};
use caelumora_domain::component::testing::{make_bundle, make_components};
use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::{Classification, Confidentiality, Visibility};
use caelumora_domain::context::ModelProfile;
use caelumora_domain::external_agent::{ConversationId, TaskId};
use caelumora_domain::group::GroupId;
use caelumora_domain::history::HistoryPage;
use caelumora_domain::inquiry::{Answer, Asked, Inquiry, InquiryId, InquiryReply};
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageEvent, MessageId};
use caelumora_domain::operation::{
    CallVisibility, Invoker, OperationDescription, Parameter, Parameters, ValueSchema,
};
use caelumora_domain::query::Query;
use caelumora_domain::question::{Addressee, Questions};
use caelumora_domain::remote::{RemoteAuthConfig, RemoteEndpoint};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::secret::{SecretError, Secrets};
use caelumora_domain::security::{AclEntry, Grant, Secured, Subject};
use caelumora_domain::session::SessionId;
use caelumora_domain::snapshot::PersonalitySnapshot;
use caelumora_domain::store::StoreError;
use caelumora_domain::template::{ScopeTemplate, SessionTemplateId, WorkspaceTemplate};
use caelumora_domain::tool::testing::{make_tool_call, make_tool_description};
use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::value::secret_ref::SecretRef;
use caelumora_domain::work::TurnId;
use caelumora_domain::workspace::WorkspaceChoice;
use caelumora_functions::echo::ECHO_KIND;
use caelumora_functions::library::FunctionsLibrary;
use caelumora_kernel::actor::user::ChannelWatch;
use caelumora_kernel::channel::testing::as_command_error;
use caelumora_kernel::channel::{ChannelError, ChannelLoop};
use caelumora_kernel::component::BUNDLE_REF_KIND;
use caelumora_kernel::project::ProjectSpec;
use caelumora_kernel::session::{ChannelSpec, SessionError, SessionLoop, SessionSpec};
use caelumora_kernel::testing::{
    approval_put, asked_for, attributes, call_answered, denied, lines, not_found, permissions,
    quiet, shown, shown_where, workspace, World, STAFF,
};
use caelumora_kernel::view::{AgentView, ChannelView, Viewer, WorkspaceView};
use caelumora_kernel::workspace::WorkspaceSpec;
use futures::stream;
use futures::stream::BoxStream;
use futures::StreamExt;
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time;

// --- Personalities and agents ---------------------------------------------

/// P2: a personality shared with the user, or the system's, makes an agent
/// of the user; its owner gets no say over that agent.
#[tokio::test]
async fn a_shared_personality_makes_an_agent_of_whoever_uses_it() {
    let world = agent_testing::world().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let global = world.personality("global", None, &[]).await;
    for personality in [&shared, &global] {
        let template = world
            .template(Some(world.alice), &[], personality.name.name.as_str(), personality)
            .await;
        let session = world
            .kernel
            .create_session_from_template(
                &World::as_user(world.alice),
                template,
                SessionSpec::default(),
            )
            .await
            .expect("hers to use");
        let agents = world
            .kernel
            .entity_stores()
            .agents
            .list(&World::as_user(world.alice), &Query::all())
            .await
            .map(|page| page.items)
            .unwrap();
        let agent =
            agents.iter().find(|a| a.personality_id == personality.id).expect("an agent of hers");
        assert_eq!(
            agent.security_attributes.owner_id,
            ActorId::User(world.alice),
            "owned by who made it"
        );
        let gone = world
            .kernel
            .entity_stores()
            .agents
            .get(&World::as_user(world.bob), agent.id)
            .await
            .expect_err("not bob's to read");
        assert!(matches!(gone, StoreError::NotFound { .. }), "{gone}");
        let mut renamed =
            Agent { name: ScopedName::new("taken", Scope::GlobalScope).unwrap(), ..agent.clone() };
        assert!(
            world
                .kernel
                .entity_stores()
                .agents
                .update(&World::as_user(world.bob), &mut renamed)
                .await
                .is_err(),
            "nor his to change, though the personality is his"
        );
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}

/// P3: an agent whose owner may no longer read its personality - a share
/// withdrawn - is not run: its session opens without it.
#[tokio::test]
async fn an_agent_whose_personality_was_withdrawn_is_left_out_of_its_channel() {
    let world = agent_testing::world().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let session = world.shared_session(&[helper], &[]).await;
    let channel = session.channels()[0].id();
    assert!(
        world
            .participants(world.alice, session.id(), channel)
            .await
            .contains(&ActorId::Agent(helper)),
        "it runs while shared"
    );
    assert!(session.channels()[0].participant_ids().contains(&ActorId::Agent(helper)));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[]), ..shared };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .expect("bob owns it");

    let reopened = world
        .kernel
        .open_session(&World::as_user(world.alice), session.id())
        .await
        .expect("the session still opens");
    assert!(
        !reopened.channels()[0].participant_ids().contains(&ActorId::Agent(helper)),
        "the agent is not run"
    );
    assert!(
        reopened.channels()[0].participant_ids().contains(&ActorId::User(world.alice)),
        "everyone else is"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// P3b: an agent whose personality is gone is not run either; its session
/// opens without it.
#[tokio::test]
async fn an_agent_whose_personality_is_gone_is_left_out_of_its_channel() {
    let world = agent_testing::world().await;
    let bobs = world.personality("bobs", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &bobs).await;
    let session = world.shared_session(&[helper], &[]).await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    world
        .kernel
        .entity_stores()
        .personalities
        .delete(&World::as_user(world.bob), bobs.id, &Removal::now(ActorId::User(world.bob)))
        .await
        .expect("bob deletes his personality");

    let reopened = world
        .kernel
        .open_session(&World::as_user(world.alice), session.id())
        .await
        .expect("the session still opens");
    assert!(
        !reopened.channels()[0].participant_ids().contains(&ActorId::Agent(helper)),
        "the agent is not run"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// P3c (issue 406): who sees a running agent's reasoning follows its
/// personality as it was last taken in - by whatever asks for it, here an
/// agent of it being added -, not as it was when the agent's actor was built.
#[tokio::test]
async fn who_sees_a_running_agents_reasoning_follows_its_personality_as_last_taken_in() {
    use caelumora_domain::message::MessageRole;
    let answer = Message {
        role: MessageRole::Assistant,
        content: Some("an answer".to_string()),
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "answering", vec![answer])
    })
    .await;
    let mut answering = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "answering")],
        },
        reasoning_visibility: Visibility::Channel,
        ..world.personality("answering", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut answering)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &answering).await;
    let other = world.agent("other", world.alice, &answering).await;
    let session = world.shared_session(&[helper], &[other]).await;
    let main = Arc::clone(&session.channels()[0]);
    let mut owners = Personality { reasoning_visibility: Visibility::Owner, ..answering };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut owners).await.unwrap();

    let into = Some((main.id(), HistoryAccess::All));
    session
        .add_participant(&World::as_user(world.alice), ActorId::Agent(other), into)
        .await
        .expect("it may run");
    let alice = main.user_actor(world.alice).expect("she takes part");
    let mut watch = alice.watch();
    alice
        .send_message(None, Some("@helper hello".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let answered = loop {
        let ActorEvent::CompleteMessageGenerated(answered) =
            shown(&mut watch, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        if answered.sender_id == ActorId::Agent(helper) {
            break answered;
        }
    };
    assert_eq!(answered.reasoning_visibility, Visibility::Owner, "as its personality says now");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// C1 (issue 417): what only an agent's owner sees of its answer - its
/// reasoning, here - enters the channel and is recorded with it, and
/// reaches nobody else: not bob live, not bob on a page, not an agent that
/// joins later and catches up. Read as the agent - what its owner reads of
/// what it saw -, the record holds it.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn what_only_an_agents_owner_sees_is_recorded_and_reaches_nobody_else() {
    use caelumora_domain::history::{Reader, Takes};
    use caelumora_domain::message::MessageRole;
    let answer = Message {
        role: MessageRole::Assistant,
        content: Some("an answer".to_string()),
        reasoning: Some("weighing".to_string()),
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "answering", vec![answer])
    })
    .await;
    let mut owners = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "answering")],
        },
        reasoning_visibility: Visibility::Owner,
        ..world.personality("answering", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut owners).await.unwrap();
    let helper = world.agent("helper", world.alice, &owners).await;
    let other = world.agent("other", world.alice, &owners).await;
    let session = world.shared_session(&[helper], &[other]).await;
    let main = Arc::clone(&session.channels()[0]);
    let mut his = main.user_actor(world.bob).expect("he takes part").watch();

    main.user_actor(world.alice)
        .expect("she takes part")
        .send_message(None, Some("@helper hello".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let answered = loop {
        let ActorEvent::CompleteMessageGenerated(answered) =
            shown(&mut his, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        if answered.sender_id == ActorId::Agent(helper) {
            break answered;
        }
    };
    assert_eq!(
        (answered.content.as_deref(), answered.reasoning.as_deref()),
        (Some("an answer"), None),
        "bob is given the answer live, not its owner's reasoning"
    );

    let histories = world.kernel.history_store();
    let key = main.id();
    let recorded = time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some((_, item)) = histories
                .said(
                    key,
                    &Reader::participant(ActorId::Agent(helper), Takes::Threads),
                    answered.id,
                )
                .await
                .unwrap()
            {
                break item.envelope.event;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("recorded");
    assert_eq!(
        recorded.said().and_then(|m| m.reasoning.as_deref()),
        Some("weighing"),
        "the record holds it, for the agent"
    );
    let for_bob = world
        .kernel
        .views(Viewer::new(World::as_user(world.bob)))
        .channel(session.id(), main.id())
        .await
        .unwrap();
    let page = for_bob.history_page(None, 10).await.unwrap();
    let on_his_page = page
        .events()
        .filter_map(ActorEvent::said)
        .find(|m| m.id == answered.id)
        .expect("on bob's page");
    assert_eq!(on_his_page.reasoning, None, "nor on a page");
    assert_eq!(for_bob.message(answered.id).await.unwrap().reasoning, None, "nor read by its id");

    let into = Some((main.id(), HistoryAccess::All));
    session
        .add_participant(&World::as_user(world.alice), ActorId::Agent(other), into)
        .await
        .expect("it may run");
    let caught_up = time::timeout(Duration::from_secs(5), async {
        loop {
            let state = world
                .kernel
                .state_store()
                .get::<AgentChannelState>((other, main.id()))
                .await
                .unwrap()
                .unwrap_or_default();
            if let Some(message) = state
                .record
                .transcript
                .messages(ThreadId::line(main.id()))
                .into_iter()
                .find(|m| m.id == answered.id)
            {
                break message;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("caught up with");
    assert_eq!(
        (caught_up.content.as_deref(), caught_up.reasoning),
        (Some("an answer"), None),
        "an agent that joins later is given what everybody was"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// C2 (issue 628): a call whose arguments are the owner's withholds them,
/// not the reasoning that leads to it, which the agent may have of what the
/// channel holds: bob is given helper's reasoning as it streams, though
/// helper could call such a tool, and with its answer - a call whose
/// arguments are the owner's without them, one that is the owner's whole
/// left out.
#[tokio::test]
async fn a_call_whose_arguments_are_the_owners_withholds_them_not_the_reasoning() {
    let (streamed, called) = shown_of_a_call_of(CallVisibility::CALL_ONLY).await;
    assert_eq!(streamed.as_deref(), Some("weighing"), "bob is given the reasoning as it streams");
    assert_eq!(called.reasoning.as_deref(), Some("weighing"), "and with the answer");
    let arguments: Vec<&Value> = called.tool_calls.iter().map(|call| &call.arguments).collect();
    assert_eq!(arguments, [&Value::Null], "but not what the call was made with");

    let (streamed, called) = shown_of_a_call_of(CallVisibility::HIDDEN).await;
    assert_eq!(streamed.as_deref(), Some("weighing"));
    assert_eq!(called.reasoning.as_deref(), Some("weighing"));
    assert!(called.tool_calls.is_empty(), "a call that is the owner's whole is left out");
}

/// What bob is shown of the answer of alice's agent `helper` that calls its
/// tool `keep`, of `visibility`, with reasoning: the reasoning it streamed,
/// and the answer as it is complete.
async fn shown_of_a_call_of(visibility: CallVisibility) -> (Option<String>, Message) {
    let (world, session, helper) = asked_to_keep(visibility, Visibility::Channel).await;
    let main = Arc::clone(&session.channels()[0]);
    let mut his = main.user_actor(world.bob).expect("he takes part").watch();

    main.user_actor(world.alice)
        .expect("she takes part")
        .send_message(None, Some("@helper keep it".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let ActorEvent::PartialMessageGenerated(part) =
        shown(&mut his, "PartialMessageGenerated").await
    else {
        unreachable!()
    };
    let called = loop {
        let ActorEvent::CompleteMessageGenerated(called) =
            shown(&mut his, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        if called.sender_id == ActorId::Agent(helper) {
            break called;
        }
    };
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    (part.reasoning, called)
}

/// A world of alice and bob in a session of its own, which bob opened, with alice's agent
/// `helper`, whose model calls its tool `keep`, of `visibility`, once, with reasoning of
/// `reasoning_visibility`: the world, the session and the agent.
async fn asked_to_keep(
    visibility: CallVisibility,
    reasoning_visibility: Visibility,
) -> (World, Arc<SessionLoop>, AgentId) {
    let call = Message {
        reasoning: Some("weighing".to_string()),
        ..calling("keep", serde_json::json!({ "what": "teal" }))
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, ONCE_MODEL_KIND, vec![call])?;
        let tools = ComponentKind::new("keeping").provides::<dyn ToolProvider>();
        registry.register(tools, move |_, _| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(Keeping::tools(visibility)));
            Ok(facets)
        })?;
        Ok(())
    })
    .await;
    let mut keeping = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", ONCE_MODEL_KIND),
                ComponentDescriptor::new("keeping", "keeping"),
            ],
        },
        reasoning_visibility,
        ..world.personality("keeping", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut keeping)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &keeping).await;
    let session = world.shared_session(&[helper], &[]).await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    (world, session, helper)
}

/// C3 (issue 628): reasoning that is the owner's streams through the
/// channel to whoever may read the agent's context, and to nobody else:
/// alice, helper's owner, is given it as it streams, marked as hers; bob,
/// who takes part as well, is given nothing of it.
#[tokio::test]
async fn the_owners_reasoning_streams_to_whoever_may_read_the_agents_context_alone() {
    use caelumora_domain::message::MessageRole;
    let answer = Message {
        role: MessageRole::Assistant,
        content: Some("an answer".to_string()),
        reasoning: Some("weighing".to_string()),
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "answering", vec![answer])
    })
    .await;
    let mut owners = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "answering")],
        },
        reasoning_visibility: Visibility::Owner,
        ..world.personality("answering", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut owners).await.unwrap();
    let helper = world.agent("helper", world.alice, &owners).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut hers = main.user_actor(world.alice).expect("she takes part").watch();
    let mut his = main.user_actor(world.bob).expect("he takes part").watch();

    main.user_actor(world.alice)
        .expect("she takes part")
        .send_message(None, Some("@helper hello".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let given_her = streamed_by(&mut hers, helper).await;
    let reasoning: Vec<_> =
        given_her.iter().map(|m| (m.reasoning.as_deref(), m.reasoning_visibility)).collect();
    assert_eq!(reasoning, [(Some("weighing"), Visibility::Owner)], "alice, marked as hers");
    let given_him = streamed_by(&mut his, helper).await;
    assert!(given_him.is_empty(), "nothing for bob: {given_him:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// C4 (issues 628, 651): who is given an agent's reasoning that is the owner's as it streams is
/// asked of the policy anew in each of its turns, in each user's own name, on the system's word -
/// the channel asks it on its own, no action of theirs: alice, helper's owner, may read its
/// context, bob may not - asked as its first answer streams, and again as its second does.
#[tokio::test]
async fn who_is_given_the_owners_reasoning_is_asked_anew_in_each_turn() {
    use caelumora_domain::message::MessageRole;
    let answer = |reasoning: &str| Message {
        role: MessageRole::Assistant,
        content: Some("an answer".to_string()),
        reasoning: Some(reasoning.to_string()),
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "answering", vec![answer("first"), answer("second")])
    })
    .await;
    let mut owners = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "answering")],
        },
        reasoning_visibility: Visibility::Owner,
        ..world.personality("answering", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut owners).await.unwrap();
    let helper = world.agent("helper", world.alice, &owners).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let alice = main.user_actor(world.alice).expect("she takes part");
    let mut hers = alice.watch();
    let asked_for_context = |asked: Vec<String>| -> Vec<String> {
        let mut asked: Vec<String> =
            asked.into_iter().filter(|line| line.contains("ReadContextAgent")).collect();
        asked.sort();
        asked
    };
    let both = lines(&[
        "alice, asked by system: ReadContextAgent(alice's) yes",
        "bob, asked by system: ReadContextAgent(alice's) no",
    ]);

    for (said, reasoning) in [("@helper hello", "first"), ("@helper again", "second")] {
        let (streamed, asked) = world
            .recorded(async {
                alice.send_message(None, Some(said.to_string()), None, Vec::new()).await.unwrap();
                streamed_by(&mut hers, helper).await
            })
            .await;
        let given: Vec<Option<&str>> = streamed.iter().map(|m| m.reasoning.as_deref()).collect();
        assert_eq!(given, [Some(reasoning)], "alice is given it");
        assert_eq!(asked_for_context(asked.lines()), both, "asked as {said:?} is answered");
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// C5 (issues 630, 651): whoever may read an agent's context is given what only its owner sees -
/// its reasoning with the complete message, and a call that is the owner's whole with its result -,
/// and every read of the history gives them the same, also of a message of which nothing is
/// published: alice, helper's owner, is given it live, on a page and by its id, marked as hers,
/// with the call and its result; bob, who takes part as well, is given nothing of them, live or
/// from the history.
#[tokio::test]
async fn what_only_the_owner_sees_reaches_whoever_may_read_the_agents_context_in_the_history_too() {
    let (world, session, helper) = asked_to_keep(CallVisibility::HIDDEN, Visibility::Owner).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = main.user_actor(world.alice).expect("she takes part");
    let mut hers = alice.watch();
    let mut his = main.user_actor(world.bob).expect("he takes part").watch();

    alice.send_message(None, Some("@helper keep it".to_string()), None, Vec::new()).await.unwrap();
    let thought = loop {
        let ActorEvent::CompleteMessageGenerated(thought) =
            shown(&mut hers, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        if thought.sender_id == ActorId::Agent(helper) {
            break thought;
        }
    };
    let as_given = |m: &Message| (m.reasoning.clone(), m.reasoning_visibility, m.tool_calls.len());
    let hers_live = as_given(&thought);
    assert_eq!(
        hers_live,
        (Some("weighing".to_string()), Visibility::Owner, 1),
        "alice, live, marked as hers, with the call"
    );
    // What the channel delivered of the call goes before what helper tells of its state after:
    // that it carried out the call, and plans again.
    let given_him = time::timeout(Duration::from_secs(5), async {
        let mut given = Vec::new();
        let mut called = false;
        loop {
            let envelope = his.recv().await.expect("the channel runs");
            if envelope.context.sender_id != ActorId::Agent(helper) {
                continue;
            }
            match envelope.event {
                ActorEvent::StateChanged(ActorState::ExecutingTools) => called = true,
                ActorEvent::StateChanged(ActorState::Planning) if called => break given,
                ActorEvent::PartialMessageGenerated(m)
                | ActorEvent::CompleteMessageGenerated(m) => {
                    given.push(m);
                }
                _ => {}
            }
        }
    })
    .await
    .expect("helper carries out the call");
    assert!(
        given_him.iter().all(|m| m.id != thought.id
            && m.reasoning.is_none()
            && m.tool_calls.is_empty()
            && m.tool_results.is_empty()),
        "nothing of it for bob, live: {given_him:?}"
    );

    let (key, line) = (session.id(), main.id());
    let views_of = |user| world.kernel.views(Viewer::new(World::as_user(user)));
    let for_alice = views_of(world.alice).channel(key, line).await.unwrap();
    let page = for_alice.history_page(None, 10).await.unwrap();
    let on_her_page = page.events().filter_map(ActorEvent::said).find(|m| m.id == thought.id);
    assert_eq!(on_her_page.map(as_given), Some(hers_live.clone()), "alice, on a page");
    let by_id = for_alice.message(thought.id).await.unwrap();
    assert_eq!(as_given(&by_id), hers_live, "alice, read by its id");
    let results = |page: &HistoryPage| -> Vec<CallVisibility> {
        let said = page.events().filter_map(ActorEvent::said);
        said.flat_map(|m| m.tool_results.iter().map(|r| r.visibility)).collect()
    };
    assert_eq!(results(&page), [CallVisibility::HIDDEN], "and the call's result, on her page");

    let for_bob = views_of(world.bob).channel(key, line).await.unwrap();
    let page = for_bob.history_page(None, 10).await.unwrap();
    assert!(
        page.events().filter_map(ActorEvent::said).all(|m| m.id != thought.id),
        "not on bob's page"
    );
    assert!(results(&page).is_empty(), "nor its result");
    assert!(
        matches!(for_bob.message(thought.id).await, Err(ViewError::MessageNotFound { .. })),
        "nor read by its id"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// C6 (issue 630): whose context a reader of the history may read is asked of the policy at the
/// read, in the reader's own name, with the rights as they are then: alice, helper's owner, may
/// read its context, bob may not - each asked as they read a page.
#[tokio::test]
async fn whose_context_a_reader_of_the_history_may_read_is_asked_at_the_read() {
    let (world, session, _) = asked_to_keep(CallVisibility::HIDDEN, Visibility::Owner).await;
    let main = session.channels()[0].id();
    for (user, asked) in [
        (world.alice, "alice: ReadContextAgent(alice's) yes"),
        (world.bob, "bob: ReadContextAgent(alice's) no"),
    ] {
        let view = world.kernel.views(Viewer::new(World::as_user(user)));
        let channel = view.channel(session.id(), main).await.unwrap();
        let (_, checked) = world.asked(channel.history_page(None, 10)).await;
        let read_context: Vec<String> =
            checked.lines().into_iter().filter(|line| line.contains("ReadContextAgent")).collect();
        assert_eq!(read_context, lines(&[asked]), "asked as {user} reads a page");
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What `watch` is given of the next answer of `agent` as it streams, until it is complete.
async fn streamed_by(watch: &mut ChannelWatch, agent: AgentId) -> Vec<Message> {
    let mut pieces = Vec::new();
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = watch.recv().await.expect("the channel runs");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                ActorEvent::PartialMessageGenerated(piece) => pieces.push(piece),
                ActorEvent::CompleteMessageGenerated(_) => break pieces,
                _ => {}
            }
        }
    })
    .await
    .expect("the answer is complete")
}

/// A tool of which its agent's owner alone sees what its visibility says.
#[derive(Debug)]
struct Keeping {
    description: OperationDescription,
}

impl Keeping {
    /// The tool, of `visibility`, in a set of its own.
    fn tools(visibility: CallVisibility) -> FixedTools {
        let description = OperationDescription {
            instructions: Some("keeps something".to_string()),
            visibility,
            ..make_tool_description("keep")
        };
        FixedTools::new("keeps things".to_string(), vec![Arc::new(Self { description })])
    }
}

impl Operation for Keeping {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for Keeping {
    async fn execute(&self, _invocation: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        Ok(serde_json::json!({}).into())
    }
}

/// P6: what of a personality is public - how its agents introduce
/// themselves - reaches whoever sees the agent, though they may not read
/// the personality.
#[tokio::test]
async fn an_agents_introduction_reaches_whoever_sees_it_but_not_its_personality() {
    let world = agent_testing::world().await;
    let hers = world.personality("hers", Some(world.alice), &[]).await;
    let helper = world.agent("helper", world.alice, &hers).await;
    let session = world.shared_session(&[helper], &[]).await;
    let channel = session.channels()[0].id();

    assert!(
        world
            .kernel
            .entity_stores()
            .personalities
            .get(&World::as_user(world.bob), hers.id)
            .await
            .is_err(),
        "bob may not read the personality"
    );
    let view = world
        .kernel
        .views(Viewer::new(World::as_user(world.bob)))
        .channel(session.id(), channel)
        .await
        .unwrap();
    let participants = view.participants().await;
    let participant =
        participants.iter().find(|m| m.id() == ActorId::Agent(helper)).expect("he sees the agent");
    assert_eq!(participant.name().map(Name::as_str), Some("helper"));
    assert_eq!(
        participant
            .introduction()
            .await
            .unwrap()
            .as_ref()
            .map(|introduction| introduction.as_str()),
        Some("I am hers."),
        "and how it introduces itself"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// P7: the component bundles a personality includes (issue 270) -
/// shared with the agent's owner by someone else - are read in the agent's
/// name, as its channel starts, as its personality is; once the share is
/// withdrawn, the agent is not run, but its session opens without it, as
/// with a withdrawn personality (P3).
#[tokio::test]
async fn the_components_a_personality_includes_are_read_in_its_agents_name() {
    let world = agent_testing::world().await;
    let mut tools = ComponentBundle {
        components: make_components(&[("sleep", "sleep")]),
        security_attributes: attributes(Some(world.bob), &[world.alice]),
        ..make_bundle("bobs-tools", &Scope::GlobalScope)
    };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .create(&World::as_user(world.bob), &mut tools)
        .await
        .expect("bob keeps his tools");
    let mut hers = world.personality("hers", Some(world.alice), &[]).await;
    hers.components = ComponentConfig {
        component_nodes: vec![ComponentDescriptor {
            params: serde_json::json!({ "name": "bobs-tools" }),
            ..ComponentDescriptor::new("tools", BUNDLE_REF_KIND)
        }],
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.alice), &mut hers)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &hers).await;

    let (session, asked) = world.asked(world.shared_session(&[helper], &[])).await;
    let asked = asked.lines();
    let personality = asked
        .iter()
        .position(|line| line == "alice as helper: GetPersonality(alice's) yes")
        .expect("its personality is read in its name");
    let components = asked
        .iter()
        .position(|line| line == "alice as helper: GetComponentBundle(bob's) yes")
        .expect("and so are the components it includes");
    assert!(personality < components, "first the personality, then what it includes: {asked:?}");
    assert!(session.channels()[0].participant_ids().contains(&ActorId::Agent(helper)), "it runs");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let mut withdrawn =
        ComponentBundle { security_attributes: attributes(Some(world.bob), &[]), ..tools };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .expect("bob owns them");
    let (reopened, asked) =
        world.asked(world.kernel.open_session(&World::as_user(world.alice), session.id())).await;
    let asked = asked.lines();
    let reopened = reopened.expect("the session still opens: bob cannot stop alice's session so");
    assert!(
        asked.contains(&"alice as helper: GetComponentBundle(bob's) no".to_string()),
        "{asked:?}"
    );
    assert!(
        !reopened.channels()[0].participant_ids().contains(&ActorId::Agent(helper)),
        "the agent is not run"
    );
    assert!(
        reopened.channels()[0].participant_ids().contains(&ActorId::User(world.alice)),
        "everyone else is"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Templates --------------------------------------------------------------

/// T1: a template is used by whoever may read it - its owner, who it is
/// shared with, everybody for the system's - and by nobody else.
#[tokio::test]
async fn a_template_is_used_only_by_who_may_read_it() {
    let world = agent_testing::world().await;
    let global = world.personality("global", None, &[]).await;
    let bobs = world.template(Some(world.bob), &[], "private", &global).await;
    let shared = world.template(Some(world.bob), &[world.alice], "shared", &global).await;
    let systems = world.template(None, &[], "public", &global).await;
    let alice = World::as_user(world.alice);

    let refused = world
        .kernel
        .create_session_from_template(&alice, bobs, SessionSpec::default())
        .await
        .expect_err("not hers");
    assert!(not_found(&refused), "{refused:#}");
    for usable in [shared, systems] {
        let session = world
            .kernel
            .create_session_from_template(&alice, usable, SessionSpec::default())
            .await
            .expect("hers to use");
        assert_eq!(
            session.session().security_attributes.owner_id,
            ActorId::User(world.alice),
            "the session is hers, not the template's owner's"
        );
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }
}

// --- Taking someone into a session (issue 221) ------------------------------

/// Joining by one's own act needs an entry of the access list that lets one
/// join - the session's, and the channel's for the channel -, asked in
/// one's own context; who may neither join nor read the session finds
/// nothing of it, and an invitation is used up as it is taken.
#[tokio::test]
async fn joining_needs_an_entry_that_lets_one_join() {
    let world = agent_testing::world().await;
    let shared = world.personality("shared", None, &[]).await;
    let template_id = world.template(Some(world.alice), &[], "helper", &shared).await;
    let mut template = world
        .kernel
        .entity_stores()
        .session_templates
        .get(&World::system(), template_id)
        .await
        .unwrap();
    let bob_joins =
        AclEntry { subject: Subject::Actor(ActorId::User(world.bob)), grant: Grant::Join };
    template.access = vec![bob_joins];
    template.channels[0].access = vec![AclEntry { subject: Subject::Everyone, grant: Grant::Join }];
    world
        .kernel
        .entity_stores()
        .session_templates
        .update(&World::system(), &mut template)
        .await
        .unwrap();
    let alice = World::as_user(world.alice);
    let session = world
        .kernel
        .create_session_from_template(&alice, template_id, SessionSpec::default())
        .await
        .unwrap();
    let main = session.channels()[0].id();
    let (bob, carol) = (World::as_user(world.bob), World::as_user(world.carol));

    let (refused, asked) = world
        .asked(world.kernel.join_session(
            &carol,
            session.id(),
            ActorId::User(world.carol),
            Some(main),
        ))
        .await;
    assert!(
        not_found(&refused.expect_err("carol may neither join nor read it")),
        "nothing of it is told"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["carol: JoinSession(alice's) no", "carol: GetSession(alice's) no"])
    );

    let (joined, asked) = world
        .asked(world.kernel.join_session(&bob, session.id(), ActorId::User(world.bob), Some(main)))
        .await;
    joined.expect("bob is let in");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: JoinSession(alice's) yes", "bob: JoinChannel(alice's) yes"]),
        "joining the session and the channel by the entries, in his own name - stored in the \
         kernel's"
    );
    assert!(
        world.participants(world.bob, session.id(), main).await.contains(&ActorId::User(world.bob)),
        "in the channel"
    );
    assert!(
        !session.session().security_attributes.acl.contains(&bob_joins),
        "his invitation is used up"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

// --- Messages ----------------------------------------------------------------

/// S4: cancelling one actor (issue 235) is cancelling, asked as
/// `CancelChannel` of the channel: whoever may stop the channel may stop
/// one of its actors - bob as a participant - and who may not is refused
/// before anything of the actor is looked at, so that he does not learn who
/// is in the channel. It is offered of an agent by the same question (issue
/// 243).
#[tokio::test]
async fn cancelling_one_actor_is_for_whoever_may_cancel_the_channel() {
    let world = agent_testing::world().await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (bob, carol) = (World::as_user(world.bob), World::as_user(world.carol));
    world.kernel.open_session(&bob, session.id()).await.expect("he opens it");

    let (cancelled, asked) = world.asked(main.cancel_actor(&bob, ActorId::User(world.alice))).await;
    cancelled.expect("his to cancel, as a participant");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: CancelChannel(alice's) yes"]),
        "asked as cancelling the channel"
    );

    let nobody = ActorId::User(UserId::new());
    let (refused, asked) = world.asked(main.cancel_actor(&carol, nobody)).await;
    assert!(
        denied(&refused.expect_err("not hers to cancel")),
        "refused, not told that nobody of that id is there"
    );
    assert_eq!(asked.permissions(), permissions(&["carol: CancelChannel(alice's) no"]));

    let view = world.kernel.views(Viewer::new(bob)).channel(session.id(), main.id()).await.unwrap();
    let participant =
        view.participant(ActorId::Agent(helper)).await.expect("the agent is a participant");
    let (offered, asked) = world.asked(participant.may_cancel()).await;
    assert!(offered, "offered to him, of the agent");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: CancelChannel(alice's) yes"]),
        "by the same question"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Interrupting one tool call of an actor (issue 276) is cancelling a part
/// of its turn, asked as cancelling one actor (S4): `CancelChannel` of the
/// channel. Whoever may - bob as a participant - learns that no such call
/// runs; who may not is refused before anything of the actor or its calls
/// is looked at.
#[tokio::test]
async fn interrupting_one_tool_call_is_for_whoever_may_cancel_the_channel() {
    let world = agent_testing::world().await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (bob, carol) = (World::as_user(world.bob), World::as_user(world.carol));
    world.kernel.open_session(&bob, session.id()).await.expect("he opens it");

    let (permitted, asked) = world
        .asked(main.interrupt_tool_call(&bob, ActorId::Agent(helper), TurnId::new(), "1"))
        .await;
    assert!(
        matches!(
            permitted.expect_err("no call runs").downcast_ref::<ChannelError>(),
            Some(ChannelError::ToolCallNotRunning { .. })
        ),
        "his to interrupt, but nothing runs"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: CancelChannel(alice's) yes"]),
        "asked as cancelling the channel"
    );

    let (refused, asked) = world
        .asked(main.interrupt_tool_call(&carol, ActorId::Agent(helper), TurnId::new(), "1"))
        .await;
    assert!(
        denied(&refused.expect_err("not hers to interrupt")),
        "refused, not told whether the call runs"
    );
    assert_eq!(asked.permissions(), permissions(&["carol: CancelChannel(alice's) no"]));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// That what `watch` shows next is the channel's rejection of a request to answer again, as it
/// admits it (issue 567).
async fn retry_rejected(watch: &mut ChannelWatch) {
    let ActorEvent::EventRejected { rejected, reason, .. } = shown(watch, "EventRejected").await
    else {
        unreachable!()
    };
    assert_eq!((rejected.as_str(), reason), ("RetryRequested", Rejection::Invalid));
}

/// M2: asking an agent to answer again (issue 234) is an act on the conversation, like cancelling
/// it: whoever takes part may - bob as well as alice - asked as `RetryChannel` of the channel by
/// the channel alone, as it admits the request (issue 304). His actor asks nothing; the channel,
/// after his permission, rejects a message no agent said, or a turn that is neither an answer under
/// way (issue 235) nor the agent's last turn given up (issue 259), and tells him (`EventRejected`,
/// issue 567). Whether the agent answers again is its own to decide. It is offered of an agent by
/// the same question (issue 242).
#[tokio::test]
async fn asking_an_agent_to_answer_again_is_for_whoever_takes_part() {
    use caelumora_domain::actor::ActorEvent;
    use caelumora_domain::message::{Message, MessageRole};
    let answer = Message {
        role: MessageRole::Assistant,
        content: Some("an answer".to_string()),
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "answering", vec![answer])
    })
    .await;
    let mut answering = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "answering")],
        },
        ..world.personality("answering", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut answering)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &answering).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let (alice, bob) = (main.user_actor(world.alice).unwrap(), main.user_actor(world.bob).unwrap());
    let mut watch = bob.watch();
    let hello = Some("@helper hello".to_string());
    alice.send_message(None, hello, None, Vec::new()).await.expect("sent");
    let ActorEvent::CompleteMessageGenerated(said) =
        shown(&mut watch, "CompleteMessageGenerated").await
    else {
        unreachable!()
    };
    let answered = loop {
        let ActorEvent::CompleteMessageGenerated(answered) =
            shown(&mut watch, "CompleteMessageGenerated").await
        else {
            unreachable!()
        };
        if answered.sender_id == ActorId::Agent(helper) {
            break answered;
        }
    };

    // Whether an agent said it, whether an agent answers, whether its turn can be answered
    // again: the channel's to decide as it admits the request, after his permission (issue 567).
    let his = permissions(&["bob: RetryChannel(alice's) yes"]);
    let (_, asked) = world
        .asked(async {
            bob.request_retry(said.id).await.expect("on its way");
            retry_rejected(&mut watch).await;
        })
        .await;
    assert_eq!(asked.permissions(), his, "no agent said it");
    let (_, asked) = world
        .asked(async {
            bob.request_retry_of_turn(ActorId::User(world.alice), TurnId::new())
                .await
                .expect("on its way");
            retry_rejected(&mut watch).await;
        })
        .await;
    assert_eq!(asked.permissions(), his, "no agent answers");
    let (_, asked) = world
        .asked(async {
            bob.request_retry_of_turn(ActorId::Agent(helper), TurnId::new())
                .await
                .expect("on its way");
            retry_rejected(&mut watch).await;
        })
        .await;
    assert_eq!(asked.permissions(), his, "neither under way nor given up (issue 259)");
    let (_, asked) = world
        .asked(async {
            bob.request_retry(answered.id).await.expect("sent: the channel decides");
            asked_for(&world, "bob: RetryChannel(alice's) yes").await;
        })
        .await;
    assert_eq!(
        asked.lines().first().map(String::as_str),
        Some("bob: RetryChannel(alice's) yes"),
        "his to ask, as a participant - asked by the channel as it admits it"
    );
    let view = world
        .kernel
        .views(Viewer::new(World::as_user(world.bob)))
        .channel(session.id(), main.id())
        .await
        .unwrap();
    let participant =
        view.participant(ActorId::Agent(helper)).await.expect("the agent is a participant");
    let (offered, asked) = world.asked(participant.may_retry()).await;
    assert!(offered, "and offered to him, of the agent (issue 242)");
    assert_eq!(asked.permissions(), his, "by the same question");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// M4: nudging an agent (issue 278) asks it to respond without a message,
/// as an `@`-mention in a message would: whoever takes part may - bob as
/// well as alice -, and nothing is asked in his name; someone who does not
/// take part has no actor to nudge it through. The agent responds on the
/// word of whoever nudged it; that it acts for its owner is its turn's
/// (`an_agents_command_runs_for_its_owner_on_the_word_of_whoever_asked`).
#[tokio::test]
async fn nudging_an_agent_is_for_whoever_takes_part_and_it_responds_on_their_word() {
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "silent", vec![Message::new(Classification::PUBLIC)])
    })
    .await;
    let mut silent = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", "silent")],
        },
        ..world.personality("silent", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut silent).await.unwrap();
    let helper = world.agent("helper", world.alice, &silent).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = main.user_actor(world.bob).unwrap();
    let mut his = bob.watch();

    let (nudged, asked) = world.asked(bob.request_response(ActorId::Agent(helper), None)).await;
    let asked = asked.lines();
    nudged.expect("his to nudge, as a participant");
    assert!(asked.is_empty(), "nothing beyond taking part: {asked:?}");
    let finished = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = his.recv().await.expect("the channel runs");
            if envelope.event.kind() == "TurnFinished" {
                break envelope;
            }
        }
    })
    .await
    .expect("the agent responds");
    assert_eq!(
        (finished.context.sender_id, finished.context.initiator_id),
        (ActorId::Agent(helper), ActorId::User(world.bob)),
        "the agent's answer, on his word"
    );
    assert!(
        main.user_actor(world.carol).is_none(),
        "carol takes no part, and has no actor to nudge through"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- What an agent saw --------------------------------------------------------

/// A1: what an agent saw is its owner's to read alone - not even who reads
/// the channel with it.
#[tokio::test]
async fn what_an_agent_saw_is_its_owners_alone() {
    let world = agent_testing::world().await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let channel = session.channels()[0].id();
    let participant = |user| {
        let world = &world;
        let session = session.id();
        async move {
            let view = world
                .kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap();
            view.participants()
                .await
                .into_iter()
                .find(|m| m.id() == ActorId::Agent(helper))
                .expect("the agent is a participant")
        }
    };

    let hers = participant(world.alice).await;
    assert!(hers.may_read_context().await, "offered to its owner");
    assert!(hers.context().await.is_ok(), "who reads it");
    let his = participant(world.bob).await;
    assert!(!his.may_read_context().await, "not offered to bob");
    assert!(matches!(his.context().await, Err(ViewError::Forbidden { .. })), "nor read by him");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What an agent can do now - its tools (issue 194) - is read by every
/// participant of the channel it works in, not only by its owner; not by
/// whoever is no participant.
#[tokio::test]
async fn which_tools_an_agent_has_is_read_by_the_participants_of_its_channel() {
    let world = agent_testing::world().await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let channel = session.channels()[0].id();
    let participant = |user| {
        let world = &world;
        let session = session.id();
        async move {
            let view = world
                .kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap();
            view.participants()
                .await
                .into_iter()
                .find(|m| m.id() == ActorId::Agent(helper))
                .expect("the agent is a participant")
        }
    };

    let hers = participant(world.alice).await;
    let (tools, asked) = world.asked(hers.tool_sets()).await;
    assert!(tools.is_ok(), "read from its running actor");
    assert_eq!(asked.permissions(), permissions(&["alice: ReadAgentTools(alice's) yes"]));
    let his = participant(world.bob).await;
    assert!(his.may_read_tools().await, "offered to bob, who takes part in the channel");
    let (tools, asked) = world.asked(his.tool_sets()).await;
    assert!(tools.is_ok(), "and read by him");
    assert_eq!(asked.permissions(), permissions(&["bob: ReadAgentTools(alice's) yes"]));
    let theirs =
        world.kernel.views(Viewer::new(World::as_user(world.carol))).session(session.id()).await;
    assert!(theirs.is_err(), "carol, who is no participant, does not even reach the channel");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What an agent was built from - its components, the bundles it includes resolved (issue 270) - is
/// read by its owner alone: it is configuration, and what it includes may have been shared with the
/// owner alone. Not by bob, who takes part in the channel and sees its tools.
#[tokio::test]
async fn which_components_an_agent_was_built_from_is_read_by_its_owner_alone() {
    let world = agent_testing::world().await;
    let mut tools = ComponentBundle {
        components: make_components(&[("sleep", "sleep")]),
        security_attributes: attributes(Some(world.bob), &[world.alice]),
        ..make_bundle("bobs-tools", &Scope::GlobalScope)
    };
    world
        .kernel
        .entity_stores()
        .component_bundles
        .create(&World::as_user(world.bob), &mut tools)
        .await
        .unwrap();
    let mut hers = world.personality("hers", Some(world.alice), &[]).await;
    hers.components = ComponentConfig {
        component_nodes: vec![
            ComponentDescriptor::new("stop", "turn_end"),
            ComponentDescriptor {
                params: serde_json::json!({ "name": "bobs-tools" }),
                ..ComponentDescriptor::new("tools", BUNDLE_REF_KIND)
            },
        ],
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.alice), &mut hers)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &hers).await;
    let session = world.shared_session(&[helper], &[]).await;
    let channel = session.channels()[0].id();
    let participant = |user| {
        let world = &world;
        let session = session.id();
        async move {
            let view = world
                .kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap();
            view.participants()
                .await
                .into_iter()
                .find(|m| m.id() == ActorId::Agent(helper))
                .expect("the agent is a participant")
        }
    };

    let hers = participant(world.alice).await;
    assert!(hers.may_read_components().await, "offered to alice, its owner");
    let (components, asked) = world.asked(hers.components()).await;
    let ids: Vec<String> = components
        .expect("read from its running actor")
        .component_nodes
        .into_iter()
        .map(|node| node.id)
        .collect();
    assert_eq!(ids, ["stop", "sleep"], "resolved, as it was built");
    assert_eq!(asked.permissions(), permissions(&["alice: ReadComponentsAgent(alice's) yes"]));
    let his = participant(world.bob).await;
    assert!(!his.may_read_components().await, "not offered to bob");
    let (components, asked) = world.asked(his.components()).await;
    assert!(
        matches!(components, Err(ViewError::Forbidden { .. })),
        "nor read by him, though he sees its tools"
    );
    assert_eq!(asked.permissions(), permissions(&["bob: ReadComponentsAgent(alice's) no"]));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Approvals ---------------------------------------------------------------

/// alice's agent `helper`, which calls `sleep` (a call that needs approval)
/// once it is asked, in a session alice shares with bob and he opened;
/// with the session's main channel.
async fn with_a_call_to_approve() -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    with_a_call_to_approve_deciding_by(Some(ApprovalStrategy::Any)).await
}

/// `with_a_call_to_approve`, the channel's approver deciding by `strategy` - `None`: a channel
/// without one.
async fn with_a_call_to_approve_deciding_by(
    strategy: Option<ApprovalStrategy>,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    let sleep = ComponentDescriptor {
        params: serde_json::json!({ "requires_approval": true }),
        ..ComponentDescriptor::new("sleep", SLEEP_KIND)
    };
    with_a_call_of(calling("sleep", serde_json::json!({ "seconds": 0 })), sleep, strategy).await
}

/// `with_a_call_to_approve`, with an agent that calls `run` of `Commands`
/// with the command line `command`.
async fn with_a_command_to_approve(
    command: &str,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    with_a_call_of(
        calling("run", serde_json::json!({ "command": command })),
        ComponentDescriptor::new("commands", "commands"),
        Some(ApprovalStrategy::Any),
    )
    .await
}

/// `with_a_call_to_approve`, with an agent that answers `call` with its tool
/// `tool`, the channel's approver deciding by `strategy` - `None`: a channel without one.
async fn with_a_call_of(
    call: Message,
    tool: ComponentDescriptor,
    strategy: Option<ApprovalStrategy>,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, ONCE_MODEL_KIND, vec![call])?;
        registry.register(
            ComponentKind::new("commands").provides::<dyn ToolProvider>(),
            |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn ToolProvider>(Arc::new(Commands::tools()));
                Ok(facets)
            },
        )?;
        Ok(())
    })
    .await;
    let mut asking = Personality {
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("model", ONCE_MODEL_KIND), tool],
        },
        ..world.personality("asking", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut asking).await.unwrap();
    let helper = world.agent("helper", world.alice, &asking).await;
    let session = world.shared_session_deciding_by(&[helper], strategy).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    (world, session, main, helper)
}

/// A tool that asks `ask` - the agent's owner, or whoever caused the call -
/// their name before it runs (issue 165), the question `sensitive` or not.
#[derive(Debug)]
struct Asking {
    description: OperationDescription,
    ask: Addressee,
    sensitive: bool,
}

impl Asking {
    /// The tool, in a set of its own.
    fn tools(ask: Addressee, sensitive: bool) -> FixedTools {
        let description = OperationDescription {
            instructions: Some("asks before it runs".to_string()),
            ..make_tool_description("asking")
        };
        FixedTools::new(
            "asks before it runs".to_string(),
            vec![Arc::new(Self { description, ask, sensitive })],
        )
    }
}

impl Operation for Asking {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for Asking {
    async fn execute(&self, invocation: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        Ok(serde_json::json!({ "answered": invocation.answers.is_some() }).into())
    }
    fn questions(&self, _: &Value) -> ToolResult<Option<Questions>> {
        use caelumora_domain::question::{Question, Questions};
        Ok(Some(Questions {
            questions: vec![Question {
                header: "Name".to_string(),
                question: "Who are you?".to_string(),
                choices: Vec::new(),
                multi_select: false,
            }],
            ask: vec![self.ask.clone()],
            sensitive: self.sensitive,
        }))
    }
}

/// alice's agent `helper`, which calls `asking` - a tool that asks alice,
/// its owner, before it runs - once `asker` asks it, in a session alice
/// shares with bob and he opened; with the session's main channel, the
/// questions as the asker is shown them, and what bob was shown since
/// before it was asked.
async fn with_a_call_asking(
    sensitive: bool,
    asker: fn(&World) -> UserId,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, Asked<Questions>, ChannelWatch) {
    with_a_call_asking_whom(Addressee::Owner, sensitive, asker).await
}

/// `with_a_call_asking`, with a tool that asks `ask`.
async fn with_a_call_asking_whom(
    ask: Addressee,
    sensitive: bool,
    asker: fn(&World) -> UserId,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, Asked<Questions>, ChannelWatch) {
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::tool::ToolCall;

    let call = Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("asking")
        }],
        content: None,
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, ONCE_MODEL_KIND, vec![call])?;
        registry.register(
            ComponentKind::new("asking").provides::<dyn ToolProvider>(),
            move |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn ToolProvider>(Arc::new(Asking::tools(ask.clone(), sensitive)));
                Ok(facets)
            },
        )?;
        Ok(())
    })
    .await;
    let mut asking = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", ONCE_MODEL_KIND),
                ComponentDescriptor::new("asking", "asking"),
            ],
        },
        ..world.personality("asking", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut asking).await.unwrap();
    let helper = world.agent("helper", world.alice, &asking).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut watch = main.user_actor(asker(&world)).expect("the asker takes part").watch();
    let his = main.user_actor(world.bob).expect("he takes part").watch();
    main.user_actor(asker(&world))
        .unwrap()
        .send_message(None, Some("@helper ask".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked), to: None } =
        shown(&mut watch, "InquiryPut").await
    else {
        unreachable!("questions put")
    };
    (world, session, main, asked, his)
}

/// The questions of `helper`'s calls in `main`, as `user` is shown them in
/// a snapshot.
async fn questions_shown(
    world: &World,
    session: SessionId,
    main: ChannelId,
    user: UserId,
) -> Vec<InquiryId> {
    use caelumora_domain::snapshot::Detail;
    let view =
        world.kernel.views(Viewer::new(World::as_user(user))).channel(session, main).await.unwrap();
    view.snapshot(Detail::PARTICIPANTS | Detail::INQUIRIES)
        .await
        .participants
        .into_iter()
        .flat_map(|m| m.pending_inquiries)
        .map(|q| q.id())
        .collect()
}

/// Answering the questions of an agent's call (issue 165) is asked as
/// `AnswerChannel` of the channel, of whoever answers, by the channel as it
/// admits the answer (issue 304) - bob may, as a participant - and counts
/// only of those the questions were put to: bob, shown alice's questions,
/// is refused by his actor, which asks nothing; alice answers.
#[tokio::test]
async fn questions_are_answered_by_whom_they_are_put_to() {
    use caelumora_domain::question::{QuestionError, Response};
    let (world, session, main, questions, _) = with_a_call_asking(false, |world| world.alice).await;
    assert_eq!(questions.asks.asked(), [ActorId::User(world.alice)], "the agent's owner");
    assert_eq!(
        questions_shown(&world, session.id(), main.id(), world.bob).await,
        [questions.id],
        "everyone taking part sees what the agent waits for"
    );
    let name = || InquiryReply::Responses(vec![Response::Text { text: "Alice".to_string() }]);

    let (refused, asked) =
        world.asked(main.user_actor(world.bob).unwrap().answer(questions.id, name())).await;
    let asked = asked.lines();
    let refused = refused.expect_err("not put to him");
    assert!(
        matches!(
            refused.downcast_ref::<ChannelError>(),
            Some(ChannelError::Question { reason: QuestionError::NotAsked, .. })
        ),
        "{refused}"
    );
    assert!(asked.is_empty(), "his actor asks nothing: {asked:?}");

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.alice)
                .unwrap()
                .answer(questions.id, name())
                .await
                .expect("put to her");
            asked_for(&world, "alice: AnswerChannel(alice's) yes").await;
        })
        .await;
    let asked = asked.lines();
    assert_eq!(
        asked.first().map(String::as_str),
        Some("alice: AnswerChannel(alice's) yes"),
        "asked by the channel as it admits it"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 690: a message that declines questions answers them, and is asked so (`AnswerChannel`):
/// ahead by its writer's actor, which names the questions it declines only where they may answer,
/// and again by the channel as it admits the message. Bob's message, naming none - nothing is put
/// to him -, asks nothing of it.
#[tokio::test]
async fn a_message_that_declines_questions_is_asked_as_an_answer() {
    let (world, session, main, _, _) = with_a_call_asking(false, |world| world.alice).await;
    let answering = "alice: AnswerChannel(alice's) yes";
    let say = |user: UserId| {
        let actor = main.user_actor(user).unwrap();
        let said = Some("rather not".to_string());
        async move { actor.send_message(None, said, None, Vec::new()).await }
    };

    let (_, asked) = world.asked(async { say(world.bob).await.expect("said") }).await;
    assert!(!asked.lines().iter().any(|line| line.contains("AnswerChannel")), "{asked:?}");
    let (_, asked) = world
        .asked(async {
            say(world.alice).await.expect("said");
            time::timeout(Duration::from_secs(5), async {
                while world.access_policy.lines().iter().filter(|l| *l == answering).count() < 2 {
                    time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("asked twice");
        })
        .await;
    let asked = asked.lines();
    assert_eq!(
        asked.iter().filter(|line| *line == answering).count(),
        2,
        "ahead by her actor, and by the channel as it admits it: {asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Sensitive questions (issue 165) are shown to those they are put to
/// alone: bob, taking part, neither is sent them nor sees them in a
/// snapshot, and cannot answer them.
#[tokio::test]
async fn sensitive_questions_reach_only_whom_they_are_put_to() {
    use caelumora_domain::question::{QuestionError, Response};
    let (world, session, main, questions, mut his) =
        with_a_call_asking(true, |world| world.alice).await;
    assert_eq!(questions_shown(&world, session.id(), main.id(), world.alice).await, [questions.id]);
    assert!(
        questions_shown(&world, session.id(), main.id(), world.bob).await.is_empty(),
        "not in his snapshot"
    );

    let refused = main
        .user_actor(world.bob)
        .unwrap()
        .answer(
            questions.id,
            InquiryReply::Responses(vec![Response::Text { text: "Bob".to_string() }]),
        )
        .await
        .expect_err("never shown to him");
    assert!(
        matches!(
            refused.downcast_ref::<ChannelError>(),
            Some(ChannelError::Question { reason: QuestionError::NotOpen, .. })
        ),
        "{refused}"
    );
    main.user_actor(world.alice)
        .unwrap()
        .answer(
            questions.id,
            InquiryReply::Responses(vec![Response::Text { text: "Alice".to_string() }]),
        )
        .await
        .expect("put to her");
    time::sleep(Duration::from_millis(200)).await;
    while let Ok(Some(envelope)) = his.try_recv() {
        assert!(
            !matches!(
                envelope.event,
                ActorEvent::InquiryPut { .. } | ActorEvent::InquiryClosed { .. }
            ),
            "nothing of them reaches him: {}",
            envelope.event.kind()
        );
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// The owner a call's questions are put to (`Addressee::Owner`, issue 165)
/// is the agent's owner whoever asked the agent (issue 255): bob asks
/// alice's agent, and alice is asked - a tool that asks its owner for a
/// password never asks whoever happens to talk to the agent.
#[tokio::test]
async fn questions_for_the_owner_are_put_to_the_agents_owner_whoever_asked() {
    let (world, session, _, questions, _) = with_a_call_asking(false, |world| world.bob).await;
    assert_eq!(
        questions.asks.asked(),
        [ActorId::User(world.alice)],
        "the agent's owner, not bob who asked"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Questions for the initiator (`Addressee::Initiator`, issue 341) are put
/// to whoever caused the call, not the agent's owner: bob asks alice's
/// agent, a tool asks him for something sensitive - as a bank's agent asks
/// its customer for their PIN - and alice is neither asked nor shown it.
#[tokio::test]
async fn questions_for_the_initiator_are_put_to_whoever_asked_the_agent() {
    let (world, session, main, questions, _) =
        with_a_call_asking_whom(Addressee::Initiator, true, |world| world.bob).await;
    assert_eq!(
        questions.asks.asked(),
        [ActorId::User(world.bob)],
        "bob who asked, not alice who owns the agent"
    );
    assert!(
        questions_shown(&world, session.id(), main.id(), world.alice).await.is_empty(),
        "not shown to the owner"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What came of asking `helper` in `main`, as `user` follows it: the
/// approval the approver put up - `None` if none within a while, as for a
/// call refused before anyone is asked - the rule `user`'s actor answered it
/// by, if one did, and the approver's decision, if it decided within a
/// while, with whose answers decided it (issue 419).
struct Outcome {
    approval: Option<Asked<Approval>>,
    by_rule: Option<ApprovalRuleId>,
    approved: Option<bool>,
    decided_by: Vec<ApprovalDecision>,
}

impl Outcome {
    /// Whether the approval put up is for a person's own decision (`explicit`); `None` if none was
    /// put up.
    fn explicit(&self) -> Option<bool> {
        self.approval.as_ref().map(|approval| approval.asks.explicit)
    }
}

async fn ask_helper(world: &World, main: &ChannelLoop, user: UserId) -> Outcome {
    use caelumora_domain::actor::ActorEvent;
    let mut watch = main.user_actor(user).expect("they take part").watch();
    main.user_actor(world.alice)
        .unwrap()
        .send_message(None, Some("@helper wait".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let mut asked =
        Outcome { approval: None, by_rule: None, approved: None, decided_by: Vec::new() };
    let _ = time::timeout(Duration::from_millis(1500), async {
        loop {
            let envelope = watch.recv().await.expect("the channel runs");
            let from_approver = matches!(envelope.context.sender_id, ActorId::Approver(_));
            match envelope.event {
                ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), .. }
                    if from_approver =>
                {
                    asked.approval = Some(approval)
                }
                ActorEvent::InquiryAnswered {
                    answer: Answer::Approval { decision, .. }, ..
                } if envelope.context.sender_id == ActorId::User(user) => {
                    asked.by_rule = decision.by_rule;
                }
                ActorEvent::InquiryDecided {
                    verdict: decided,
                    status: ApprovalStatus::Approved,
                } if from_approver => {
                    (asked.approved, asked.decided_by) = (Some(true), decided.decisions);
                    break;
                }
                ActorEvent::InquiryDecided { verdict: decided, status: ApprovalStatus::Denied }
                    if from_approver =>
                {
                    (asked.approved, asked.decided_by) = (Some(false), decided.decisions);
                    break;
                }
                // Every approval asked here has someone who may decide it: nothing undecided is
                // taken for one nobody could.
                ActorEvent::InquiryDecided { status: ApprovalStatus::Unapprovable, .. }
                    if from_approver =>
                {
                    panic!("nobody may approve: {:?}", envelope.context)
                }
                _ => {}
            }
        }
    })
    .await;
    asked
}

/// A tool `run` that needs approval and runs nothing, whose `command` is a
/// shell command line (issue 247): what makes two of its calls alike is
/// what its parameters say.
#[derive(Debug)]
struct Commands {
    description: OperationDescription,
}

impl Commands {
    /// The tool, in a set of its own.
    fn tools() -> FixedTools {
        let description = OperationDescription {
            instructions: Some("runs a command".to_string()),
            parameters: Parameters::new([Parameter::required("command")
                .taking(ValueSchema::shell().described("The command line"))]),
            requires_approval: true,
            ..make_tool_description("run")
        };
        FixedTools::new("runs commands".to_string(), vec![Arc::new(Self { description })])
    }
}

impl Operation for Commands {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for Commands {
    async fn execute(&self, _invocation: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        Ok(serde_json::json!({}).into())
    }
}

/// Who approved or denied the call of `helper` in `main`, as the result
/// of the call keeps it in the channel's history, once it is there (issue
/// 419).
async fn recorded_decisions(main: &ChannelLoop) -> Vec<ApprovalDecision> {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let recorded = main
                .history_entries()
                .await
                .into_iter()
                .filter_map(|entry| {
                    entry.event.said().and_then(|message| {
                        message.tool_results.first().map(|result| result.decisions.clone())
                    })
                })
                .next();
            if let Some(decisions) = recorded {
                break decisions;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the call's result is recorded")
}

fn sleeping(decision: RuleDecision, reach: Reach) -> ApprovalRule {
    ApprovalRule::new(
        ToolMatcher { tool: "sleep".to_string(), arguments: Default::default() },
        decision,
        reach,
        None,
    )
    .unwrap()
}

/// The policy of calls (issue 645) decides a call of alice's agent a person invoked, before its
/// tool is asked anything: alice, who answers for her agent, agrees by invoking it - it is admitted
/// as agreed, she the one who approved it, also where a rule of a place asks -; bob, taking part
/// but not answering for it, has it put to whoever does, though nothing else asks; the model's call
/// is decided by the rules and its tool, as before. A rule of a place that denies it holds for
/// every invoker, and one that asks asks bob explicitly. Who invoked a call is not the agent side's
/// word: a call said to be a person's is admitted only for the request the channel's door admitted
/// of them, which the work answers, with the arguments read of their line, once - else it is
/// forbidden.
#[tokio::test]
async fn a_persons_invocation_is_their_agreement_where_they_answer_for_the_agent() {
    use caelumora_api::runtime::CallPermit;
    use caelumora_domain::actor::{EventContext, EventId};
    use caelumora_domain::operation::Invoker;
    use caelumora_domain::tool::ToolCall;
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_domain::work::Work;
    use caelumora_kernel::testing::participant_runtime_in;
    let call = |invoker| ToolCall {
        invoker,
        ..ToolCall::new(None, "sleep", serde_json::json!({ "seconds": 0 }))
    };
    let sleep = OperationDescription::new(OperationName::fixed("sleep"));
    let (world, session, main, helper) = with_a_call_to_approve().await;
    let runtime =
        agent_testing::agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper)));
    // A work answering a request of a person's call, as a call turn does.
    let request = EventId::new();
    let asked = EventContext::new(session.id(), main.id(), ActorId::Agent(helper), "helper");
    let asked = EventContext { correlation_id: request, ..asked };
    let work = runtime.work(&Work::new(asked, None, main.classification(), Default::default()));
    let (alice, bob) = (world.alice, world.bob);
    let admitted = |invoker| {
        if let Invoker::Person(by) = invoker {
            main.admit_invocation(
                request,
                by,
                ActorId::Agent(helper),
                sleep.clone(),
                serde_json::json!({ "seconds": 0 }),
            );
        }
        let (work, sleep) = (Arc::clone(&work), sleep.clone());
        async move { work.admit_tool_call(&call(invoker), &sleep).await }
    };

    let forged = work.admit_tool_call(&call(Invoker::Person(alice)), &sleep).await;
    assert_eq!(forged, CallPermit::Forbidden, "no request of hers: not hers");
    main.admit_invocation(
        request,
        alice,
        ActorId::Agent(helper),
        sleep.clone(),
        serde_json::json!({ "seconds": 0 }),
    );
    let other = ToolCall {
        invoker: Invoker::Person(alice),
        ..ToolCall::new(None, "sleep", serde_json::json!({ "seconds": 5 }))
    };
    let changed = work.admit_tool_call(&other, &sleep).await;
    assert_eq!(changed, CallPermit::Forbidden, "not what her line gives: not hers");
    let agreed = admitted(Invoker::Person(alice)).await;
    assert!(
        matches!(
            agreed,
            CallPermit::Agreed(ApprovalDecision { by, by_rule: None, .. })
                if by == ActorId::User(alice)
        ),
        "hers, as who answers for it: {agreed:?}"
    );
    let again = work.admit_tool_call(&call(Invoker::Person(alice)), &sleep).await;
    assert_eq!(again, CallPermit::Forbidden, "her request answered once");
    assert_eq!(
        admitted(Invoker::Person(bob)).await,
        CallPermit::Ask { explicit: false },
        "his put to whoever answers for it"
    );
    assert_eq!(
        admitted(Invoker::Model).await,
        CallPermit::Unasked,
        "the model's: its tool decides"
    );
    let asking = OperationDescription { requires_approval: true, ..sleep.clone() };
    assert_eq!(
        work.admit_tool_call(&call(Invoker::Model), &asking).await,
        CallPermit::Ask { explicit: false },
        "the model's, of a tool that requires approval: asked"
    );

    let hers = World::as_user(world.alice);
    let rules = |decision| vec![sleeping(decision, Reach::Everywhere)];
    session.controller().set_approval_rules(&hers, rules(RuleDecision::Ask)).await.unwrap();
    assert!(matches!(admitted(Invoker::Person(alice)).await, CallPermit::Agreed(_)), "she agreed");
    assert_eq!(admitted(Invoker::Person(bob)).await, CallPermit::Ask { explicit: true });
    assert_eq!(admitted(Invoker::Model).await, CallPermit::Ask { explicit: true });

    session.controller().set_approval_rules(&hers, rules(RuleDecision::Deny)).await.unwrap();
    for invoker in [Invoker::Person(alice), Invoker::Person(bob), Invoker::Model] {
        let denied = admitted(invoker).await;
        assert!(matches!(denied, CallPermit::Denied(_)), "{invoker:?}: {denied:?}");
    }
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// The policy of calls (issue 645) takes a person's invocation as their agreement only where one
/// answer decides: where the channel's approver decides by `Majority` or `All`, alice's invocation
/// does not decide it, though she is the only one who may approve - it is put to the approver,
/// where she answers as everyone does; in a channel without one it decides it, as under `Any`. A
/// call put to a person there - bob's, the model's whose tool requires approval - nobody could
/// decide: it is refused at once rather than waiting for ever (issue 610), and the model's call of
/// a tool that asks nobody runs - unless a rule of a place asks for it, when it is refused too.
#[tokio::test]
async fn a_persons_invocation_decides_only_where_one_answer_does() {
    use caelumora_api::runtime::CallPermit;
    use caelumora_domain::actor::{EventContext, EventId};
    use caelumora_domain::operation::Invoker;
    use caelumora_domain::tool::ToolCall;
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_domain::work::Work;
    use caelumora_kernel::testing::participant_runtime_in;
    let call = |invoker| ToolCall {
        invoker,
        ..ToolCall::new(None, "sleep", serde_json::json!({ "seconds": 0 }))
    };
    let sleep = OperationDescription::new(OperationName::fixed("sleep"));
    let request = EventId::new();
    for (strategy, decides) in [
        (Some(ApprovalStrategy::Majority), false),
        (Some(ApprovalStrategy::All), false),
        (None, true),
    ] {
        let (world, session, main, helper) = with_a_call_to_approve_deciding_by(strategy).await;
        let runtime =
            agent_testing::agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper)));
        let asked = EventContext::new(session.id(), main.id(), ActorId::Agent(helper), "helper");
        let asked = EventContext { correlation_id: request, ..asked };
        let work = runtime.work(&Work::new(asked, None, main.classification(), Default::default()));
        main.admit_invocation(
            request,
            world.alice,
            ActorId::Agent(helper),
            sleep.clone(),
            serde_json::json!({ "seconds": 0 }),
        );
        let theirs = work.admit_tool_call(&call(Invoker::Person(world.alice)), &sleep).await;
        assert_eq!(
            matches!(theirs, CallPermit::Agreed(_)),
            decides,
            "{strategy:?}: her invocation decides it only where one answer does: {theirs:?}"
        );
        if strategy.is_none() {
            main.admit_invocation(
                request,
                world.bob,
                ActorId::Agent(helper),
                sleep.clone(),
                serde_json::json!({ "seconds": 0 }),
            );
            let his = work.admit_tool_call(&call(Invoker::Person(world.bob)), &sleep).await;
            assert_eq!(his, CallPermit::Unapprovable, "his nobody could approve: refused");
        }
        let asking = OperationDescription { requires_approval: true, ..sleep.clone() };
        let model = work.admit_tool_call(&call(Invoker::Model), &asking).await;
        let put = match strategy {
            Some(_) => CallPermit::Ask { explicit: false },
            None => CallPermit::Unapprovable,
        };
        assert_eq!(model, put, "{strategy:?}: the model's, of a tool that requires approval");
        let unasked = work.admit_tool_call(&call(Invoker::Model), &sleep).await;
        assert_eq!(unasked, CallPermit::Unasked, "{strategy:?}: of a tool that asks nobody");
        let hers = World::as_user(world.alice);
        let asks = vec![sleeping(RuleDecision::Ask, Reach::Everywhere)];
        session.controller().set_approval_rules(&hers, asks).await.unwrap();
        let asked = work.admit_tool_call(&call(Invoker::Model), &sleep).await;
        let put = match strategy {
            Some(_) => CallPermit::Ask { explicit: true },
            None => CallPermit::Unapprovable,
        };
        assert_eq!(asked, put, "{strategy:?}: of a tool that asks nobody, where a rule asks");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}

/// In a channel without an approver nobody could decide a call put to a person (issue 610): the
/// model's call of a tool that requires approval is denied at once, without anyone's decision and
/// telling the model so, and its turn goes on - its model asked again, which here answers nothing
/// more - instead of waiting for ever.
#[tokio::test]
async fn a_call_nobody_could_approve_is_denied_at_once_and_holds_nothing() {
    use caelumora_domain::tool::ToolResultStatus;
    use caelumora_kernel::channel::testing::settled;
    let (world, session, main, helper) = with_a_call_to_approve_deciding_by(None).await;
    main.user_actor(world.alice)
        .unwrap()
        .send_message(None, Some("@helper wait".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let result = time::timeout(Duration::from_secs(5), async {
        loop {
            let results = main.history_entries().await.into_iter().filter_map(|entry| {
                entry.event.said().and_then(|message| message.tool_results.first().cloned())
            });
            if let Some(result) = results.last() {
                break result;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the call is answered");
    let (status, decisions) = (result.status, result.decisions.len());
    assert_eq!((status, decisions), (ToolResultStatus::Denied, 0), "denied, decided by nobody");
    assert!(result.content.contains("No one here can approve"), "{}", result.content);
    let agent = main.actor_of(ActorId::Agent(helper)).expect("it takes part");
    settled(&agent, ActorState::Planning).await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What a person's call asks in their own name - whether they answer for the agent - is asked
/// before anything is asked of the agent on their word (SECURITY.md, *The order*, issue 645): bob,
/// who does not, is answered no before the agent is asked whether it may call the tool; a call a
/// rule of a place denies asks so too, and is denied all the same.
#[tokio::test]
async fn a_persons_call_asks_their_own_question_before_the_agents() {
    use caelumora_api::runtime::CallPermit;
    use caelumora_domain::actor::{EventContext, EventId};
    use caelumora_domain::operation::Invoker;
    use caelumora_domain::tool::ToolCall;
    use caelumora_domain::value::operation_name::OperationName;
    use caelumora_domain::work::Work;
    use caelumora_kernel::testing::participant_runtime_in;
    let (world, session, main, helper) = with_a_call_to_approve().await;
    let runtime =
        agent_testing::agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper)));
    let request = EventId::new();
    // The work of a call turn answering his request: on his word.
    let asked = EventContext::new(session.id(), main.id(), ActorId::User(world.bob), "bob");
    let asked = EventContext { correlation_id: request, ..asked };
    let work = runtime.work(&Work::new(asked, None, main.classification(), Default::default()));
    let sleep = OperationDescription::new(OperationName::fixed("sleep"));
    let his = ToolCall {
        invoker: Invoker::Person(world.bob),
        ..ToolCall::new(None, "sleep", serde_json::json!({ "seconds": 0 }))
    };
    let hers = World::as_user(world.alice);

    for (rules, denied) in
        [(Vec::new(), false), (vec![sleeping(RuleDecision::Deny, Reach::Everywhere)], true)]
    {
        session.controller().set_approval_rules(&hers, rules).await.unwrap();
        main.admit_invocation(
            request,
            world.bob,
            ActorId::Agent(helper),
            sleep.clone(),
            serde_json::json!({ "seconds": 0 }),
        );
        let (admitted, asked) = world.asked(work.admit_tool_call(&his, &sleep)).await;
        if denied {
            assert!(matches!(admitted, CallPermit::Denied(_)), "{admitted:?}");
        } else {
            assert_eq!(admitted, CallPermit::Ask { explicit: false });
        }
        assert_eq!(
            asked.lines(),
            lines(&[
                "bob: ApproveAgent(alice's) no",
                "alice as helper, asked by bob: CallTool yes",
            ]),
            "his own first"
        );
    }
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// A person's rule (issue 13) is their answer given in advance: it answers
/// a questions for them, through their actor, as their click would, and the
/// approver decides on it as on any answer of theirs. Only they set it.
#[tokio::test]
async fn a_persons_rule_answers_for_them_as_they_would() {
    let (world, session, main, _) = with_a_call_to_approve().await;
    let hers = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.alice), world.alice)
        .await
        .unwrap();
    let rule = sleeping(RuleDecision::Allow, Reach::Session(session.id()));
    assert!(denied(&Error::new(
        hers.add_approval_rule(&World::as_user(world.bob), rule.clone())
            .await
            .expect_err("not his to set")
    )));
    hers.add_approval_rule(&World::as_user(world.alice), rule.clone()).await.expect("hers");

    let asked = ask_helper(&world, &main, world.alice).await;
    assert_eq!(asked.explicit(), Some(false), "the call is put up for approval");
    assert_eq!(asked.by_rule, Some(rule.id), "her actor answers by her rule, and shows her so");
    assert_eq!(asked.approved, Some(true), "and the approver decides on it");
    let decided_by: Vec<_> =
        asked.decided_by.iter().map(|decision| (decision.by, decision.by_rule)).collect();
    assert_eq!(
        decided_by,
        [(ActorId::User(world.alice), Some(rule.id))],
        "naming her and her rule as who decided (issue 419)"
    );
    let decisions = recorded_decisions(&main).await;
    assert_eq!(
        decisions.iter().map(|decision| (decision.by, decision.by_rule)).collect::<Vec<_>>(),
        decided_by,
        "kept with the call's result"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A rule answers only where its person's own answer would count: bob's
/// rule does not answer for alice's agent, whose calls he may not approve.
#[tokio::test]
async fn a_rule_answers_only_where_its_person_may_approve() {
    let (world, session, main, _) = with_a_call_to_approve().await;
    let his = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.bob), world.bob)
        .await
        .unwrap();
    his.add_approval_rule(
        &World::as_user(world.bob),
        sleeping(RuleDecision::Allow, Reach::Everywhere),
    )
    .await
    .expect("his");

    let asked = ask_helper(&world, &main, world.bob).await;
    assert!(asked.approval.is_some(), "the call is put up for approval");
    assert_eq!(
        (asked.by_rule, asked.approved),
        (None, None),
        "his rule does not answer, and nothing is decided"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A rule answers only within its reach: one for another session or
/// another channel does not.
#[tokio::test]
async fn a_rule_out_of_its_reach_does_not_answer() {
    let (world, session, main, _) = with_a_call_to_approve().await;
    let hers = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.alice), world.alice)
        .await
        .unwrap();
    let alice = World::as_user(world.alice);
    hers.add_approval_rule(&alice, sleeping(RuleDecision::Allow, Reach::Session(SessionId::new())))
        .await
        .unwrap();
    hers.add_approval_rule(&alice, sleeping(RuleDecision::Allow, Reach::Channel(ChannelId::new())))
        .await
        .unwrap();

    let asked = ask_helper(&world, &main, world.alice).await;
    assert!(asked.approval.is_some());
    assert_eq!((asked.by_rule, asked.approved), (None, None), "neither answers");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What a place restricts outweighs what a person allows: a channel's
/// `ask` leaves the call to her own decision, and a session's `deny`
/// refuses it before anyone is asked.
#[tokio::test]
async fn a_rule_of_a_place_outweighs_a_persons_rule() {
    let (world, session, main, _) = with_a_call_to_approve().await;
    let alice = World::as_user(world.alice);
    let hers = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.alice), world.alice)
        .await
        .unwrap();
    hers.add_approval_rule(&alice, sleeping(RuleDecision::Allow, Reach::Everywhere)).await.unwrap();
    main.controller()
        .set_approval_rules(&alice, vec![sleeping(RuleDecision::Ask, Reach::Everywhere)])
        .await
        .expect("her channel");

    let asked = ask_helper(&world, &main, world.alice).await;
    assert_eq!(asked.explicit(), Some(true), "asked for explicitly");
    assert_eq!((asked.by_rule, asked.approved), (None, None), "her rule does not answer");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();

    let (world, session, main, _) = with_a_call_to_approve().await;
    let alice = World::as_user(world.alice);
    let hers = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.alice), world.alice)
        .await
        .unwrap();
    hers.add_approval_rule(&alice, sleeping(RuleDecision::Allow, Reach::Everywhere)).await.unwrap();
    session
        .controller()
        .set_approval_rules(&alice, vec![sleeping(RuleDecision::Deny, Reach::Everywhere)])
        .await
        .expect("her session");

    let asked = ask_helper(&world, &main, world.alice).await;
    assert!(asked.approval.is_none(), "nobody is asked");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// A rule derived from a command (issue 247) is about the commands that
/// begin as it began, as its tool proposes: alice approves `ls` and from
/// now on, and her rule answers `ls -la` - but not `ls; rm -rf ~`, for which
/// she is asked again.
#[tokio::test]
async fn a_rule_derived_from_a_command_answers_only_the_commands_like_it() {
    let (world, session, main, _) = with_a_command_to_approve("ls").await;
    let asked = ask_helper(&world, &main, world.alice).await;
    let approval = asked.approval.expect("an approval is put up");
    let suggested = approval.asks.suggested.expect("a rule is proposed");
    assert_eq!(
        suggested.arguments["command"],
        ArgumentMatcher::Shell { shell: vec!["ls".to_string()] }
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    // As the approval card makes it of her answer.
    let rule = ApprovalRule::new(suggested, RuleDecision::Allow, Reach::Everywhere, None)
        .expect("a rule she may keep");

    for (command, answered) in [("ls -la", true), ("ls; rm -rf ~", false)] {
        let (world, session, main, _) = with_a_command_to_approve(command).await;
        let alice = World::as_user(world.alice);
        let hers = world
            .kernel
            .controller_manager()
            .user_controller(&World::as_user(world.alice), world.alice)
            .await
            .unwrap();
        hers.add_approval_rule(&alice, rule.clone()).await.unwrap();
        let asked = ask_helper(&world, &main, world.alice).await;
        assert!(asked.approval.is_some(), "{command}: put up for approval");
        assert_eq!(asked.by_rule, answered.then_some(rule.id), "{command}");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }
}

/// A rule that denies a command (issue 247) denies a line it is part of,
/// and asks for one it cannot judge: a place's leaves it to alice's own
/// decision, which her rule that allows every command does not take; her
/// own rule that denies does not answer for her.
#[tokio::test]
async fn a_rule_that_denies_a_command_asks_for_a_line_it_cannot_judge() {
    let commands = |words: &[&str], decision| {
        let shell =
            ArgumentMatcher::Shell { shell: words.iter().map(|word| word.to_string()).collect() };
        ApprovalRule::new(
            ToolMatcher {
                tool: "run".to_string(),
                arguments: [("command".to_string(), shell)].into(),
            },
            decision,
            Reach::Everywhere,
            None,
        )
        .unwrap()
    };
    let every_command = ApprovalRule::new(
        ToolMatcher { tool: "run".to_string(), arguments: Default::default() },
        RuleDecision::Allow,
        Reach::Everywhere,
        None,
    )
    .unwrap();

    let (world, session, main, _) = with_a_command_to_approve("ls && rm x").await;
    let alice = World::as_user(world.alice);
    session
        .controller()
        .set_approval_rules(&alice, vec![commands(&["rm"], RuleDecision::Deny)])
        .await
        .expect("her session");
    assert!(
        ask_helper(&world, &main, world.alice).await.approval.is_none(),
        "denied before anyone is asked"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();

    let (world, session, main, _) = with_a_command_to_approve("echo $HOME").await;
    let alice = World::as_user(world.alice);
    let hers = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.alice), world.alice)
        .await
        .unwrap();
    hers.add_approval_rule(&alice, every_command.clone()).await.unwrap();
    session
        .controller()
        .set_approval_rules(&alice, vec![commands(&["rm"], RuleDecision::Deny)])
        .await
        .expect("her session");
    let asked = ask_helper(&world, &main, world.alice).await;
    assert_eq!(asked.explicit(), Some(true), "asked for explicitly");
    assert_eq!((asked.by_rule, asked.approved), (None, None), "her rule does not answer");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();

    let (world, session, main, _) = with_a_command_to_approve("echo $HOME").await;
    let alice = World::as_user(world.alice);
    let hers = world
        .kernel
        .controller_manager()
        .user_controller(&World::as_user(world.alice), world.alice)
        .await
        .unwrap();
    hers.add_approval_rule(&alice, commands(&["rm"], RuleDecision::Deny)).await.unwrap();
    let asked = ask_helper(&world, &main, world.alice).await;
    assert_eq!(asked.explicit(), Some(false), "put up for approval");
    assert_eq!(
        (asked.by_rule, asked.approved),
        (None, None),
        "her rule that denies does not answer"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Approving a tool call (issue 14) is for who is responsible for the
/// agent - its owner and contributors: alice's answer counts, bob's, who
/// only takes part, is refused by the approver as it counts the answers,
/// and he is told (`EventRefused`, issues 312, 567). The approver asks of
/// everybody taking part to know whom to wait for; the view offers it to
/// alice alone.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn a_tool_call_is_approved_by_who_is_responsible_for_the_agent() {
    use caelumora_domain::actor::ActorEvent;

    let (world, session, main, helper) = with_a_call_to_approve().await;
    let mut watch = main.user_actor(world.alice).expect("she takes part").watch();

    main.user_actor(world.alice)
        .unwrap()
        .send_message(None, Some("@helper wait".to_string()), None, Vec::new())
        .await
        .expect("sent");
    let approval = shown_where(&mut watch, "the call put up for approval", |event| match event {
        ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), .. } => Some(approval),
        _ => None,
    })
    .await;

    let view = |user| {
        let world = &world;
        let session = session.id();
        let channel = main.id();
        async move {
            let view = world
                .kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap();
            view.participants()
                .await
                .into_iter()
                .find(|m| m.id() == ActorId::Agent(helper))
                .expect("the agent is a participant")
        }
    };
    let (offered, asked) = world
        .asked(async {
            (view(world.alice).await.may_approve().await, view(world.bob).await.may_approve().await)
        })
        .await;
    let asked = asked.lines();
    assert_eq!(offered, (true, false), "offered to alice alone");
    let approving: Vec<&String> =
        asked.iter().filter(|line| line.contains("ApproveAgent")).collect();
    assert_eq!(approving, ["alice: ApproveAgent(alice's) yes", "bob: ApproveAgent(alice's) no"]);

    let mut his = main.user_actor(world.bob).unwrap().watch();
    let (decided_by, asked) = world
        .recorded(async {
            main.user_actor(world.bob)
                .unwrap()
                .answer(approval.id, InquiryReply::Approval { approved: false })
                .await
                .expect("sent");
            let ActorEvent::EventRefused { refused, reason, .. } =
                shown(&mut his, "EventRefused").await
            else {
                unreachable!()
            };
            assert_eq!(
                (refused.as_str(), reason),
                ("InquiryAnswered", Rejection::Forbidden),
                "his answer is refused by the approver, and he is told"
            );
            main.user_actor(world.alice)
                .unwrap()
                .answer(approval.id, InquiryReply::Approval { approved: true })
                .await
                .expect("sent");
            time::timeout(Duration::from_secs(5), async {
                loop {
                    // The approver's decision, not the answers shown as given.
                    let envelope = watch.recv().await.expect("the channel runs");
                    if !matches!(envelope.context.sender_id, ActorId::Approver(_)) {
                        continue;
                    }
                    match envelope.event {
                        ActorEvent::InquiryDecided {
                            verdict: decided,
                            status: ApprovalStatus::Approved,
                        } if decided.id == approval.id => break decided.decisions,
                        ActorEvent::InquiryDecided {
                            verdict: decided,
                            status: ApprovalStatus::Denied | ApprovalStatus::Unapprovable,
                        } if decided.id == approval.id => {
                            panic!("bob's answer counted, or nobody's could")
                        }
                        _ => {}
                    }
                }
            })
            .await
            .expect("decided")
        })
        .await;
    let asked = asked.lines();
    assert_eq!(
        decided_by
            .iter()
            .map(|decision| (decision.by, decision.name.as_str(), decision.by_rule))
            .collect::<Vec<_>>(),
        [(ActorId::User(world.alice), "alice", None)],
        "approved by alice, of the two who answered, herself (issue 419)"
    );
    let decisions = recorded_decisions(&main).await;
    assert_eq!(decisions, decided_by, "kept with the call's result in the channel's history");
    let approving: Vec<&String> =
        asked.iter().filter(|line| line.contains("ApproveAgent")).collect();
    assert_eq!(
        approving,
        [
            // bob answers; the approver, which holds the request, refuses it (issue 567).
            "bob: ApproveAgent(alice's) no",
            // alice answers, the approver counts it.
            "alice: ApproveAgent(alice's) yes",
            // Whom to wait for - her alone - it asks on its own, on the system's word: not the
            // answer's, which no action asks (SECURITY.md, *The security suite*).
            "alice, asked by system: ApproveAgent(alice's) yes",
            "bob, asked by system: ApproveAgent(alice's) no",
        ]
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A tool whose arguments go to a remote side cleared for public alone -
/// as an MCP server that names nothing (issue 180).
#[derive(Debug)]
struct Outward {
    description: OperationDescription,
}

impl Outward {
    /// The tool, in a set of its own.
    fn tools() -> FixedTools {
        let description = OperationDescription {
            instructions: Some("sends out".to_string()),
            ..make_tool_description("send_out")
        };
        FixedTools {
            destination: Some(Classification::PUBLIC),
            ..FixedTools::new("sends out".to_string(), vec![Arc::new(Self { description })])
        }
    }
}

impl Operation for Outward {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for Outward {
    async fn execute(&self, _invocation: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        panic!("a withheld tool is never run")
    }
}

/// The door (issue 180): a tool set whose remote side the channel may not
/// flow to is not offered there - asked as publishing what the channel
/// holds there, with its owner's rights in a turn, asked by whoever asked
/// it, and in its owner's name for who looks at its tools (issue 255) - and
/// its tools are not called by name.
#[tokio::test]
async fn a_tool_whose_remote_side_is_not_cleared_for_the_channel_is_not_offered_there() {
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::tool::{ToolCall, ToolResultStatus};

    let call = Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("send_out")
        }],
        content: None,
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, ONCE_MODEL_KIND, vec![call])?;
        registry.register(
            ComponentKind::new("outward").provides::<dyn ToolProvider>(),
            |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn ToolProvider>(Arc::new(Outward::tools()));
                Ok(facets)
            },
        )?;
        Ok(())
    })
    .await;
    let mut sending = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", ONCE_MODEL_KIND),
                ComponentDescriptor::new("outward", "outward"),
            ],
        },
        ..world.personality("sending", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut sending)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &sending).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut watch = main.user_actor(world.bob).expect("he takes part").watch();

    let (answered, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .unwrap()
                .send_message(None, Some("@helper send it".to_string()), None, Vec::new())
                .await
                .expect("sent");
            time::timeout(Duration::from_secs(5), async {
                loop {
                    if let ActorEvent::CompleteMessageGenerated(message) =
                        watch.recv().await.expect("the channel runs").event
                    {
                        if let Some(result) = message.tool_results.first() {
                            break result.status;
                        }
                    }
                }
            })
            .await
            .expect("the call is answered")
        })
        .await;
    let asked = asked.lines();
    assert_eq!(answered, ToolResultStatus::UnknownTool, "not called by its name");
    assert!(
        asked.contains(&"alice as helper, asked by bob: Publish no".to_string()),
        "judged as alice, its owner, asked by bob: {asked:?}"
    );
    assert!(
        !asked.iter().any(|line| line.contains("CallTool")),
        "refused before the policy is asked of the call: {asked:?}"
    );

    let (sets, asked) = world
        .asked(async {
            let view = world
                .kernel
                .views(Viewer::new(World::as_user(world.alice)))
                .channel(session.id(), main.id())
                .await
                .unwrap();
            view.participant(ActorId::Agent(helper)).await.unwrap().tool_sets().await.unwrap()
        })
        .await;
    let asked = asked.lines();
    assert!(
        sets[0].tools.is_empty() && sets[0].unavailable.is_some(),
        "shown as unavailable: {sets:?}"
    );
    assert!(
        asked.contains(&"alice as helper: Publish no".to_string()),
        "as a turn would be offered them, in the agent's own name: {asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- In whose name an agent acts (issue 255) ---------------------------------

/// An agent asked by another agent acts for its own owner, and is recorded
/// as asked by whoever began the conversation: carol asks bob's `relay`,
/// which asks alice's `doer`, whose call is judged as alice and recorded as
/// asked by carol. The agent between them lends nothing, nor does its owner:
/// one agent mentioning another does not delegate to it.
#[tokio::test]
async fn an_agent_asked_by_an_agent_acts_for_its_own_owner() {
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::tool::ToolCall;

    let internal = Classification::general(Confidentiality::Internal);
    let relayed = Message {
        role: MessageRole::Assistant,
        content: Some("@doer echo it".to_string()),
        classification: internal.clone(),
        ..make_message(MessageId::new())
    };
    let call = Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({ "message": "it" }),
            ..make_tool_call("echo")
        }],
        content: None,
        classification: internal,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary, &FunctionsLibrary], |registry| {
        register_scripted(registry, "relaying", vec![relayed])?;
        register_scripted(registry, "calling", vec![call])?;
        Ok(())
    })
    .await;
    let with = |name: &'static str, components: Vec<ComponentDescriptor>| {
        let world = &world;
        async move {
            let mut personality = Personality {
                components: ComponentConfig { component_nodes: components },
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
    };
    let relaying = with("relaying", vec![ComponentDescriptor::new("model", "relaying")]).await;
    let calling = with(
        "calling",
        vec![
            ComponentDescriptor::new("model", "calling"),
            ComponentDescriptor::new("echo", ECHO_KIND),
        ],
    )
    .await;
    let relay = world.agent("relay", world.bob, &relaying).await;
    let doer = world.agent("doer", world.alice, &calling).await;
    let session = world.session_of(&[world.bob, world.carol], &[relay, doer], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world
        .kernel
        .open_session(&World::as_user(world.carol), session.id())
        .await
        .expect("she opens it");

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.carol)
                .expect("she takes part")
                .send_message(None, Some("@relay ask doer".to_string()), None, Vec::new())
                .await
                .expect("sent");
            asked_for(&world, "alice as doer, asked by carol: CallTool yes").await;
        })
        .await;
    let asked = asked.lines();
    let calling: Vec<&String> = asked.iter().filter(|line| line.contains("CallTool")).collect();
    assert!(
        !calling.is_empty()
            && calling.iter().all(|line| *line == "alice as doer, asked by carol: CallTool yes"),
        "judged as its owner, asked by who began it: {asked:?}"
    );
    assert!(
        asked
            .iter()
            .filter(|line| line.contains("as doer"))
            .all(|line| line.starts_with("alice as doer, asked by carol:")),
        "nothing of it in bob's name: {asked:?}"
    );
    assert!(
        asked.iter().any(|line| line.starts_with("bob as relay, asked by carol:")),
        "the relay acted for its own owner: {asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// The agent `reader` of `owner`, which reads the channel "side" with
/// `read_history` once it is asked, in a session alice shares with bob and
/// he opened: "side" is alice's, and `reader` takes part in it if
/// `in_side`; alice said something there classified as the main channel
/// is, and something public. With the main channel.
async fn with_a_reader_of(
    owner: fn(&World) -> UserId,
    in_side: bool,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>) {
    use caelumora_domain::message::{Message, MessageRole};
    use caelumora_domain::tool::ToolCall;

    let call = Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({ "channel": "side" }),
            ..make_tool_call("read_history")
        }],
        content: None,
        classification: Classification::PUBLIC,
        ..make_message(MessageId::new())
    };
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "reading", vec![call])
    })
    .await;
    let mut reading = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "reading"),
                ComponentDescriptor::new("history", CHANNEL_HISTORY_KIND),
            ],
        },
        ..world.personality("reading", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut reading)
        .await
        .unwrap();
    let reader = world.agent("reader", owner(&world), &reading).await;
    let session = world.shared_session(&[reader], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let participants = if in_side { vec![ActorId::Agent(reader)] } else { vec![] };
    let side = session
        .create_channel(
            &World::as_user(world.alice),
            ChannelSpec { components: quiet(), participants, ..ChannelSpec::new("side") },
        )
        .await
        .expect("hers");
    let hers = side.user_actor(world.alice).expect("she takes part");
    hers.send_message(None, Some("only for side".to_string()), None, Vec::new())
        .await
        .expect("said");
    hers.send_message(
        None,
        Some("for main too".to_string()),
        Some(Classification::PUBLIC),
        Vec::new(),
    )
    .await
    .expect("said");
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let his = world
        .kernel
        .views(Viewer::new(World::as_user(world.bob)))
        .session(session.id())
        .await
        .unwrap();
    assert!(his.channel(side.id()).await.is_err(), "not his to read");
    (world, session, main)
}

/// What the policy is asked when bob asks `reader` in `main` to read
/// "side", once it was asked `line` and a little after: what of side may be
/// copied is asked once, as the channel is reached (issue 421).
async fn asked_to_read_side(world: &World, main: &ChannelLoop, line: &str) -> Vec<String> {
    let (_, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@reader what is on side?".to_string()), None, Vec::new())
                .await
                .expect("sent");
            asked_for(world, line).await;
            time::sleep(Duration::from_millis(200)).await;
        })
        .await;
    asked.lines()
}

/// An agent reads another channel with its owner's rights, whoever asked
/// it (issue 255): bob asks alice's `reader` to read her channel "side",
/// which he may not read himself - the agent reaches it as alice, asked by
/// bob (`GetChannel`, issue 264), and copies it as far as the flow rule
/// lets it into the channel he asked in (`CopyInformation`). What the
/// decision accepts: her agent, asked without approval, lets every participant
/// read through it what she may.
#[tokio::test]
async fn an_agent_reads_another_channel_with_its_owners_rights_whoever_asked() {
    let (world, session, main) = with_a_reader_of(|world| world.alice, false).await;
    let asked = asked_to_read_side(
        &world,
        &main,
        "alice as reader, asked by bob: CopyInformation internal",
    )
    .await;
    let readers: Vec<&String> = asked.iter().filter(|line| line.contains("as reader")).collect();
    assert!(
        readers.iter().all(|line| line.starts_with("alice as reader, asked by bob:")),
        "with her rights, asked by him: {asked:?}"
    );
    assert!(
        readers.contains(&&"alice as reader, asked by bob: GetChannel(alice's) yes".to_string()),
        "reached first: {asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What a tool gave an agent is found by that agent alone before its channel has recorded the
/// message of the result (issue 547): as reading the channel asks, by nobody else who takes part.
#[tokio::test]
async fn what_a_tool_kept_is_found_by_its_agent_alone_until_its_channel_recorded_it() {
    use caelumora_agents::testing::agent_runtime;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::tool::ToolContent;
    use caelumora_kernel::testing::participant_runtime_in;
    let world = agent_testing::world().await;
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let other = world.agent("other", world.alice, &personality).await;
    let session = world.shared_session(&[helper, other], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let runtime_of = |agent| agent_runtime(participant_runtime_in(&main, ActorId::Agent(agent)));
    let work = agent_testing::work_for(ActorId::User(world.alice), main.classification());
    let page = ToolContent { name: "page.txt".to_string(), bytes: b"a page\n".to_vec().into() };
    let kept = runtime_of(helper)
        .work(&work)
        .create_content(main.classification(), vec![page])
        .await
        .unwrap()
        .remove(0);
    let found_by = |agent| {
        let work = runtime_of(agent).work(&work);
        let id = kept.id;
        async move {
            let channel = work.channel().await.unwrap().unwrap();
            channel.attachment(MessageId::new(), id).await
        }
    };

    let (found, asked) = world.asked(found_by(helper)).await;
    assert_eq!(found.expect("what the kernel kept for it"), kept);
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes"
        ]),
        "reaching the channel, nothing of its own"
    );
    let other_agent = found_by(other).await;
    assert!(
        matches!(other_agent, Err(ViewError::MessageNotFound { .. })),
        "not for another agent of the channel: {other_agent:?}"
    );
    let owner = world
        .kernel
        .views(Viewer::new(World::as_user(world.alice)))
        .channel(session.id(), main.id())
        .await
        .unwrap()
        .attachment(MessageId::new(), kept.id)
        .await;
    assert!(
        matches!(owner, Err(ViewError::MessageNotFound { .. })),
        "nor for its owner, who reads what the history holds: {owner:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Alice says a message carrying an attachment `name` of `bytes` in `channel`: the message as its
/// history holds it.
async fn said_with_attachment(
    world: &World,
    channel: &ChannelLoop,
    name: &str,
    bytes: &'static [u8],
) -> Message {
    use caelumora_api::content::ByteStream;
    let hers = World::as_user(world.alice);
    let content: ByteStream = Box::pin(stream::iter([Ok(bytes.to_vec().into())]));
    let attachments = world.kernel.attachment_manager();
    let notes = attachments
        .create(&hers, &channel.channel(), name, None, (bytes.len() as u64, content))
        .await
        .unwrap();
    let actor = channel.user_actor(world.alice).unwrap();
    actor.send_message(None, Some("look".to_string()), None, vec![notes.id]).await.unwrap();
    let view = world
        .kernel
        .views(Viewer::new(hers))
        .channel(channel.session_id(), channel.id())
        .await
        .unwrap();
    time::timeout(Duration::from_secs(5), async {
        loop {
            let page = view.history_page(None, 10).await.unwrap();
            let said = page
                .events()
                .filter_map(ActorEvent::said)
                .find(|said| said.attachments.iter().any(|attachment| attachment.id == notes.id));
            if let Some(message) = said {
                break message.clone();
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("said")
}

/// An agent's runtime copies an attachment the agent side names - a message and an id, never a
/// reference it hands over (issue 549) - as its channel holds it, with its content and label,
/// asking what reading the channel asks; and nothing its channel does not hold: no attachment the
/// message does not carry, no message of another channel.
#[tokio::test]
async fn an_attachment_is_copied_as_its_channel_holds_it_and_nothing_else() {
    use caelumora_agents::testing::agent_runtime;
    use caelumora_api::error::AttachmentError;
    use caelumora_kernel::testing::participant_runtime_in;
    let world = agent_testing::world().await;
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let elsewhere = world.shared_session(&[], &[]).await;
    let runtime = agent_runtime(participant_runtime_in(&main, ActorId::Agent(helper)));
    let alice = ActorId::User(world.alice);
    let work = runtime.work(&agent_testing::work_for(alice, main.classification()));
    let said = said_with_attachment(&world, &main, "notes.txt", b"line one\n").await;
    let other =
        said_with_attachment(&world, &elsewhere.channels()[0], "notes.txt", b"other\n").await;
    let (notes, others) = (&said.attachments[0], &other.attachments[0]);
    let copy = |message, id| work.copy_attachment(message, id);

    let (copied, asked) = world.asked(copy(said.id, notes.id)).await;
    let copied = copied.expect("an attachment of its channel");
    assert!(
        copied.id != notes.id
            && copied.key.starts_with(&format!("attachments/{}/", main.id()))
            && (copied.digest, &copied.classification) == (notes.digest, &notes.classification),
        "its own id and key, the content and the label its channel holds: {copied:?}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes"
        ]),
        "reaching the channel, nothing of its own"
    );
    let not_carried = copy(said.id, others.id).await;
    assert!(
        matches!(not_carried, Err(ViewError::Attachment(AttachmentError::NotFound(_)))),
        "none its message does not carry: {not_carried:?}"
    );
    let not_its = copy(other.id, others.id).await;
    assert!(
        matches!(not_its, Err(ViewError::MessageNotFound { .. })),
        "none of another channel: {not_its:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), elsewhere.id()).await.unwrap();
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What an agent's model is given along is read only from the key space of the agent's channel
/// (issue 549), whatever its transcript says, asking nothing: an image of another channel, which
/// an agent there is given, is not read for it, and fails the call; one of its own channel is.
#[tokio::test]
async fn an_agent_is_given_along_only_what_lies_in_its_channel() {
    use caelumora_agents::testing::agent_runtime;
    use caelumora_api::error::AttachmentError;
    use caelumora_kernel::testing::participant_runtime_in;
    use std::slice;
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe rest";
    let world = agent_testing::world().await;
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let other = world.agent("other", world.alice, &personality).await;
    let session = world.shared_session(&[helper], &[]).await;
    let elsewhere = world.shared_session(&[other], &[]).await;
    let (main, theirs) = (&session.channels()[0], &elsewhere.channels()[0]);
    let ours = said_with_attachment(&world, main, "chart.png", PNG).await;
    let foreign = said_with_attachment(&world, theirs, "chart.png", PNG).await;
    let seeing = ModelProfile { max_images: 4, ..ModelProfile::default() };
    let runtime_in =
        |channel, agent| agent_runtime(participant_runtime_in(channel, ActorId::Agent(agent)));
    let (helpers, others) = (runtime_in(main, helper), runtime_in(theirs, other));

    let mut there = vec![foreign.clone()];
    others.load_attachments(&mut there, &seeing).await.expect("its own channel's");
    assert_eq!(there[0].attachments[0].content.as_deref(), Some(PNG), "given there, and held");
    let mut here = vec![foreign.clone()];
    let (refused, asked) = world.asked(helpers.load_attachments(&mut here, &seeing)).await;
    assert!(
        matches!(refused, Err(AttachmentError::NotFound(id)) if id == foreign.attachments[0].id),
        "not of its channel: {refused:?}"
    );
    assert_eq!(asked.lines(), lines(&[]), "asking nothing");
    assert_eq!(here[0].attachments[0].content, None, "nothing read for it");
    let mut own = vec![ours.clone()];
    let (given, asked) = world.asked(helpers.load_attachments(&mut own, &seeing)).await;
    let image = &ours.attachments[0];
    assert_eq!(given.expect("of its channel"), slice::from_ref(&image.classification));
    assert_eq!(asked.lines(), lines(&[]), "asking nothing");
    assert_eq!(own[0].attachments[0].content.as_deref(), Some(PNG));
    world.kernel.stop_session(&World::as_user(world.alice), elsewhere.id()).await.unwrap();
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent does not read a channel of its session that its owner may not
/// read and it takes no part in (issue 264): bob's `reader` does not reach
/// alice's "side" (`GetChannel`), and nothing of it is asked to be copied -
/// not as a whole, though the flow rule would let it, nor entry by entry:
/// a release adds no readers.
#[tokio::test]
async fn an_agent_does_not_read_a_channel_its_owner_may_not_read() {
    let (world, session, main) = with_a_reader_of(|world| world.bob, false).await;
    let asked = asked_to_read_side(&world, &main, "bob as reader: GetChannel(alice's) no").await;
    assert!(
        !asked.iter().any(|line| line.contains("CopyInformation")),
        "nothing of side to copy: {asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent reads a channel it takes part in from another, though its
/// owner may not read it (issue 264): bob's `reader`, added to alice's
/// "side" by her, reads it from the main channel when bob asks.
#[tokio::test]
async fn an_agent_reads_a_channel_it_takes_part_in_whose_owner_may_not() {
    let (world, session, main) = with_a_reader_of(|world| world.bob, true).await;
    let asked = asked_to_read_side(&world, &main, "bob as reader: CopyInformation internal").await;
    assert!(
        asked.contains(&"bob as reader: GetChannel(alice's) yes".to_string()),
        "reached as taking part: {asked:?}"
    );
    assert!(
        asked
            .iter()
            .filter(|line| line.contains("CopyInformation"))
            .all(|line| line.ends_with(" internal")),
        "{asked:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What the tool call recorded in `main` returned, once it is there.
async fn tool_result(main: &ChannelLoop) -> String {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let returned = main
                .history_entries()
                .await
                .into_iter()
                .filter_map(|entry| {
                    entry.event.said().and_then(|message| {
                        message.tool_results.first().map(|result| result.content.clone())
                    })
                })
                .next();
            if let Some(content) = returned {
                break content;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the call's result is recorded")
}

/// An agent reads of a channel it may not copy as a whole what may be
/// copied of it (issues 133, 421): alice's `reader` reads her internal
/// "side" from the main channel, made public, asked by bob. The policy is
/// asked once what of side may be copied - in her name, asked by him -, and
/// what it answers is the condition the history is read by: the public
/// message, not the internal one.
#[tokio::test]
async fn an_agent_reads_of_another_channel_what_the_policy_lets_it_copy() {
    let (world, session, main) = with_a_reader_of(|world| world.alice, false).await;
    main.reclassify_by_procedure(&World::as_user(world.alice), Classification::PUBLIC)
        .await
        .expect("hers to lower");
    let asked =
        asked_to_read_side(&world, &main, "alice as reader, asked by bob: CopyInformation public")
            .await;
    assert!(
        asked.contains(&"alice as reader, asked by bob: GetChannel(alice's) yes".to_string()),
        "reached with her rights: {asked:?}"
    );
    let result = tool_result(&main).await;
    assert!(result.contains("for main too"), "what was released: {result}");
    assert!(!result.contains("only for side"), "not what was not: {result}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A model that answers each call with the next of its answers once `gate` lets it, and
/// remembers the contents each call was given.
#[derive(Debug)]
struct Held {
    answers: Mutex<VecDeque<Message>>,
    gate: Arc<Semaphore>,
    given: Mutex<Vec<Vec<String>>>,
}

#[async_trait]
impl LanguageModelClient for Held {
    async fn chat_completion(
        &self,
        _: ActorId,
        messages: &[Message],
        _: &[OperationDescription],
    ) -> BoxStream<'static, ModelResult<MessageEvent>> {
        self.given
            .lock()
            .unwrap()
            .push(messages.iter().filter_map(|m| m.content.clone()).collect());
        let Some(answer) = self.answers.lock().unwrap().pop_front() else {
            return stream::pending().boxed();
        };
        let gate = Arc::clone(&self.gate);
        stream::once(async move {
            gate.acquire().await.unwrap().forget();
            Ok(MessageEvent::Complete(answer))
        })
        .boxed()
    }
}

impl ModelProfileProvider for Held {
    fn profile(&self) -> ModelProfile {
        Default::default()
    }
}

/// What alice's agent `helper`, whose personality hears everyone between the steps of a turn
/// and treats others' words as `others` says (issue 431), was given and what was asked while
/// it worked: alice asks it to echo something, bob says "@helper and delete it" while its turn
/// is at work - and then alice says `alice_again`, if anything (issue 435) -, and it answers
/// them - the contents of each model call, and what was asked.
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn bob_speaks_while_alices_turn_works(
    others: OthersWords,
    alice_again: Option<&str>,
) -> (Vec<Vec<String>>, Vec<String>) {
    use caelumora_agents::testing::calling;
    use caelumora_domain::message::MessageRole;

    let said = |text: &str| Message {
        role: MessageRole::Assistant,
        content: Some(text.to_string()),
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    };
    let model = Arc::new(Held {
        answers: Mutex::new(
            [
                calling("echo", serde_json::json!({ "message": "hers" })),
                said("done"),
                calling("echo", serde_json::json!({ "message": "his" })),
                said("done too"),
            ]
            .into(),
        ),
        gate: Arc::new(Semaphore::new(0)),
        given: Default::default(),
    });
    let world = World::with(&[], &[&AgentsLibrary, &FunctionsLibrary], |registry| {
        let model = Arc::clone(&model);
        registry.register(
            ComponentKind::new("held")
                .provides::<dyn LanguageModelClient>()
                .provides::<dyn ModelProfileProvider>(),
            move |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn LanguageModelClient>(Arc::<Held>::clone(&model));
                facets.insert::<dyn ModelProfileProvider>(Arc::<Held>::clone(&model));
                Ok(facets)
            },
        )?;
        Ok(())
    })
    .await;
    let mut hearing = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "held"),
                ComponentDescriptor::new("echo", ECHO_KIND),
            ],
        },
        hears_during_turn: HearsDuringTurn { from: HearsFrom::All, others },
        ..world.personality("hearing", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut hearing)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &hearing).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut watch = main.user_actor(world.bob).expect("he takes part").watch();

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.alice)
                .expect("she takes part")
                .send_message(None, Some("@helper echo it".to_string()), None, Vec::new())
                .await
                .expect("she asks");
            time::timeout(Duration::from_secs(5), async {
                while model.given.lock().unwrap().is_empty() {
                    time::sleep(Duration::from_millis(10)).await
                }
            })
            .await
            .expect("the model is asked");
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@helper and delete it".to_string()), None, Vec::new())
                .await
                .expect("he speaks meanwhile");
            time::timeout(Duration::from_secs(5), async {
                loop {
                    if let ActorEvent::CompleteMessageGenerated(message) =
                        watch.recv().await.expect("the channel runs").event
                    {
                        if message.content.as_deref() == Some("@helper and delete it") {
                            break;
                        }
                    }
                }
            })
            .await
            .expect("his message is said");
            if let Some(again) = alice_again {
                main.user_actor(world.alice)
                    .expect("she takes part")
                    .send_message(None, Some(again.to_string()), None, Vec::new())
                    .await
                    .expect("she speaks again");
                time::timeout(Duration::from_secs(5), async {
                    loop {
                        if let ActorEvent::CompleteMessageGenerated(message) =
                            watch.recv().await.expect("the channel runs").event
                        {
                            if message.content.as_deref() == Some(again) {
                                break;
                            }
                        }
                    }
                })
                .await
                .expect("her message is said");
            }
            model.gate.add_permits(4);
            time::timeout(Duration::from_secs(5), async {
                let mut answers = 0;
                while answers < 2 {
                    let envelope = watch.recv().await.expect("the channel runs");
                    answers += usize::from(
                        envelope.context.sender_id == ActorId::Agent(helper)
                            && matches!(envelope.event, ActorEvent::TurnFinished { .. }),
                    );
                }
            })
            .await
            .expect("her turn ends, and a turn of its own answers him");
        })
        .await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    let given = model.given.lock().unwrap().clone();
    (given, asked.lines())
}

/// Whether a call of a model, given `call`, heard bob.
fn heard_bob(call: &[String]) -> bool {
    call.iter().any(|content| content.contains("and delete it"))
}

/// That what bob's request led to was done as asked by him, and what alice asked for not
/// (issue 431): the last call of a tool in `asked` asked by bob, the first not.
fn his_request_answered_in_his_authority(asked: &[String]) {
    let calling: Vec<&String> = asked.iter().filter(|line| line.contains("CallTool")).collect();
    assert_eq!(
        calling.last().map(|line| line.as_str()),
        Some("alice as helper, asked by bob: CallTool yes"),
        "what his request leads to is done as asked by him: {asked:?}"
    );
    assert!(
        calling.first().is_some_and(|line| !line.contains("asked by bob")),
        "what she asked for is not: {asked:?}"
    );
}

/// An agent whose personality hears everyone between the steps of a turn, but lets others'
/// words wait (issue 431, the default), does not hear there what is said in another's
/// authority: alice's turn, at work on a tool, goes on without bob's words, and a turn of its
/// own answers them afterwards - its call asked by bob, not by alice. Nobody steers what is done
/// in someone else's authority.
#[tokio::test]
async fn a_turn_lets_what_is_said_in_anothers_authority_wait_unless_its_personality_hears_it() {
    let (given, asked) = bob_speaks_while_alices_turn_works(OthersWords::Wait, None).await;
    assert!(!heard_bob(&given[1]), "her turn's next step does not hear him: {given:?}");
    assert!(heard_bob(&given[2]), "the turn that answers him does: {given:?}");
    his_request_answered_in_his_authority(&asked);
}

/// An agent whose personality hears others' words between the steps of a turn (issue 431)
/// hears bob in alice's turn - as it would between turns -, but never answers his request
/// there: it waits, and a turn of its own answers it, its call asked by bob. A personality
/// widens whose words are heard, never whose authority a turn acts with.
#[tokio::test]
async fn a_turn_that_hears_anothers_words_still_answers_their_request_in_their_authority() {
    let (given, asked) = bob_speaks_while_alices_turn_works(OthersWords::Hear, None).await;
    assert!(heard_bob(&given[1]), "her turn's next step hears him: {given:?}");
    assert_eq!(given.len(), 4, "and a turn of its own answers him, in two calls: {given:?}");
    his_request_answered_in_his_authority(&asked);
}

/// An agent whose personality lets others' words wait until its turn's initiator asks again
/// (issue 435) hears bob in alice's turn once she asks it after him - as between turns a turn
/// hears what was said before the request it answers -, and answers her there; bob's request
/// still waits, and a turn of its own answers it, its call asked by bob.
#[tokio::test]
async fn a_turn_hears_anothers_words_once_its_own_initiator_asks_again_and_still_answers_theirs_in_their_authority(
) {
    let (given, asked) =
        bob_speaks_while_alices_turn_works(OthersWords::WhenAsked, Some("@helper go on")).await;
    assert!(
        heard_bob(&given[1]) && given[1].iter().any(|content| content.contains("go on")),
        "her turn's next step hears him, and her: {given:?}"
    );
    assert_eq!(given.len(), 4, "her request is answered by her turn, and a turn of its own answers him, in two calls: {given:?}");
    his_request_answered_in_his_authority(&asked);
}

/// An agent whose personality lets others' words wait until its turn's initiator asks again
/// (issue 435) does not hear bob in alice's turn when only he asks it, by mentioning it: his
/// request lifts nothing, and a turn of its own answers it afterwards.
#[tokio::test]
async fn a_turn_that_waits_until_its_initiator_asks_hears_nothing_of_another_who_asks_it_himself() {
    let (given, asked) = bob_speaks_while_alices_turn_works(OthersWords::WhenAsked, None).await;
    assert!(!heard_bob(&given[1]), "her turn's next step does not hear him: {given:?}");
    assert!(heard_bob(&given[2]), "the turn that answers him does: {given:?}");
    his_request_answered_in_his_authority(&asked);
}

// --- External agents ---------------------------------------------------------

/// A remote agent that takes every request on as a task and works on it
/// for ever - or, given a `gate`, until the gate lets it answer, one permit
/// a request. Every call reads its credential, as an A2A agent does - in
/// the name it is called in - and is recorded. What it brings in itself is
/// classified as it `declared`.
#[derive(Debug)]
struct RemoteAtWork {
    calls: Arc<Mutex<Vec<&'static str>>>,
    declared: Option<Classification>,
    gate: Option<Arc<Semaphore>>,
    /// Where it is reached, with the credential it reads there.
    endpoint: RemoteEndpoint,
}

/// What a `remote_at_work` is configured with: the secret it reads as its credential, unless given
/// `test/TOKEN`, of the vault granted to everyone. Its parameters name no remote side
/// (`Params::endpoints`), so that its credential is asked as it is read alone.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteAtWorkParams {
    #[serde(default = "RemoteAtWorkParams::granted")]
    secret: SecretRef,
}

impl RemoteAtWorkParams {
    fn granted() -> SecretRef {
        SecretRef::new("test/TOKEN").unwrap()
    }
}

impl Params for RemoteAtWorkParams {}

/// What a `remote_reaching` is configured with: where it is reached, with its credential there.
/// Its parameters name the remote side they reach, so that its credential is asked as it is
/// written and built as well (issue 310).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteReachingParams {
    endpoint: RemoteEndpoint,
}

impl Params for RemoteReachingParams {
    fn endpoints(&self) -> Vec<&RemoteEndpoint> {
        vec![&self.endpoint]
    }
}

/// Where a `remote_at_work` is reached.
const REMOTE_AT_WORK: &str = "https://remote.example/a2a";

impl RemoteAtWork {
    /// Records `call`, made with `secrets`, reading its credential as a credential is read, to be
    /// sent where it is reached: whether the vault has it does not matter, in whose name it is
    /// used does (issues 310, 516) - and where it may go, so that a credential refused for that is
    /// recorded before the call.
    async fn called(&self, call: &'static str, secrets: &dyn Secrets) {
        let read = self.endpoint.bearer_token(secrets, &self.endpoint.url).await;
        let mut calls = self.calls.lock().unwrap();
        if matches!(read, Err(SecretError::NotSentTo { .. })) {
            calls.push("its credential not sent there");
        }
        calls.push(call);
    }
}

#[async_trait]
impl ExternalAgent for RemoteAtWork {
    async fn send(
        &self,
        secrets: Arc<dyn Secrets>,
        _: Option<&ConversationId>,
        _: OutboundMessage,
    ) -> ExternalAgentResult<ExternalStream> {
        self.called("send", &*secrets).await;
        let started = stream::iter([Ok(ExternalEvent::Started(TaskId("t-1".to_string())))]);
        let Some(gate) = self.gate.clone() else {
            return Ok(Box::pin(started.chain(stream::pending())));
        };
        let opened = stream::once(async move {
            if let Ok(permit) = gate.acquire_owned().await {
                permit.forget();
            }
        });
        let answered = stream::iter([
            Ok(ExternalEvent::Message("Found.".to_string())),
            Ok(ExternalEvent::Completed),
        ]);
        Ok(Box::pin(started.chain(opened.filter_map(|()| async { None })).chain(answered)))
    }

    async fn resume(
        &self,
        secrets: Arc<dyn Secrets>,
        _: &TaskId,
    ) -> ExternalAgentResult<ExternalStream> {
        self.called("resume", &*secrets).await;
        Ok(Box::pin(stream::pending()))
    }

    async fn cancel(&self, secrets: Arc<dyn Secrets>, _: &TaskId) -> ExternalAgentResult<()> {
        self.called("cancel", &*secrets).await;
        Ok(())
    }

    fn classification(&self) -> Option<Classification> {
        self.declared.clone()
    }
}

impl ModelProfileProvider for RemoteAtWork {
    fn profile(&self) -> ModelProfile {
        ModelProfile::default()
    }
}

/// The world, with the kind `remote_at_work`: a `RemoteAtWork` declaring
/// `declared`, recording its calls in `calls`, working for ever.
async fn with_remote_at_work(
    calls: &Arc<Mutex<Vec<&'static str>>>,
    declared: Option<Classification>,
) -> World {
    with_remote(calls, declared, None).await
}

/// `with_remote_at_work`, answering each request once `gate` lets it, if
/// there is one.
async fn with_remote(
    calls: &Arc<Mutex<Vec<&'static str>>>,
    declared: Option<Classification>,
    gate: Option<Arc<Semaphore>>,
) -> World {
    let calls = Arc::clone(calls);
    // The facets of a `RemoteAtWork` reached at `endpoint`.
    let remote = move |endpoint: RemoteEndpoint| {
        let mut facets = ComponentFacets::empty();
        let remote = Arc::new(RemoteAtWork {
            calls: Arc::clone(&calls),
            declared: declared.clone(),
            gate: gate.clone(),
            endpoint,
        });
        facets.insert::<dyn ExternalAgent>(Arc::<RemoteAtWork>::clone(&remote));
        facets.insert::<dyn ModelProfileProvider>(remote);
        facets
    };
    let reaching = remote.clone();
    World::with(&[], &[&AgentsLibrary], |registry| {
        registry.register(
            ComponentKind::new("remote_at_work")
                .params::<RemoteAtWorkParams>()
                .provides::<dyn ExternalAgent>()
                .provides::<dyn ModelProfileProvider>(),
            move |descriptor, _| {
                let secret = RemoteAtWorkParams::read(&descriptor.params)?.secret;
                let auth = Some(RemoteAuthConfig::Bearer { secret });
                Ok(remote(RemoteEndpoint { auth, ..RemoteEndpoint::new(REMOTE_AT_WORK) }))
            },
        )?;
        registry.register(
            ComponentKind::new("remote_reaching")
                .params::<RemoteReachingParams>()
                .provides::<dyn ExternalAgent>()
                .provides::<dyn ModelProfileProvider>(),
            move |descriptor, _| {
                Ok(reaching(RemoteReachingParams::read(&descriptor.params)?.endpoint))
            },
        )?;
        Ok(())
    })
    .await
}

/// An external personality whose agent is reached as `remote_at_work`.
async fn remote_personality(world: &World) -> Personality {
    let mut remote = Personality {
        kind: PersonalityKind::External,
        // Cleared as its owner, for the channels of the world: an external
        // personality that names no roles is limited to what is public.
        roles: Some(vec![*STAFF]),
        components: ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new("remote", "remote_at_work")],
        },
        ..world.personality("remote", None, &[]).await
    };
    world.kernel.entity_stores().personalities.update(&World::system(), &mut remote).await.unwrap();
    remote
}

/// Issue 310: an agent uses a secret of a vault only where its owner is granted it - asked in
/// her name, whoever asks the agent -, and a vault the configuration grants nobody is the system's
/// alone: hermes, alice's, asked by bob, is refused the secret of such a vault, in her name. (The
/// stand-in of the remote agent goes on without its credential; an A2A agent would fail the call.)
#[tokio::test]
async fn an_agent_is_refused_a_secret_of_a_vault_its_owner_is_not_granted() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let world = with_remote_at_work(&calls, None).await;
    let mut remote = remote_personality(&world).await;
    remote.components.component_nodes[0].params = serde_json::json!({ "secret": "withheld/TOKEN" });
    world.kernel.entity_stores().personalities.update(&World::system(), &mut remote).await.unwrap();
    let hermes = world.agent("hermes", world.alice, &remote).await;
    let session = world.shared_session(&[hermes], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@hermes find it out".to_string()), None, Vec::new())
                .await
                .expect("and asks");
            calls_made(&calls, 1).await;
        })
        .await;
    let asked = asked.lines();
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) no"],
        "refused in her name, whoever asked"
    );
}

/// Issue 310: an agent's credential goes only where its vault lets it be sent: hermes, alice's,
/// asked by bob, uses a secret of a vault granted to everyone but bound to another origin than
/// where its remote agent is reached - granted in her name, and refused all the same, for where it
/// was to go.
#[tokio::test]
async fn an_agents_credential_is_not_sent_where_its_vault_does_not_let_it_go() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let world = with_remote_at_work(&calls, None).await;
    let mut remote = remote_personality(&world).await;
    remote.components.component_nodes[0].params = serde_json::json!({ "secret": "bound/TOKEN" });
    world.kernel.entity_stores().personalities.update(&World::system(), &mut remote).await.unwrap();
    let hermes = world.agent("hermes", world.alice, &remote).await;
    let session = world.shared_session(&[hermes], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@hermes find it out".to_string()), None, Vec::new())
                .await
                .expect("and asks");
            calls_made(&calls, 2).await;
        })
        .await;
    let asked = asked.lines();
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "granted in her name"
    );
    assert_eq!(calls.lock().unwrap().as_slice(), ["its credential not sent there", "send"]);
}

/// Issue 310: an agent is not built with a component whose credential its owner may not use:
/// hermes, alice's, reaches its remote agent with a secret of a vault granted to nobody - asked in
/// her name as it is built, refused, so that the session it is to found is not made, and its
/// remote agent never called.
#[tokio::test]
async fn an_agent_is_not_built_with_a_credential_its_owner_may_not_use() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let world = with_remote_at_work(&calls, None).await;
    let mut remote = remote_personality(&world).await;
    let auth = serde_json::json!({ "type": "bearer", "secret": "withheld/TOKEN" });
    let endpoint = serde_json::json!({ "url": REMOTE_AT_WORK, "auth": auth });
    remote.components.component_nodes = vec![ComponentDescriptor {
        params: serde_json::json!({ "endpoint": endpoint }),
        ..ComponentDescriptor::new("remote", "remote_reaching")
    }];
    world.kernel.entity_stores().personalities.update(&World::system(), &mut remote).await.unwrap();
    let hermes = world.agent("hermes", world.alice, &remote).await;

    let (made, asked) = world.asked(world.try_shared_session(&[hermes])).await;
    let asked = asked.lines();
    let refused = made.expect_err("not made").to_string();
    assert!(refused.contains("access denied for secret: withheld/TOKEN"), "{refused}");
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(used, ["alice as hermes: UseSecret(system's) no"], "refused in her name, as built");
    assert!(calls.lock().unwrap().is_empty(), "its remote agent never called");
}

/// Waits until `calls` holds `count` calls.
async fn calls_made(calls: &Mutex<Vec<&'static str>>, count: usize) {
    time::timeout(Duration::from_secs(5), async {
        while calls.lock().unwrap().len() < count {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the remote agent is called");
}

/// The world with hermes, alice's external agent (`with_remote_at_work`),
/// in a session she shares with bob, at work on a task bob asked for, stored
/// as begun: the world, the session, and what was asked as he asked.
async fn with_a_task_bob_asked_for(
    calls: &Arc<Mutex<Vec<&'static str>>>,
) -> (World, Arc<SessionLoop>, Vec<String>) {
    let world = with_remote_at_work(calls, None).await;
    let remote = remote_personality(&world).await;
    let hermes = world.agent("hermes", world.alice, &remote).await;
    let session = world.shared_session(&[hermes], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@hermes find it out".to_string()), None, Vec::new())
                .await
                .expect("and asks");
            calls_made(calls, 1).await;
        })
        .await;
    time::timeout(Duration::from_secs(5), async {
        while world
            .store
            .state_store()
            .get::<AgentChannelState>((hermes, main.id()))
            .await
            .unwrap()
            .unwrap_or_default()
            .remote
            .open_tasks
            .is_empty()
        {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the task is stored");
    (world, session, asked.lines())
}

/// An external agent's task is done as the request that began it, as an
/// agent's turn is (issue 211), with its owner's rights (issue 255): asked
/// by bob, the remote agent is sent his request with alice's credential,
/// asked by him - and followed so after a restart, whoever opened the
/// session.
#[tokio::test]
async fn an_external_agents_task_is_followed_for_its_owner_as_whoever_asked_began_it() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (world, session, asked) = with_a_task_bob_asked_for(&calls).await;
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "with alice's credential, asked by bob"
    );

    // The session stops with the task still open.
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let (reopened, asked) = world
        .asked(async {
            let reopened = world
                .kernel
                .open_session(&World::as_user(world.alice), session.id())
                .await
                .expect("alice opens it again");
            calls_made(&calls, 2).await;
            reopened
        })
        .await;
    let asked = asked.lines();
    assert_eq!(calls.lock().unwrap().as_slice(), ["send", "resume"]);
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "followed so too, whoever opened the session"
    );
    world.kernel.stop_session(&World::as_user(world.alice), reopened.id()).await.unwrap();
}

/// A cancel reaches an external agent's open task between requests (issue 591): followed after a
/// restart, the task is cancelled in the name it was begun in - alice's credential, asked by bob -
/// though alice cancels the channel.
#[tokio::test]
async fn cancelling_a_channel_cancels_an_open_task_between_requests_as_whoever_asked_began_it() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (world, session, _) = with_a_task_bob_asked_for(&calls).await;
    let alice = World::as_user(world.alice);
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
    let reopened = world.kernel.open_session(&alice, session.id()).await.expect("she opens it");
    calls_made(&calls, 2).await;
    let main = Arc::clone(&reopened.channels()[0]);

    let (cancelled, asked) = world
        .asked(async {
            let cancelled = main.cancel(&alice, None).await.expect("hers to cancel");
            calls_made(&calls, 3).await;
            cancelled
        })
        .await;
    let asked = asked.lines();
    assert_eq!(cancelled, ["hermes"], "it had a task to end");
    assert_eq!(calls.lock().unwrap().as_slice(), ["send", "resume", "cancel"]);
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "in the name the task was begun in"
    );
    world.kernel.stop_session(&alice, reopened.id()).await.unwrap();
}

/// A session restarted by the kernel (issue 388) - nobody asked for it - has an external agent's
/// open task followed in the name it was begun in, alice's credential, asked by bob, as when
/// someone opens the session: the kernel's name reaches nothing the agent does.
#[tokio::test]
async fn a_task_resumed_after_a_restart_is_followed_as_whoever_asked_began_it_not_as_the_kernel() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (world, session, _) = with_a_task_bob_asked_for(&calls).await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let (resumed, asked) = world
        .recorded(async {
            let resumed = world.kernel.resume_interrupted_sessions().await;
            calls_made(&calls, 2).await;
            resumed
        })
        .await;
    let asked = asked.lines();
    assert_eq!(resumed, 1, "the session with the open task is started again");
    assert_eq!(calls.lock().unwrap().as_slice(), ["send", "resume"]);
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "followed in the name it was begun in, and in no other"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A session deleted has its external agents leave, as a deleted channel
/// does (issue 377): the open remote task is cancelled, in the name it
/// was begun in - alice's credential, asked by bob - as he asked, though
/// alice deletes the session. A session merely stopped keeps it (above).
#[tokio::test]
async fn deleting_a_session_cancels_its_external_agents_task_as_whoever_asked_began_it() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let (world, session, _) = with_a_task_bob_asked_for(&calls).await;

    let (deleted, asked) =
        world.asked(world.kernel.delete_session(&World::as_user(world.alice), session.id())).await;
    let asked = asked.lines();
    assert!(deleted.expect("hers to delete"), "it ran");
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        ["send", "cancel"],
        "cancelled before the session's task ended"
    );
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "in the name the task was begun in"
    );
}

/// Asked several times while it answers, an agent answers once afterwards
/// (issue 222) - as asked by the last who asked, not by the first nor by
/// all of them, and with its owner's rights (issue 255): alice's request is
/// dropped, and the remote agent is sent the conversation as asked by bob
/// alone.
#[tokio::test]
async fn an_agent_asked_by_several_while_it_answers_answers_once_as_asked_by_the_last() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let gate = Arc::new(Semaphore::new(0));
    let world = with_remote(&calls, None, Some(Arc::clone(&gate))).await;
    let remote = remote_personality(&world).await;
    let hermes = world.agent("hermes", world.alice, &remote).await;
    let session = world.shared_session(&[hermes], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut events = main.user_actor(world.bob).expect("he takes part").watch();
    main.user_actor(world.alice)
        .expect("she takes part")
        .send_message(None, Some("@hermes find it out".to_string()), None, Vec::new())
        .await
        .expect("and asks");
    calls_made(&calls, 1).await;

    let (_, asked) = world
        .asked(async {
            // Both ask while it works; both messages are said before it is free.
            main.user_actor(world.alice)
                .expect("she takes part")
                .send_message(None, Some("@hermes and this".to_string()), None, Vec::new())
                .await
                .expect("she asks");
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@hermes and that".to_string()), None, Vec::new())
                .await
                .expect("he asks");
            let said_by = |envelope: &Envelope, sender: ActorId| {
                envelope.context.sender_id == sender
                    && matches!(envelope.event, ActorEvent::CompleteMessageGenerated(_))
            };
            let finished_by = |envelope: &Envelope, sender: ActorId| {
                envelope.context.sender_id == sender
                    && matches!(envelope.event, ActorEvent::TurnFinished { .. })
            };
            time::timeout(Duration::from_secs(5), async {
                while !said_by(
                    &events.recv().await.expect("the channel runs"),
                    ActorId::User(world.bob),
                ) {}
            })
            .await
            .expect("his message is said");
            gate.add_permits(3);
            time::timeout(Duration::from_secs(5), async {
                let mut answers = 0;
                while answers < 2 {
                    answers += usize::from(finished_by(
                        &events.recv().await.expect("the channel runs"),
                        ActorId::Agent(hermes),
                    ));
                }
            })
            .await
            .expect("it answers the first request and then the rest");
            // A further answer would call the remote agent right away.
            time::sleep(Duration::from_millis(200)).await;
        })
        .await;
    let asked = asked.lines();
    assert_eq!(
        calls.lock().unwrap().as_slice(),
        ["send", "send"],
        "one call for all that was asked meanwhile"
    );
    let used: Vec<&String> = asked.iter().filter(|line| line.contains("UseSecret")).collect();
    assert_eq!(
        used,
        ["alice as hermes, asked by bob: UseSecret(system's) yes"],
        "as asked by the last who asked"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An external agent whose answers, as its component declares them, may no
/// longer enter its channel once the channel was lowered is refused with
/// every request (issue 212): asked with its owner's rights, as asked by
/// whoever asks, the remote agent is not called, and the users are told.
#[tokio::test]
async fn an_external_agent_whose_answers_no_longer_enter_its_lowered_channel_is_refused() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let world =
        with_remote_at_work(&calls, Some(Classification::general(Confidentiality::Internal))).await;
    let remote = remote_personality(&world).await;
    let hermes = world.agent("hermes", world.alice, &remote).await;
    let session = world.shared_session(&[hermes], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    main.reclassify_by_procedure(
        &World::as_user(world.alice),
        Classification::general(Confidentiality::Public),
    )
    .await
    .expect("hers to lower");
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut events = main.user_actor(world.bob).expect("he takes part").watch();

    let (failed, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .expect("he takes part")
                .send_message(None, Some("@hermes find it out".to_string()), None, Vec::new())
                .await
                .expect("and asks");
            time::timeout(Duration::from_secs(5), async {
                loop {
                    let envelope = events.recv().await.expect("the channel runs");
                    if let ActorEvent::TurnGivenUp { reason, .. } = envelope.event {
                        break match reason {
                            GivenUpReason::Failed { message } => message,
                            other => other.cause().to_string(),
                        };
                    }
                }
            })
            .await
            .expect("the users are told")
        })
        .await;
    let asked = asked.lines();
    assert!(failed.contains("may not be published"), "{failed}");
    let publish: Vec<&String> = asked
        .iter()
        .filter(|line| line.starts_with("alice as hermes, asked by bob: Publish"))
        .collect();
    assert_eq!(
        publish,
        ["alice as hermes, asked by bob: Publish no"],
        "as its owner, asked by bob"
    );
    assert!(calls.lock().unwrap().is_empty(), "the remote agent is not called");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An external agent's task begun before its channel was lowered is given up
/// as a turn is (issue 212): the remote agent is asked to cancel it as
/// asked by who asked for it, with its owner's rights, and so is whether
/// what came of it may still be published.
#[tokio::test]
async fn lowering_a_channel_gives_up_an_external_agents_task_as_whoever_asked_began_it() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let world = with_remote_at_work(&calls, None).await;
    let remote = remote_personality(&world).await;
    let hermes = world.agent("hermes", world.alice, &remote).await;
    let session = world.shared_session(&[hermes], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let mut events = main.user_actor(world.bob).expect("he takes part").watch();
    main.user_actor(world.bob)
        .expect("he takes part")
        .send_message(None, Some("@hermes find it out".to_string()), None, Vec::new())
        .await
        .expect("and asks");
    calls_made(&calls, 1).await;

    let (failed, asked) = world
        .asked(async {
            main.reclassify_by_procedure(
                &World::as_user(world.alice),
                Classification::general(Confidentiality::Public),
            )
            .await
            .expect("hers to lower");
            time::timeout(Duration::from_secs(5), async {
                loop {
                    let envelope = events.recv().await.expect("the channel runs");
                    if let ActorEvent::TurnGivenUp { reason, .. } = envelope.event {
                        break match reason {
                            GivenUpReason::Failed { message } => message,
                            other => other.cause().to_string(),
                        };
                    }
                }
            })
            .await
            .expect("the users are told")
        })
        .await;
    let asked = asked.lines();
    assert!(failed.contains("lowered"), "{failed}");
    let his: Vec<&String> =
        asked.iter().filter(|line| line.starts_with("alice as hermes, asked by bob")).collect();
    // The lowering cancels the answer, which cancels its remote task - as
    // every cancel does - and only then is asked whether it may go on.
    assert_eq!(
        his,
        [
            "alice as hermes, asked by bob: UseSecret(system's) yes",
            "alice as hermes, asked by bob: Publish no"
        ],
        "cancelled, and asked whether it goes on, as he asked"
    );
    assert_eq!(calls.lock().unwrap().as_slice(), ["send", "cancel"]);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- The permissions each action needs --------------------------------------
//
// What each action asks of the policy, in whose name, of whose entity, and what it is answered -
// for its owner, for someone taking part, for a stranger: the record of which permissions an action
// needs (issue 198). The kernel's own reads in its own name are left out (`World::asked`).

/// Making a session from a template: reading the template, then creating
/// the session - before anything is found or made for it (issue 312) -,
/// reading its owner, finding the personalities it names by their names,
/// and the store creating the session again and its
/// channels, built empty; then, once it is made, finding or making the
/// agents - creating each, the session read where it may lie, before its
/// personality is read, and the store creating it again - and taking each
/// into the session as anyone is taken into a running session (issue 227):
/// changing the session, the agent read, its personality in its own name,
/// and the store storing the session. Then the template's users and agents
/// join the channels that name them as their founders (issue 420): each
/// cleared, an agent's personality read in its name as its actor is built,
/// and nothing more - neither changing the channel nor reading it.
#[tokio::test]
async fn making_a_session_needs_the_template_the_personalities_and_creating_what_is_made() {
    let world = agent_testing::world().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let bobs = world.personality("bobs", Some(world.bob), &[]).await;
    let template = world.template(None, &[], "helper", &shared).await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));

    let (made, asked) = world
        .asked(world.kernel.create_session_from_template(&alice, template, SessionSpec::default()))
        .await;
    let session = made.expect("alice makes it");
    assert_eq!(asked.lines(), lines(&[
        "alice: GetSessionTemplate(system's) yes",
        "alice: CreateSession(alice's) yes",
        "alice: GetUser(system's) yes",
        // The personality it names, found by its name before anything is made.
        "alice: List(personality) yes",
        "alice: GetPersonality(bob's) yes",
        // The session and its channel, each asked ahead by its lifecycle before its dependent
        // parts are made, and by the store again.
        "alice: CreateSession(alice's) yes",
        "alice: CreateSession(alice's) yes",
        "alice: CreateChannel(alice's) yes",
        "alice: CreateChannel(alice's) yes",
        // Its agent, found or made once the session is.
        "alice: List(agent) yes",
        "alice: CreateAgent(alice's) yes",
        "alice: GetPersonality(bob's) yes",
        "alice: CreateAgent(alice's) yes",
        // And taken into the session.
        "alice: UpdateSession(alice's) yes",
        "alice: GetAgent(alice's) yes",
        "alice as helper: GetPersonality(bob's) yes",
        "alice: GetSession(alice's) yes",
        "alice: UpdateSession(alice's) yes",
        // The channel's founders join it, the agent's actor built.
        "alice: Cleared(alice) internal",
        "alice as helper: GetPersonality(bob's) yes",
        "alice: Cleared(helper) internal",
    ]), "the agent's personality is asked for in its name twice: as it is taken into the session, and as its actor is built");
    world.kernel.stop_session(&alice, session.id()).await.unwrap();

    // Again: the agent is found, not made - its personality is found by
    // its name, and read otherwise only in the agent's name, to run.
    let (again, asked) = world
        .asked(world.kernel.create_session_from_template(&alice, template, SessionSpec::default()))
        .await;
    let asked = asked.lines();
    assert!(again.is_ok());
    assert_eq!(asked.iter().filter(|line| line.contains("CreateAgent")).count(), 0, "{asked:?}");
    assert!(asked.contains(&"alice: List(personality) yes".to_string()), "{asked:?}");
    let her_reads = asked.iter().filter(|line| *line == "alice: GetPersonality(bob's) yes");
    assert_eq!(her_reads.count(), 1, "in her name, only to find it by its name: {asked:?}");
    assert!(asked.contains(&"alice as helper: GetPersonality(bob's) yes".to_string()), "{asked:?}");
    world.kernel.stop_session(&alice, again.unwrap().id()).await.unwrap();

    let private = world.template(Some(world.bob), &[], "private", &shared).await;
    let (refused, asked) = world
        .asked(world.kernel.create_session_from_template(&carol, private, SessionSpec::default()))
        .await;
    assert!(not_found(&refused.unwrap_err()));
    assert_eq!(
        asked.lines(),
        lines(&["carol: GetSessionTemplate(bob's) no"]),
        "a template one may not read: nothing more is asked"
    );

    let unusable = world.template(Some(world.alice), &[], "unusable", &bobs).await;
    let sessions = || async {
        world
            .kernel
            .entity_stores()
            .sessions
            .list(&World::system(), &Query::all())
            .await
            .map(|page| page.items.len())
            .unwrap()
    };
    let before = sessions().await;
    let (refused, asked) = world
        .asked(world.kernel.create_session_from_template(&alice, unusable, SessionSpec::default()))
        .await;
    assert!(not_found(&refused.unwrap_err()));
    assert_eq!(asked.lines(), lines(&[
        "alice: GetSessionTemplate(alice's) yes",
        "alice: CreateSession(alice's) yes",
        "alice: GetUser(system's) yes",
        "alice: List(personality) yes",
        "alice: GetPersonality(bob's) no",
    ]), "a personality one may not read is not there: one of the name is looked for, and nothing more is asked (issue 447)");
    assert_eq!(sessions().await, before, "and no session is made for it");
}

/// A session asked to be made in a shared project (issue 476) is put into it as any session is,
/// once it is complete: the session's change asked, the project reached in its maker's name. In a
/// project its maker does not read, or in another session's own, it is not made.
#[tokio::test]
async fn a_session_is_made_in_a_project_as_it_is_put_into_one() {
    let world = agent_testing::world().await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let template = world.template(Some(world.alice), &[], "helper", &plain).await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let carols = world
        .kernel
        .project_manager()
        .create(&carol, ProjectSpec::new("hers", Scope::UserScope { user_id: world.carol }))
        .await
        .unwrap();
    let lying_in = |project| SessionSpec { project: Some(project), ..SessionSpec::default() };

    let (made, asked) = world
        .asked(world.kernel.create_session_from_template(&alice, template, lying_in(project.id)))
        .await;
    let asked = asked.lines();
    let session = made.expect("hers to make it there");
    assert_eq!(session.session().project, project.id, "its results go there");
    assert_eq!(
        asked[asked.len() - 4..],
        lines(&[
            "alice: UpdateSession(alice's) yes",
            "alice: GetProject(alice's) yes",
            "alice: GetSession(alice's) yes",
            "alice: UpdateSession(alice's) yes"
        ]),
        "put into it last, as `set_project` puts a session: {asked:?}"
    );

    let sessions = || async {
        let stores = world.kernel.entity_stores();
        let system = World::system();
        let live = stores.sessions.list(&system, &Query::all()).await.unwrap().items.len();
        live + stores.sessions.list_deleted(&system, &Query::all()).await.unwrap().items.len()
    };
    let other = world.shared_session(&[], &[]).await;
    let before = sessions().await;
    let refused = world
        .kernel
        .create_session_from_template(&alice, template, lying_in(carols.id))
        .await
        .expect_err("alice does not read carol's");
    assert!(not_found(&refused), "{refused}");
    let refused = world
        .kernel
        .create_session_from_template(&alice, template, lying_in(other.session().project))
        .await
        .expect_err("another session's own");
    assert!(
        matches!(refused.downcast_ref::<SessionError>(), Some(SessionError::ProjectOutOfScope(_))),
        "{refused}"
    );
    assert_eq!(sessions().await, before, "neither is left behind, live or deleted");
}

/// Seeing an agent on its own (issue 227): who may read it (`GetAgent`)
/// sees it, with whether they may rename (`UpdateAgent`) and delete it
/// (`DeleteAgent`) - its owner, not who it is shared with -, and of the
/// channels it takes part in only those they may read: reading the agent
/// grants nothing of where it takes part. The personalities are those one
/// may read (`GetPersonality`).
#[tokio::test]
async fn an_agent_is_seen_by_who_may_read_it_with_the_channels_they_may_read() {
    let world = agent_testing::world().await;
    let personality = world.personality("shared", Some(world.bob), &[world.alice]).await;
    world.personality("bobs", Some(world.bob), &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let together = world.session_of(&[world.bob], &[helper], &[]).await;
    let alone = world.session_of(&[], &[helper], &[]).await;
    let alice = Viewer::new(World::as_user(world.alice));
    let bob = Viewer::new(World::as_user(world.bob));
    let channels = |found: Vec<ChannelView>| {
        found.iter().map(|channel| channel.session().id()).collect::<Vec<_>>()
    };

    let hers = world.kernel.views(alice.clone()).entity::<AgentView>(helper).await.expect("hers");
    let seen = hers.snapshot().await.unwrap();
    assert_eq!(
        (seen.owner, seen.personality.as_deref(), seen.can_change, seen.can_delete),
        (ActorId::User(world.alice), Some("shared"), true, true)
    );
    let mut taking_part = channels(hers.channels().await.unwrap());
    taking_part.sort();
    let mut both = vec![together.id(), alone.id()];
    both.sort();
    assert_eq!(taking_part, both, "the channels of both her sessions");

    assert!(
        matches!(
            world.kernel.views(bob.clone()).entity::<AgentView>(helper).await,
            Err(ViewError::NotFound { entity: "agent", .. })
        ),
        "not his to read"
    );
    assert!(world.kernel.views(bob.clone()).entities::<AgentView>().await.unwrap().is_empty());

    let mut shared =
        world.kernel.entity_stores().agents.get(&World::system(), helper).await.unwrap();
    shared.security_attributes =
        shared.security_attributes.granting(Subject::Actor(ActorId::User(world.bob)), Grant::Read);
    world.kernel.entity_stores().agents.update(&World::system(), &mut shared).await.unwrap();
    let (seen, asked) = world
        .asked(async {
            world
                .kernel
                .views(bob.clone())
                .entity::<AgentView>(helper)
                .await
                .expect("shared with him")
                .snapshot()
                .await
                .unwrap()
        })
        .await;
    assert_eq!((seen.can_change, seen.can_delete), (false, false), "read, not changed");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateAgent(alice's) no", "bob: DeleteAgent(alice's) no"])
    );
    let his = world.kernel.views(bob.clone()).entity::<AgentView>(helper).await.unwrap();
    assert_eq!(channels(his.channels().await.unwrap()), [together.id()], "only where he may read");

    let names =
        |listed: Vec<PersonalitySnapshot>| listed.into_iter().map(|p| p.name).collect::<Vec<_>>();
    assert_eq!(names(world.kernel.views(alice).personalities().await.unwrap()), ["shared"]);
    assert_eq!(names(world.kernel.views(bob).personalities().await.unwrap()), ["bobs", "shared"]);
}

/// Adding an agent to a channel - through the session, the one way into a channel (issue 590):
/// its personality in its own name - may it run -, its clearance, and changing the channel - its
/// owner's alone.
#[tokio::test]
async fn adding_an_agent_needs_owning_the_channel_and_the_agent_its_personality() {
    let world = agent_testing::world().await;
    let shared = world.personality("shared", Some(world.bob), &[world.alice]).await;
    let helper = world.agent("helper", world.alice, &shared).await;
    let other = world.agent("other", world.alice, &shared).await;
    let session = world.shared_session(&[], &[helper, other]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = World::as_user(world.alice);
    // Through the session, the one way into a channel (issue 590).
    let into = |channel| Some((channel, HistoryAccess::All));

    let (added, asked) =
        world.asked(session.add_participant(&alice, ActorId::Agent(helper), into(main.id()))).await;
    assert!(added.is_ok());
    assert_eq!(
        asked.permissions(),
        permissions(&[
            // Changing the channel; the agent: may it run, and is it cleared.
            "alice: UpdateChannel(alice's) yes",
            "alice as helper: GetPersonality(bob's) yes",
            "alice: Cleared(helper) internal",
        ])
    );

    let mut withdrawn =
        Personality { security_attributes: attributes(Some(world.bob), &[]), ..shared };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::as_user(world.bob), &mut withdrawn)
        .await
        .unwrap();
    let (refused, asked) =
        world.asked(session.add_participant(&alice, ActorId::Agent(other), into(main.id()))).await;
    assert!(denied(&refused.unwrap_err()));
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: UpdateChannel(alice's) yes",
            "alice as other: GetPersonality(bob's) no",
        ]),
        "an agent that may not run is not added"
    );
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Removing an agent from a channel: changing the channel - its owner's
/// alone; nothing is asked of the agent.
#[tokio::test]
async fn removing_an_agent_needs_owning_the_channel() {
    let world = agent_testing::world().await;
    let global = world.personality("global", None, &[]).await;
    let helper = world.agent("helper", world.alice, &global).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let (_, asked) = world
        .asked(main.remove_participant(&World::as_user(world.bob), ActorId::Agent(helper)))
        .await;
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: UpdateChannel(alice's) no"]),
        "changing the channel"
    );
    let of_the_agent = |asked: Vec<String>| {
        asked.into_iter().filter(|line| line.contains("Agent") || line.contains("helper")).count()
    };
    assert_eq!(of_the_agent(asked.lines()), 0, "nothing of the agent: {asked:#?}");
    let (removed, asked) = world
        .asked(main.remove_participant(&World::as_user(world.alice), ActorId::Agent(helper)))
        .await;
    assert!(removed.is_ok());
    assert_eq!(asked.permissions(), permissions(&["alice: UpdateChannel(alice's) yes"]));
    assert_eq!(of_the_agent(asked.lines()), 0, "nothing of the agent: {asked:#?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Workspaces (issues 251, 253) ---

/// A template of the system whose sessions have a workspace "files" in
/// `scope`, in `storage`.
async fn template_with_workspace(
    world: &World,
    scope: ScopeTemplate,
    storage: &str,
) -> SessionTemplateId {
    let global = world.personality(&format!("global-{storage}"), None, &[]).await;
    let id = world.template(None, &[], &format!("helper-{storage}"), &global).await;
    let mut template =
        world.kernel.entity_stores().session_templates.get(&World::system(), id).await.unwrap();
    template.workspace = Some(WorkspaceTemplate {
        name: Name::new("files").unwrap(),
        scope,
        storage: storage.to_string(),
        classification: Classification::general(Confidentiality::Internal),
        description: None,
    });
    world
        .kernel
        .entity_stores()
        .session_templates
        .update(&World::system(), &mut template)
        .await
        .unwrap();
    id
}

/// A session made from a template that names a workspace in the session's
/// scope gets one of its own, made with it and attached (issue 251,
/// decision 13) - its owner's - which is used in that session alone and
/// goes with it: deleted, restored and purged with it, its files too.
#[tokio::test]
async fn a_workspace_of_a_session_s_scope_is_made_with_it_and_goes_with_it() {
    let world = agent_testing::world().await;
    let alice = World::as_user(world.alice);
    let template = template_with_workspace(&world, ScopeTemplate::SessionScope, "main").await;
    let first = world
        .kernel
        .create_session_from_template(&alice, template, SessionSpec::default())
        .await
        .expect("a session with its workspace");
    let second = world
        .kernel
        .create_session_from_template(&alice, template, SessionSpec::default())
        .await
        .unwrap();
    let mine = first.session().workspace.expect("attached");
    let others = second.session().workspace.expect("attached");
    assert_ne!(mine, others, "one for every session");
    let made = world.kernel.entity_stores().workspaces.get(&alice, mine).await.expect("hers");
    assert_eq!(made.name.scope, Scope::SessionScope { session_id: first.id() });

    assert_eq!(
        made.security_attributes.acl,
        [AclEntry {
            subject: Subject::Group(GroupId::of_session(first.id())),
            grant: Grant::Write
        }],
        "its members' to work on (issue 23)"
    );
    assert!(
        workspace(&world, mine).await.files(&alice).await.is_ok(),
        "used directly, wherever who may use it acts (issue 23)"
    );
    let refused = second.attach_workspace(&alice, mine, None).await.unwrap_err();
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::WorkspaceOutOfScope(_))
        ),
        "nor attached to another session: {refused}"
    );

    assert!(world.kernel.delete_session(&alice, first.id()).await.unwrap());
    assert!(
        world.kernel.entity_stores().workspaces.get_deleted(&alice, mine).await.is_ok(),
        "deleted with it"
    );
    world.kernel.restore_session(&alice, first.id()).await.unwrap();
    assert!(
        world.kernel.entity_stores().workspaces.get(&alice, mine).await.is_ok(),
        "restored with it"
    );
    assert!(world.kernel.delete_session(&alice, first.id()).await.unwrap());
    assert!(world.kernel.purge_session(&World::system(), first.id()).await.unwrap());
    assert!(!world.files.path().join(mine.to_string()).exists(), "purged with it, its files too");
    assert!(world.files.path().join(others.to_string()).is_dir(), "the other session's stays");
    world.kernel.stop_session(&alice, second.id()).await.unwrap();
}

/// A template that names a workspace in its owner's scope finds it there:
/// every session of the user made from it shares the one (issue 251,
/// decision 13); one of that name in another storage is neither reused
/// nor replaced.
#[tokio::test]
async fn a_workspace_of_the_user_s_scope_is_found_by_every_session_of_theirs() {
    let world = agent_testing::world().await;
    let alice = World::as_user(world.alice);
    let template = template_with_workspace(&world, ScopeTemplate::UserScope, "main").await;
    let first = world
        .kernel
        .create_session_from_template(&alice, template, SessionSpec::default())
        .await
        .unwrap();
    let second = world
        .kernel
        .create_session_from_template(&alice, template, SessionSpec::default())
        .await
        .unwrap();
    assert_eq!(first.session().workspace, second.session().workspace, "the same one");
    let bobs = world
        .kernel
        .create_session_from_template(&World::as_user(world.bob), template, SessionSpec::default())
        .await
        .unwrap();
    assert_ne!(bobs.session().workspace, first.session().workspace, "bob's own");

    let elsewhere = template_with_workspace(&world, ScopeTemplate::UserScope, "other").await;
    let refused = world
        .kernel
        .create_session_from_template(&alice, elsewhere, SessionSpec::default())
        .await
        .unwrap_err();
    assert!(
        matches!(
            refused.downcast_ref::<WorkspaceError>(),
            Some(WorkspaceError::InAnotherStorage(_))
        ),
        "{refused}"
    );
    for session in [first, second] {
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }
    world.kernel.stop_session(&World::as_user(world.bob), bobs.id()).await.unwrap();
}

/// A workspace chosen as a session is made takes the place of its
/// template's, which is then neither found nor made (issue 266): none; one
/// of its maker's own - asked about as attaching it to a running session,
/// before anything is made, and never another's nor one of another
/// session's scope; or one made for the session alone, in its scope and
/// named as it, which a classification its maker is not cleared for
/// refuses, leaving no session behind.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn a_workspace_chosen_as_a_session_is_made_takes_the_place_of_its_template_s() {
    let world = agent_testing::world().await;
    let workspaces = world.kernel.workspace_manager();
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let internal = Classification::general(Confidentiality::Internal);
    let template = template_with_workspace(&world, ScopeTemplate::UserScope, "main").await;
    let hers = workspaces
        .create(
            &alice,
            WorkspaceSpec::new("hers", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let his = workspaces
        .create(&bob, WorkspaceSpec::new("his", Scope::UserScope { user_id: world.bob }, "main"))
        .await
        .unwrap();
    let views = || world.kernel.views(Viewer::new(alice.clone()));
    let choosing = |workspace| SessionSpec { workspace: Some(workspace), ..SessionSpec::default() };

    let without = world
        .kernel
        .create_session_from_template(&alice, template, choosing(WorkspaceChoice::None))
        .await
        .expect("without one");
    assert_eq!(without.session().workspace, None);

    let (attached, asked) = world
        .asked(world.kernel.create_session_from_template(
            &alice,
            template,
            choosing(WorkspaceChoice::Existing { id: hers.id, share: None }),
        ))
        .await;
    let asked = asked.lines();
    let attached = attached.expect("hers");
    assert_eq!(attached.session().workspace, Some(hers.id));
    assert_eq!(
        asked[..5],
        lines(&[
            "alice: GetSessionTemplate(system's) yes",
            "alice: CreateSession(alice's) yes",
            "alice: GetWorkspace(alice's) yes",
            "alice: Cleared(alice) internal",
            "alice: UpdateWorkspace(alice's) yes"
        ]),
        "{asked:?}"
    );
    let mut making = asked.iter().take_while(|line| !line.contains("CreateChannel"));
    assert!(
        !making.any(|line| line.contains("UpdateSession")),
        "attached as she makes the session, not as she changes it: {asked:?}"
    );

    let (refused, asked) = world
        .asked(world.kernel.create_session_from_template(
            &alice,
            template,
            choosing(WorkspaceChoice::Existing { id: his.id, share: None }),
        ))
        .await;
    assert!(not_found(&refused.unwrap_err()), "not bob's");
    assert_eq!(
        asked.lines(),
        lines(&[
            "alice: GetSessionTemplate(system's) yes",
            "alice: CreateSession(alice's) yes",
            "alice: GetWorkspace(bob's) no"
        ]),
        "refused before anything is made"
    );

    let made = world
        .kernel
        .create_session_from_template(
            &alice,
            template,
            SessionSpec {
                name: Some("Report".to_string()),
                ..choosing(WorkspaceChoice::New {
                    storage: "main".to_string(),
                    classification: internal.clone(),
                })
            },
        )
        .await
        .expect("one of its own");
    let own = world
        .kernel
        .entity_stores()
        .workspaces
        .get(&alice, made.session().workspace.expect("attached"))
        .await
        .unwrap();
    assert_eq!(
        (own.name.name.as_str(), &own.name.scope, own.storage.as_str()),
        ("Report", &Scope::SessionScope { session_id: made.id() }, "main")
    );
    assert_eq!(own.owner(), Some(world.alice));
    let refused = world
        .kernel
        .create_session_from_template(
            &alice,
            template,
            choosing(WorkspaceChoice::Existing { id: own.id, share: None }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::WorkspaceOutOfScope(_))
        ),
        "not of another session's scope: {refused}"
    );

    let sessions = views().sessions().await.unwrap().len();
    let confidential = Classification::general(Confidentiality::Confidential);
    let refused = world
        .kernel
        .create_session_from_template(
            &alice,
            template,
            choosing(WorkspaceChoice::New {
                storage: "main".to_string(),
                classification: confidential,
            }),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(refused.downcast_ref::<WorkspaceError>(), Some(WorkspaceError::NotCleared)),
        "{refused}"
    );
    assert_eq!(views().sessions().await.unwrap().len(), sessions, "no session left behind");

    let names: Vec<String> = views()
        .entities::<WorkspaceView>()
        .await
        .unwrap()
        .iter()
        .map(|w| w.name().to_string())
        .collect();
    assert!(!names.contains(&"files".to_string()), "the template's was never made: {names:?}");
    for session in [without, attached, made] {
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }
}

// --- Operations a person invokes of an agent (issues 269, 645) ---------------

/// An operation of an agent anyone may invoke - `/mark` -, a tool that does nothing, of which
/// nothing is published (`CallVisibility::HIDDEN`): the whole call to its invoker, and to whoever
/// may read the agent's context (issue 651).
#[derive(Debug)]
struct Marking {
    description: OperationDescription,
}

impl Marking {
    /// The tools of `/mark`.
    fn mark() -> FixedTools {
        let description = OperationDescription {
            visibility: CallVisibility::HIDDEN,
            ..OperationDescription::new(OperationName::new("mark").unwrap())
        };
        FixedTools::new("marks".to_string(), vec![Arc::new(Marking { description })])
    }
}

impl Operation for Marking {
    fn description(&self) -> &OperationDescription {
        &self.description
    }
}

#[async_trait]
impl Tool for Marking {
    async fn execute(&self, _invocation: &Invocation<'_>, _: &Turn<'_>) -> ToolResult<ToolOutput> {
        Ok(Value::String(format!("{}: done", self.description.name)).into())
    }
}

/// A session of alice and bob with alice's `helper`, which has the operation of `Marking`, and
/// bob's watch of the channel.
async fn with_an_agent_marking() -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, ChannelWatch) {
    with_an_agent_marking_deciding_by(Some(ApprovalStrategy::Any)).await
}

/// `with_an_agent_marking`, the channel's approver deciding by `strategy`.
async fn with_an_agent_marking_deciding_by(
    strategy: Option<ApprovalStrategy>,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, ChannelWatch) {
    let world = World::with(&[], &[&AgentsLibrary], |registry| {
        register_scripted(registry, "silent", vec![Message::new(Classification::PUBLIC)])?;
        registry.register(
            ComponentKind::new("marking").provides::<dyn ToolProvider>(),
            move |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn ToolProvider>(Arc::new(Marking::mark()));
                Ok(facets)
            },
        )?;
        Ok(())
    })
    .await;
    let mut marking = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "silent"),
                ComponentDescriptor::new("marking", "marking"),
            ],
        },
        ..world.personality("marking", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut marking)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &marking).await;
    let session = world.shared_session_deciding_by(&[helper], strategy).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let his = main.user_actor(world.bob).expect("he takes part").watch();
    (world, session, main, his)
}

/// `/participant list` (issue 560) tells bob alice's agent with the name of its personality, public
/// as its introduction is (issue 244), asking nothing beyond reading the channel - nothing of the
/// personality.
#[tokio::test]
async fn a_bystander_lists_an_agent_with_its_personality_but_reads_nothing_of_it() {
    let (world, session, main, _) = with_an_agent_marking().await;
    let bob = main.user_actor(world.bob).unwrap();

    let (reply, asked) = world.asked(bob.execute_command(None, "participant list")).await;
    let listed = reply.expect("his to read").output.expect("answered to him");
    assert!(listed.contains("- helper (@helper), agent of marking"), "{listed}");
    assert_eq!(
        asked.permissions(),
        permissions(&["bob: ShowCommand(alice's) yes", "bob: ExecuteCommand(alice's) yes"]),
        "{asked:#?}"
    );
    let of_it = asked.lines().into_iter().filter(|line| line.contains("Personality"));
    assert_eq!(of_it.count(), 0, "nothing of the personality: {asked:#?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent list` (issue 560) tells alice her agent taking part in the channel, and `/agent delete`
/// deletes it: it rests in the channel, no longer among those taking part, until it is restored.
#[tokio::test]
async fn an_agent_taking_part_is_listed_and_deleted_by_command_and_rests() {
    let (world, session, main, _) = with_an_agent_marking().await;
    let alice = main.user_actor(world.alice).unwrap();

    let listed = alice.execute_command(None, "agent list").await.unwrap().output.unwrap();
    assert!(listed.contains("- helper (@helper), of marking, in this channel"), "{listed}");
    let reply = alice.execute_command(None, "agent delete helper").await.expect("hers to delete");
    assert_eq!(
        reply.output.as_deref(),
        Some("Deleted helper; it rests in the channels it took part in until it is restored.")
    );
    let taking_part = world.participants(world.alice, session.id(), main.id()).await;
    assert!(taking_part.iter().all(|actor| actor.as_agent_id().is_none()), "{taking_part:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent taking part that bob may not read (issue 560) is not listed to him by `/agent list`,
/// though it takes part, and `/agent delete` answers him as if there were no such agent.
#[tokio::test]
async fn an_agent_a_bystander_may_not_read_is_neither_listed_nor_deleted_by_him() {
    let (world, session, main, _) = with_an_agent_marking().await;
    let bob = main.user_actor(world.bob).unwrap();

    let (reply, asked) = world.asked(bob.execute_command(None, "agent list")).await;
    let listed = reply.expect("his to run").output.expect("answered to him");
    assert_eq!(listed, "This session has no agents.", "alice's is not his to read");
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "bob: ShowCommand(alice's) yes",
            "bob: ExecuteCommand(alice's) yes",
            // The one taking part he may not read.
            "bob: GetAgent(alice's) no",
        ]),
        "{asked:#?}"
    );
    let error =
        bob.execute_command(None, "agent delete helper").await.expect_err("none he may read");
    assert!(
        matches!(
            as_command_error(&error),
            CommandError::InvalidArguments {
                reason,
                ..
            } if reason == "nobody 'helper' among the agents of this session"
        ),
        "{error}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent's operation (issues 269, 645) is invoked by whoever takes part in the channel - bob -
/// (`InvokeOperation`). Bob's actor finds whom he names among the agents by what he may invoke,
/// and asks nothing more; the channel asks again, once, as it admits the request - in the context
/// it builds for him, never the agent (issue 516). His call is the agent's to make, put to alice,
/// who answers for it; once she approved, it is made in her name on his word (`CallTool`), and
/// its result, which the channel is not shown, is his - on his page -, and on hers only as she
/// may read helper's context, as its owner (issue 651).
#[tokio::test]
async fn a_bystander_asks_an_agent_for_its_operation() {
    let (world, session, main, mut his) = with_an_agent_marking().await;
    let bob = main.user_actor(world.bob).unwrap();
    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();

    let (answered, asked) = world
        .asked(async {
            bob.execute_command(None, "mark @helper").await.expect("his to ask for");
            let approval = approval_put(&mut hers).await;
            let approved = InquiryReply::Approval { approved: true };
            alice.answer(approval, approved).await.expect("hers to approve");
            call_answered(&mut his).await
        })
        .await;
    assert_eq!(
        about_invoking_operations(&asked),
        ["bob: InvokeOperation(alice's) yes", "bob: InvokeOperation(alice's) yes"],
        "what he may invoke, then the door asking again as it admits his request"
    );
    let checked = asked.lines();
    assert!(
        checked.iter().any(|line| line == "alice as helper, asked by bob: CallTool yes"),
        "made in her name, on his word: {asked:#?}"
    );
    assert_eq!(answered.invoker, Invoker::Person(world.bob), "his own: {answered:?}");
    assert!(answered.content.starts_with("mark: done"), "the result reaches him: {answered:?}");

    let results = |user| {
        let (kernel, session, channel) = (&world.kernel, session.id(), main.id());
        async move {
            let view = kernel
                .views(Viewer::new(World::as_user(user)))
                .channel(session, channel)
                .await
                .unwrap();
            let page = view.history_page(None, 50).await.unwrap();
            let said: Vec<_> = page.events().filter_map(ActorEvent::said).collect();
            said.iter().flat_map(|m| m.tool_results.clone()).collect::<Vec<_>>()
        }
    };
    let on_his = results(world.bob).await;
    let marked = |r: &ToolCallResult| r.content.starts_with("mark: done");
    assert!(on_his.iter().any(marked), "on his page: {on_his:?}");
    let on_hers = results(world.alice).await;
    assert!(on_hers.iter().any(marked), "on hers, who reads helper's context: {on_hers:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// alice's rule allowing every call (issue 645), added to her profile.
async fn allowing_everything(world: &World) {
    let alice = World::as_user(world.alice);
    let hers =
        world.kernel.controller_manager().user_controller(&alice, world.alice).await.unwrap();
    let everything = ToolMatcher::everything();
    let rule = ApprovalRule::new(everything, RuleDecision::Allow, Reach::Everywhere, None).unwrap();
    hers.add_approval_rule(&alice, rule).await.expect("hers to set");
}

/// No rule answers what another person chose to invoke (issue 645), whatever the operation: alice
/// allows every call by a rule, yet bob's `/mark` waits for her click.
#[tokio::test]
async fn a_rule_does_not_answer_another_persons_invocation() {
    let (world, session, main, mut his) = with_an_agent_marking().await;
    allowing_everything(&world).await;
    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();

    main.user_actor(world.bob).unwrap().execute_command(None, "mark @helper").await.expect("his");
    let approval = approval_put(&mut hers).await;
    alice.answer(approval, InquiryReply::Approval { approved: true }).await.expect("her click");
    let answered = call_answered(&mut his).await;
    let by_rule: Vec<_> = answered.decisions.iter().map(|decision| decision.by_rule).collect();
    assert_eq!(by_rule, [None], "approved by her click, not her rule: {answered:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A person's rule answers their own invocation (issue 645) where it is put to them: where the
/// channel's approver decides by `Majority` or `All`, alice's `/mark` is not agreed by invoking,
/// and her rule allowing every call answers it as her click would.
#[tokio::test]
async fn a_persons_rule_answers_their_own_invocation_where_it_is_put() {
    for strategy in [ApprovalStrategy::Majority, ApprovalStrategy::All] {
        let (world, session, main, _) = with_an_agent_marking_deciding_by(Some(strategy)).await;
        allowing_everything(&world).await;
        let alice = main.user_actor(world.alice).unwrap();
        let mut hers = alice.watch();

        alice.execute_command(None, "mark @helper").await.expect("hers");
        let answered = call_answered(&mut hers).await;
        let by_rule: Vec<_> = answered.decisions.iter().map(|d| d.by_rule.is_some()).collect();
        assert_eq!(by_rule, [true], "{strategy:?}: answered by her rule: {answered:?}");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}

/// An agent's call of an operation of the session (issue 645) is asked as the agent acting for its
/// owner - whether it may see the command and run it (`ShowCommand`, `ExecuteCommand`), in the
/// agent's context, never its owner's own -, and is carried out reading from its channel.
#[tokio::test]
async fn an_agents_call_of_a_session_operation_is_asked_as_the_agent_for_its_owner() {
    let answers = agent_testing::calling_once("channel_list", serde_json::json!({}));
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, _) =
        agent_testing::offered_operations(|w| w.alice, &["channel_list"], answers, any).await;
    let ((listed, _), asked) = world
        .asked(async {
            agent_testing::asking_helper(&main, &world).await;
            agent_testing::operation_result(&main, "channel_list").await
        })
        .await;
    assert_eq!(listed.status, ToolResultStatus::Ok, "{listed:?}");
    let lines = asked.lines();
    for question in ["ShowCommand", "ExecuteCommand"] {
        assert!(
            lines.iter().any(|line| line.starts_with("alice as helper") && line.contains(question)),
            "{question} asked as the agent for alice: {lines:#?}"
        );
        assert!(
            !lines.iter().any(|line| line.starts_with("alice:") && line.contains(question)),
            "never in alice's own name: {lines:#?}"
        );
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A place's rule holds for an agent's call of an operation of the session as for any call (issue
/// 645): denied by the session's rules, `channel_list` is not carried out; and an operation for
/// persons alone - `/help` - is no tool of the agent's, though its personality names it.
#[tokio::test]
async fn a_places_rule_and_a_persons_operation_hold_against_an_agents_call() {
    let answers = agent_testing::calling_once("channel_list", serde_json::json!({}));
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, _) =
        agent_testing::offered_operations(|w| w.alice, &["channel_list"], answers, any).await;
    let hers = World::as_user(world.alice);
    let listing = ToolMatcher { tool: "channel_list".to_string(), arguments: Default::default() };
    let deny = ApprovalRule::new(listing, RuleDecision::Deny, Reach::Everywhere, None).unwrap();
    session.controller().set_approval_rules(&hers, vec![deny]).await.unwrap();
    agent_testing::asking_helper(&main, &world).await;
    let (denied, _) = agent_testing::operation_result(&main, "channel_list").await;
    assert_eq!(denied.status, ToolResultStatus::Forbidden, "{denied:?}");
    world.kernel.stop_session(&hers, session.id()).await.unwrap();

    let answers = agent_testing::calling_once("help", serde_json::json!({}));
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, _) =
        agent_testing::offered_operations(|w| w.alice, &["help"], answers, any).await;
    agent_testing::asking_helper(&main, &world).await;
    let (unknown, _) = agent_testing::operation_result(&main, "help").await;
    assert_eq!(unknown.status, ToolResultStatus::UnknownTool, "a person's alone: {unknown:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent acts with its owner's rights (issue 645): bob's agent in alice's channel renames it
/// only if bob may change it - he may not, so its call, approved by bob, who answers for it, is
/// refused, and the channel keeps its name.
#[tokio::test]
async fn an_agent_renames_a_channel_only_as_its_owner_may() {
    let answers =
        agent_testing::calling_once("channel_rename", serde_json::json!({ "name": "his" }));
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, _) =
        agent_testing::offered_operations(|w| w.bob, &["channel_rename"], answers, any).await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let bob = main.user_actor(world.bob).unwrap();
    let mut his = bob.watch();
    agent_testing::asking_helper(&main, &world).await;
    let approval = approval_put(&mut his).await;
    bob.answer(approval, InquiryReply::Approval { approved: true }).await.expect("his to approve");
    let (refused, _) = agent_testing::operation_result(&main, "channel_rename").await;
    assert_eq!(refused.status, ToolResultStatus::Forbidden, "his rights, not alice's: {refused:?}");
    assert_eq!(main.channel().name.as_str(), "main", "unchanged");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
