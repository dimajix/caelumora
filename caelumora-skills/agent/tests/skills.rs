//! Skills through the whole kernel as an agent reaches them: both plugins of skills joined to the
//! world of the security suite - the ownership policy, recording what it is asked, and alice, bob
//! and carol (`caelumora_kernel::testing`). The tests of an action that acts in someone's name
//! assert what it asks, as the suite does for the kernel's.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_body::prompt::{Prompt, PromptProvider};
use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{
    self as agent_testing, activities_until_the_turn_ends, described_tools, register_scripted,
    saying, tool_named,
};
use caelumora_agent_internal::tool::{Invocation, ToolError, ToolOutput, ToolProvider, ToolResult};
use caelumora_agent_internal::turn::TurnUnderWay;
use caelumora_api::error::RegisteredTwice;
use caelumora_compaction::component::COMPACTION_KIND;
use caelumora_compaction::plugin::CompactionPlugin;
use caelumora_compaction::KnowledgeRestorer;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::{AgentChannelState, AgentId, Personality};
use caelumora_domain::channel::ChannelState;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::testing::make_components;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
use caelumora_domain::history::testing::{items_of, messages_of};
use caelumora_domain::inquiry::InquiryReply;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{CallMeasures, Message, MessageId, MessageRole};
use caelumora_domain::operation::{CallVisibility, Invoker};
use caelumora_domain::query::Query;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
use caelumora_domain::tool::testing::make_tool_call;
use caelumora_domain::tool::{ToolCall, ToolResultStatus};
use caelumora_domain::transcript::{GivenSource, TranscriptEntry};
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::ScopedName;
use caelumora_kernel::component::testing::{built, descriptor};
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::actor::user::ChannelWatch;
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{approval_put, asked_for, call_answered, TestKernel, World};
use caelumora_microkernel::Plugin;
use caelumora_security::SecurityContext;
use caelumora_skills::manager::SkillManager;
use caelumora_skills::plugin::SkillsPlugin;
use caelumora_skills_agent::component::{
    CREATE_SKILL_TOOL_NAME, LIST_SKILLS_TOOL_NAME, LOAD_SKILL_TOOL_NAME, SKILLS_KIND,
    SKILL_SHORT_FORM, UPDATE_SKILL_TOOL_NAME,
};
use caelumora_skills_agent::plugin::SkillsAgentPlugin;
use caelumora_skills_domain::extension::{SkillReader, SkillWriter};
use caelumora_skills_domain::skill::{self, Skill};
use caelumora_store::EntityStore;
use serde_json::{json, Value};
use std::sync::Arc;

/// The plugins of the platform of a world with skills: theirs.
fn platform() -> Vec<Arc<dyn caelumora_microkernel::Plugin>> {
    vec![Arc::new(SkillsPlugin)]
}

/// The world with skills, beside the plugins of the agent side `agent_side` and the component kinds
/// `register` adds.
async fn world_of(
    agent_side: Vec<Arc<dyn Plugin>>,
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
) -> World {
    World::configured(platform(), agent_side, register, |_| {}).await
}

/// The world with skills.
async fn world() -> World {
    world_of(vec![Arc::new(InternalAgents), Arc::new(SkillsAgentPlugin)], |_| Ok(())).await
}

/// The one writer of skills of `world`.
fn manager(world: &World) -> Arc<SkillManager> {
    Arc::clone(world.kernel.services().get::<SkillManager>().expect("a service of the plugin"))
}

/// The store of skills of `world`, as the plugin has it.
fn store(world: &World) -> Arc<dyn EntityStore<Skill>> {
    world.entity_store::<Skill>()
}

/// The facet `T` of a `skills` component configured with `params`, as an agent's components are
/// built.
async fn skills<T: ?Sized + Send + Sync + 'static>(world: &World, params: Value) -> Arc<T> {
    built(&world.kernel, descriptor("skills", SKILLS_KIND, params)).await.unwrap()
}

/// Gives the agent of `turn` the skill `name` as `person`'s call of `load_skill` (`/skill`, issue
/// 645), with the tools of a component `skills` built in `world`.
async fn given_by(
    world: &World,
    turn: &mut TurnUnderWay<'_>,
    person: UserId,
    name: &str,
) -> ToolResult<ToolOutput> {
    let tools = skills::<dyn ToolProvider>(world, json!({})).await;
    let load = tool_named(tools.as_ref(), LOAD_SKILL_TOOL_NAME);
    let arguments = json!({ "name": name });
    let invocation =
        Invocation { arguments: &arguments, answers: None, invoker: Invoker::Person(person) };
    turn.invoke(&*load, &invocation).await
}

/// A session of alice and bob with alice's agent `helper`, in a channel
/// classified internal.
async fn with_an_agent(world: &World) -> (Arc<SessionLoop>, AgentId) {
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    (world.shared_session(&[helper], &[]).await, helper)
}

async fn call(
    provider: &dyn ToolProvider,
    turn: &mut TurnUnderWay<'_>,
    name: &str,
    params: Value,
) -> ToolResult<ToolOutput> {
    turn.call(&*tool_named(provider, name), &params, None).await
}

/// What the skills' prompt component gives a turn of `helper` in `session`, Alice's: the
/// catalogue.
async fn catalogue(world: &World, session: &Arc<SessionLoop>, helper: AgentId) -> Prompt {
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(session, helper, world.alice, &mut agent_channel);
    let skills = skills::<dyn PromptProvider>(world, json!({})).await;
    skills.get_prompt(&turn.situation()).await.unwrap()
}

// --- The component --------------------------------------------------------

#[tokio::test]
async fn the_catalogue_lists_what_may_be_loaded_and_load_skill_gives_its_text_as_knowledge() {
    let world = world().await;
    let (session, helper) = with_an_agent(&world).await;
    let provider = skills::<dyn ToolProvider>(&world, json!({})).await;
    let prompt = catalogue(&world, &session, helper).await;
    assert_eq!(prompt.text, "", "nothing to list, no part");

    let internal = Classification::general(Confidentiality::Internal);
    let made = manager(&world)
        .create(
            &SecurityContext::system(),
            "release-notes",
            Scope::GlobalScope,
            "How we write a release note",
            "1. Collect.\n2. Group.",
            internal.clone(),
        )
        .await
        .unwrap();
    let prompt = catalogue(&world, &session, helper).await;
    let mut agent_channel = AgentChannel::default();
    assert!(
        prompt.text.starts_with("[Skills you can load]")
            && prompt.text.contains("- release-notes: How we write a release note"),
        "{}",
        prompt.text
    );
    assert!(!prompt.text.contains("Collect"), "the catalogue, not the text");
    assert_eq!(prompt.classification, Some(internal.clone()));

    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let listed = call(provider.as_ref(), &mut turn, LIST_SKILLS_TOOL_NAME, serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(
        listed.value,
        serde_json::json!({
            "skills": [{
                "name": "release-notes",
                "description": "How we write a release note",
                "skill_id": made.id,
            }],
        }),
        "each with its id, for a frontend to link to"
    );
    assert_eq!(listed.classification, Some(internal.clone()));
    drop(turn);

    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let loaded = call(
        provider.as_ref(),
        &mut turn,
        LOAD_SKILL_TOOL_NAME,
        serde_json::json!({ "name": "release-notes" }),
    )
    .await
    .unwrap();
    assert_eq!(
        loaded.value,
        serde_json::json!({ "status": "loaded", "name": "release-notes", "skill_id": made.id }),
        "the result only names it"
    );
    assert_eq!(
        loaded.classification,
        Some(internal.clone()),
        "classified as the skill, as the catalogue names it"
    );
    drop(turn);
    let line = ThreadId::line(session.channels()[0].id());
    let turn = agent_channel.state().turn(line);
    let read = turn.unwrap().work.context.frame.knowledge.clone();
    let as_read = |source: &KnowledgeSource| {
        source.about::<Skill>() == Some((made.id, Some(skill::digest("1. Collect.\n2. Group."))))
    };
    assert!(
        matches!(read.as_slice(), [KnowledgeRef { source, .. }] if as_read(source)),
        "{read:?}"
    );
    let given = agent_channel.state().record.transcript.last(line).map(|node| &node.entry);
    assert!(
        matches!(
            given,
            Some(TranscriptEntry::Given { message, source: Some(GivenSource::Knowledge(source)) })
                if as_read(source)
                    && message.content.as_deref()
                        == Some("[Skill: release-notes]\n1. Collect.\n2. Group.\n")
                    && message.classification == internal
        ),
        "its text given to read, under its title, as what it is (issue 389): {given:?}"
    );

    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let absent = call(
        provider.as_ref(),
        &mut turn,
        LOAD_SKILL_TOOL_NAME,
        serde_json::json!({ "name": "nothing" }),
    )
    .await;
    assert!(matches!(absent, Err(ToolError::InvalidParameter(_))), "the model's to correct");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since laid out (issue 624)")]
async fn an_agent_writes_a_skill_of_its_owners_classified_as_what_it_saw_and_raises_one_it_changes()
{
    let world = world().await;
    let (session, helper) = with_an_agent(&world).await;
    let provider = skills::<dyn ToolProvider>(&world, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let created = call(
        provider.as_ref(),
        &mut turn,
        CREATE_SKILL_TOOL_NAME,
        serde_json::json!({
            "name": "deploy",
            "description": "How we deploy",
            "body": "1. Build.",
            "scope": "session",
        }),
    )
    .await
    .unwrap();
    assert_eq!(created.value["status"], "created");
    let created_id = created.value["skill_id"].clone();
    let global = call(
        provider.as_ref(),
        &mut turn,
        CREATE_SKILL_TOOL_NAME,
        serde_json::json!({ "name": "other", "description": "d", "body": "b", "scope": "global" }),
    )
    .await;
    assert!(matches!(global, Err(ToolError::InvalidParameter(_))), "never global");
    let twice = call(
        provider.as_ref(),
        &mut turn,
        CREATE_SKILL_TOOL_NAME,
        serde_json::json!({
            "name": "Deploy",
            "description": "d",
            "body": "b",
            "scope": "session",
        }),
    )
    .await;
    assert!(
        matches!(twice, Err(ToolError::InvalidParameter(ref m)) if m.contains("update it instead")),
        "{twice:?}"
    );
    let mine = call(
        provider.as_ref(),
        &mut turn,
        CREATE_SKILL_TOOL_NAME,
        serde_json::json!({
            "name": "notes",
            "description": "How we take notes",
            "body": "Short.",
            "scope": "user",
        }),
    )
    .await;
    assert!(mine.is_ok(), "{mine:?}");
    drop(turn);

    let skills = store(&world)
        .list(&SecurityContext::system(), &Query::all())
        .await
        .map(|page| page.items)
        .unwrap();
    let deploy = skills.iter().find(|s| s.name.name.as_str() == "deploy").expect("made");
    let owner = ActorId::User(world.alice);
    assert_eq!(
        (deploy.security_attributes.owner_id, &deploy.name.scope),
        (owner, &Scope::SessionScope { session_id: session.id() }),
        "its owner's, in the session"
    );
    assert_eq!(
        deploy.classification,
        Classification::PUBLIC,
        "what the turn had seen: nothing above public"
    );
    let notes = skills.iter().find(|s| s.name.name.as_str() == "notes").expect("made");
    assert_eq!(notes.name.scope, Scope::UserScope { user_id: world.alice });

    // A turn that saw something internal writes it into the skill: raised first.
    let internal = Classification::general(Confidentiality::Internal);
    let mut agent_channel = AgentChannel::default();
    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    turn.record_seen(&internal);
    let updated = call(
        provider.as_ref(),
        &mut turn,
        UPDATE_SKILL_TOOL_NAME,
        serde_json::json!({ "name": "deploy", "body": "1. Build.\n2. Ship." }),
    )
    .await
    .unwrap();
    assert_eq!(updated.value["status"], "updated");
    assert_eq!(
        updated.value["skill_id"], created_id,
        "the skill it changed, for a frontend to link to"
    );
    let nothing = call(
        provider.as_ref(),
        &mut turn,
        UPDATE_SKILL_TOOL_NAME,
        serde_json::json!({ "name": "deploy" }),
    )
    .await;
    assert!(matches!(nothing, Err(ToolError::InvalidParameter(_))), "nothing to change");
    drop(turn);
    let deploy = store(&world).get(&SecurityContext::system(), deploy.id).await.unwrap();
    assert_eq!(
        (deploy.body.as_str(), &deploy.classification),
        ("1. Build.\n2. Ship.", &internal),
        "the new steps, classified as what was seen"
    );
    assert_eq!(created_id, serde_json::json!(deploy.id), "the skill it made");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

#[tokio::test]
async fn an_approver_is_shown_the_skill_whole() {
    let world = world().await;
    let provider = skills::<dyn ToolProvider>(&world, json!({})).await;
    let shown = tool_named(provider.as_ref(), CREATE_SKILL_TOOL_NAME)
        .describe(&serde_json::json!({
            "name": "deploy",
            "description": "How we deploy",
            "body": "1. Build.\n2. Ship.",
            "scope": "user",
        }))
        .unwrap()
        .unwrap();
    assert_eq!(shown, "Write the skill \"deploy\" (for every session of the agent's owner): How we deploy\n\n1. Build.\n2. Ship.");
    let unchanged = tool_named(provider.as_ref(), UPDATE_SKILL_TOOL_NAME)
        .describe(&serde_json::json!({ "name": "deploy" }));
    assert!(
        matches!(&unchanged, Err(ToolError::InvalidParameter(m)) if m.contains("new steps")),
        "a change that changes nothing is no call to approve: {unchanged:?}"
    );
    let tools = described_tools(provider.as_ref());
    assert!(
        tools
            .iter()
            .filter(|t| t.is_tool_named(CREATE_SKILL_TOOL_NAME)
                || t.is_tool_named(UPDATE_SKILL_TOOL_NAME))
            .all(|t| t.requires_approval),
        "approved by default"
    );
    let unapproved = described_tools(
        skills::<dyn ToolProvider>(&world, json!({ "requires_approval": false })).await.as_ref(),
    );
    assert!(unapproved.iter().all(|t| !t.requires_approval), "unless configured otherwise");
}

#[tokio::test]
async fn load_skill_shows_the_channel_which_skill_it_loaded_not_what_it_gave() {
    use caelumora_skills_agent::component::{SKILL_LIST_PRESENTATION, SKILL_PRESENTATION};
    let world = world().await;
    let tools = described_tools(skills::<dyn ToolProvider>(&world, json!({})).await.as_ref());
    let load = tools.iter().find(|t| t.is_tool_named(LOAD_SKILL_TOOL_NAME)).unwrap();
    assert_eq!(
        load.visibility,
        CallVisibility::SHOWN,
        "its result names the skill; its text is given to the agent, not published (issue 389)"
    );
    let skills: Vec<_> = tools
        .iter()
        .filter(|t| t.presentation == SKILL_PRESENTATION)
        .map(|t| t.tool_name())
        .collect();
    assert_eq!(
        skills,
        [LOAD_SKILL_TOOL_NAME, CREATE_SKILL_TOOL_NAME, UPDATE_SKILL_TOOL_NAME],
        "shown as a skill"
    );
    let list = tools.iter().find(|t| t.is_tool_named(LIST_SKILLS_TOOL_NAME)).unwrap();
    assert_eq!(
        (list.presentation, list.visibility),
        (SKILL_LIST_PRESENTATION, CallVisibility::SHOWN),
        "the catalogue as a list of skills"
    );
    assert!(
        tools
            .iter()
            .filter(
                |t| t.is_tool_named(LOAD_SKILL_TOOL_NAME) || t.is_tool_named(LIST_SKILLS_TOOL_NAME)
            )
            .all(|t| !t.requires_approval),
        "reading needs no approval"
    );
}

/// Issue 323: a skill given before a compaction is given again as it is
/// now - one that can no longer be loaded where the agent is is not.
#[tokio::test]
async fn the_skills_given_are_given_again_where_they_may_still_be_loaded() {
    let world = world().await;
    let (session, helper) = with_an_agent(&world).await;
    let internal = Classification::general(Confidentiality::Internal);
    let manager = manager(&world);
    let kept = manager
        .create(
            &SecurityContext::system(),
            "release-notes",
            Scope::GlobalScope,
            "How we write a release note",
            "1. Collect.",
            internal.clone(),
        )
        .await
        .unwrap();
    let gone = manager
        .create(
            &SecurityContext::system(),
            "deploy",
            Scope::GlobalScope,
            "How we deploy",
            "1. Build.",
            internal,
        )
        .await
        .unwrap();
    let mut agent_channel = AgentChannel::default();
    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    given_by(&world, &mut turn, world.alice, "release-notes").await.expect("given");
    let system = SecurityContext::system();
    let kept_skill = manager.controller(&system, kept.id).await.unwrap();
    kept_skill.set_body(&system, "1. Collect.\n2. Group.").await.unwrap();
    manager.delete(&SecurityContext::system(), gone.id).await.unwrap();

    let again = skills::<dyn KnowledgeRestorer>(&world, json!({}))
        .await
        .give_again(
            &turn.situation(),
            &[
                KnowledgeSource::entity::<Skill>(gone.id, None),
                KnowledgeSource::entity::<Skill>(kept.id, None),
            ],
        )
        .await
        .unwrap();
    let again: Vec<_> =
        again.iter().map(|given| (given.name.as_str(), given.text.as_str())).collect();
    assert_eq!(
        again,
        [("release-notes", "[Skill: release-notes]\n1. Collect.\n2. Group.\n")],
        "as it is now; not the deleted one"
    );
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 541: a skill that stands in the agent's transcript as it is is not given again by
/// `load_skill`, which answers `given above` - whoever invoked it, its model or a person by
/// `/skill` (issue 645) -; once it changed, it is.
#[tokio::test]
async fn a_skill_that_stands_given_as_it_is_is_not_given_again() {
    let world = world().await;
    let (session, helper) = with_an_agent(&world).await;
    let internal = Classification::general(Confidentiality::Internal);
    let manager = manager(&world);
    let made = manager
        .create(
            &SecurityContext::system(),
            "release-notes",
            Scope::GlobalScope,
            "How we write a release note",
            "1. Collect.",
            internal,
        )
        .await
        .unwrap();
    let tools = skills::<dyn ToolProvider>(&world, json!({})).await;
    let load = json!({ "name": "release-notes" });
    let mut agent_channel = AgentChannel::default();
    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let given = given_by(&world, &mut turn, world.alice, "release-notes").await.expect("given");
    assert_eq!(given.value["status"], "loaded", "{:?}", given.value);

    let loaded = call(tools.as_ref(), &mut turn, LOAD_SKILL_TOOL_NAME, load.clone()).await.unwrap();
    assert_eq!(
        loaded.value,
        json!({ "status": "given above", "name": "release-notes", "skill_id": made.id }),
        "the skill alice gave stands above"
    );
    let again = given_by(&world, &mut turn, world.alice, "release-notes").await.expect("answered");
    assert_eq!(again.value["status"], "given above", "{:?}", again.value);

    let system = SecurityContext::system();
    let made_skill = manager.controller(&system, made.id).await.unwrap();
    made_skill.set_body(&system, "1. Collect.\n2. Group.").await.unwrap();
    let changed = call(tools.as_ref(), &mut turn, LOAD_SKILL_TOOL_NAME, load).await.unwrap();
    assert_eq!(changed.value["status"], "loaded", "changed, it is given");
    drop(turn);
    let given = agent_channel
        .state()
        .record
        .transcript
        .entries(ThreadId::line(session.channels()[0].id()))
        .filter(|node| node.entry.knowledge().is_some())
        .count();
    assert_eq!(given, 2, "as it was, once, and as it is now");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 413: the `compaction` component asks the agent's `skills` for what it can give again - the
/// skills given in the part of the context it replaces -, and gives again after the summary those
/// the agent's model still needs, as `/compact` tells: `release-notes`, not the quiz of a task
/// that is over.
#[tokio::test]
async fn a_compaction_gives_again_the_skills_given_in_the_part_it_replaces_that_are_still_needed() {
    // As a call of a model whose context holds 1000 tokens answered, given `prompt` tokens.
    let measured = |prompt: u64, text: &str| Message {
        measures: Some(CallMeasures {
            prompt_tokens: Some(prompt),
            completion_tokens: Some(10),
            context_size: Some(1000),
            ..CallMeasures::default()
        }),
        ..saying(text)
    };
    let script = vec![
        measured(100, "Hi."),
        measured(300, "Fine."),
        measured(50, "They met."),
        measured(60, "skill release-notes"),
    ];
    let world = world_of(
        vec![Arc::new(InternalAgents), Arc::new(SkillsAgentPlugin), Arc::new(CompactionPlugin)],
        |registry| register_scripted(registry, "scripted", script),
    )
    .await;
    let mut skilled = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "scripted"),
                ComponentDescriptor::new("skills", SKILLS_KIND),
                // Keeping no more than the newest answer.
                ComponentDescriptor {
                    params: json!({ "keep": 0.01 }),
                    ..ComponentDescriptor::new("compaction", COMPACTION_KIND)
                },
            ],
        },
        ..world.personality("skilled", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut skilled)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &skilled).await;
    for (name, body) in [("release-notes", "1. Collect."), ("quiz-round", "1. Ask.")] {
        manager(&world)
            .create(
                &World::as_user(world.alice),
                name,
                Scope::UserScope { user_id: world.alice },
                "How it is done",
                body,
                Classification::general(Confidentiality::Internal),
            )
            .await
            .expect("hers to make");
    }
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = main.user_actor(world.alice).unwrap();
    let mut events = main.observe();
    let mut hers = alice.watch();

    alice.send_message(None, Some("@helper hello".to_string()), None, Vec::new()).await.unwrap();
    activities_until_the_turn_ends(&mut events, helper).await.1.expect("answered");
    for name in ["quiz-round", "release-notes"] {
        alice
            .execute_command(None, &format!("{SKILL_SHORT_FORM} @helper {name}"))
            .await
            .expect("hers");
        call_answered(&mut hers).await;
        // Each call is a turn of its own: its end is what the channel shows of it last.
        activities_until_the_turn_ends(&mut events, helper).await.1.expect("its turn ended");
    }
    alice.send_message(None, Some("@helper next".to_string()), None, Vec::new()).await.unwrap();
    activities_until_the_turn_ends(&mut events, helper).await.1.expect("answered");
    alice.execute_command(None, "compact @helper").await.expect("hers, as its owner");

    let told = call_answered(&mut hers).await;
    assert!(
        told.content.contains(
            "Given again: skill release-notes. No longer needed, not given again: skill quiz-round."
        ),
        "{told:?}"
    );
    let state = world
        .store
        .state_store()
        .get::<AgentChannelState>((helper, main.id()))
        .await
        .unwrap()
        .unwrap();
    let texts: Vec<_> = state
        .record
        .transcript
        .messages(ThreadId::line(main.id()))
        .into_iter()
        .filter_map(|m| m.content)
        .collect();
    assert_eq!(
        texts[1..],
        ["[Skill: release-notes]\n1. Collect.\n", "Fine."],
        "after the summary, the skill still needed alone: {texts:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- The views -------------------------------------------------------------

/// Decision 3 of issue 516, through an act: an agent's work lists the skills its owner's roles
/// clear it for as they are at each call. An internal skill of alice's is listed by her agent's
/// `list_skills` while her role clears her for it, and is gone from the next call of the same turn
/// once the role is taken.
#[tokio::test]
async fn an_agent_lists_the_skills_its_owners_roles_clear_it_for_as_they_are_at_each_call() {
    let world = world().await;
    let (session, helper) = with_an_agent(&world).await;
    manager(&world)
        .create(
            &World::as_user(world.alice),
            "handbook",
            Scope::UserScope { user_id: world.alice },
            "How we work",
            "Read it first.",
            Classification::general(Confidentiality::Internal),
        )
        .await
        .expect("hers");
    let provider = skills::<dyn ToolProvider>(&world, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let mut turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let listed = |output: ToolOutput| output.value["skills"].as_array().unwrap().len();

    let before =
        call(provider.as_ref(), &mut turn, LIST_SKILLS_TOOL_NAME, json!({})).await.unwrap();
    assert_eq!(listed(before), 1, "cleared for it by her role");
    world.take_roles(world.alice).await;
    let after = call(provider.as_ref(), &mut turn, LIST_SKILLS_TOOL_NAME, json!({})).await.unwrap();
    assert_eq!(listed(after), 0, "not any more, at the next call");
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 516: what a work reads of skills is handed out where it reads, what it writes by only
/// where it acts - a prompt part cannot write a skill.
#[tokio::test]
async fn a_skills_writer_is_handed_out_where_the_work_acts_its_reader_where_it_reads() {
    let world = world().await;
    let (session, helper) = with_an_agent(&world).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert!(turn.situation().reader::<dyn SkillReader>().await.is_some(), "read where it reads");
    assert!(turn.situation().reader::<dyn SkillWriter>().await.is_none(), "but not written by");
    assert!(turn.situation().has_writer::<dyn SkillWriter>().await, "though there is one");
    assert!(turn.view().writer::<dyn SkillWriter>().await.is_some(), "written where it acts");
    assert!(turn.view().writer::<dyn SkillReader>().await.is_none(), "a reader is no writer");
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

// --- Who may do what (issue 22, the security suite) -------------------------

/// A session of alice and bob with alice's `helper`, which has the `skills`
/// component, and a skill of alice's, `release-notes`, classified as the
/// channel; and how bob's stream shows him what comes of his commands.
async fn with_a_skilled_agent() -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId, ChannelWatch)
{
    let world = world_of(vec![Arc::new(InternalAgents), Arc::new(SkillsAgentPlugin)], |registry| {
        register_scripted(registry, "silent", vec![Message::new(Classification::PUBLIC)])
    })
    .await;
    let mut skilled = Personality {
        components: make_components(&[("model", "silent"), ("skills", SKILLS_KIND)]),
        ..world.personality("skilled", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut skilled)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &skilled).await;
    let internal = Classification::general(Confidentiality::Internal);
    manager(&world)
        .create(
            &World::as_user(world.alice),
            "release-notes",
            Scope::UserScope { user_id: world.alice },
            "How we write a release note",
            "1. Collect.\n2. Group.",
            internal,
        )
        .await
        .expect("hers to make");
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let his = main.user_actor(world.bob).expect("he takes part").watch();
    (world, session, main, helper, his)
}

/// A skill loaded on a person's word (issues 22, 645) is loaded by the agent for its owner: bob's
/// `/skill` - put to alice, who answers for the agent, and approved by her - loads alice's skill
/// into her agent, `UseSkill` asked as the agent for alice, bob the initiator. Its text goes into
/// the agent's transcript in bob's name, as what is given to read, and the channel's history
/// records the call, not the text.
#[tokio::test]
async fn an_agent_loads_a_skill_for_its_owner_whoever_asked() {
    let (world, session, main, helper, mut his) = with_a_skilled_agent().await;

    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();
    let (answer, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .unwrap()
                .execute_command(None, "skill @helper release-notes")
                .await
                .expect("his to give");
            let approval = approval_put(&mut hers).await;
            let approved = InquiryReply::Approval { approved: true };
            alice.answer(approval, approved).await.expect("hers to approve");
            call_answered(&mut his).await
        })
        .await;
    let asked = asked.lines();
    assert!(answer.status.is_ok() && answer.content.contains("release-notes"), "{answer:?}");
    let using: Vec<&String> = asked.iter().filter(|line| line.contains("UseSkill")).collect();
    assert_eq!(
        using,
        ["alice as helper, asked by bob: UseSkill(alice's) yes"],
        "for its owner, asked by him"
    );

    let state = world
        .store
        .state_store()
        .get::<AgentChannelState>((helper, main.id()))
        .await
        .unwrap()
        .unwrap();
    let given = state
        .record
        .transcript
        .messages(ThreadId::line(main.id()))
        .into_iter()
        .last()
        .expect("given");
    assert!(
        given
            .content
            .as_deref()
            .is_some_and(|c| c.starts_with("[Skill: release-notes]\n1. Collect.")),
        "{given:?}"
    );
    assert_eq!(
        (given.sender_id, given.sender_name.as_str(), given.role),
        (ActorId::User(world.bob), "bob", MessageRole::System),
        "in his name, as what is given to read (issue 539)"
    );
    let stored = world.store.state_store().get::<ChannelState>(main.id()).await.unwrap().unwrap();
    assert!(
        messages_of(stored.history()).iter().all(|m| !m
            .content
            .as_deref()
            .unwrap_or_default()
            .contains("Collect.")),
        "nothing of the text in the channel's history"
    );
    assert!(
        items_of(stored.history()).iter().any(|item| matches!(
            item,
            ActorEvent::CompleteMessageGenerated(message) if message.tool_calls.iter().any(|call| {
                call.function_name == LOAD_SKILL_TOOL_NAME
                    && call.invoker == Invoker::Person(world.bob)
            })
        )),
        "but the call"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A skill classified above the channel (issue 22) may not flow into it:
/// the agent neither lists it nor loads it, and answers for it as for one
/// that does not exist.
#[tokio::test]
async fn a_skill_classified_above_the_channel_is_neither_listed_nor_loaded() {
    let (world, session, main, _, _) = with_a_skilled_agent().await;
    manager(&world)
        .create(
            &World::system(),
            "secret-plan",
            Scope::GlobalScope,
            "What is not said",
            "Nothing.",
            Classification::general(Confidentiality::StrictlyConfidential),
        )
        .await
        .expect("the system's");

    let alice = main.user_actor(world.alice).unwrap();
    let mut hers = alice.watch();
    alice.execute_command(None, "skills @helper").await.expect("hers to ask");
    let listed = call_answered(&mut hers).await.content;
    assert!(listed.contains("release-notes") && !listed.contains("secret-plan"), "{listed}");

    alice.execute_command(None, "skill @helper secret-plan").await.expect("sent");
    let refused = call_answered(&mut hers).await;
    assert!(
        refused.status == ToolResultStatus::InvalidArguments
            && refused.content.contains("there is no skill named")
            && refused.content.contains("secret-plan"),
        "as absent: {refused:?}"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A session of alice and bob with alice's `helper`, whose model calls the
/// tool `function` with `arguments` once it is asked, and which writes
/// skills without approval; and a skill of bob's, `review`, shared with
/// alice.
async fn with_a_writing_agent(
    function: &str,
    arguments: Value,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>) {
    let call = Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments,
            ..make_tool_call(function)
        }],
        content: None,
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    };
    let world = world_of(vec![Arc::new(InternalAgents), Arc::new(SkillsAgentPlugin)], |registry| {
        register_scripted(registry, "writing", vec![call])
    })
    .await;
    let mut writing = Personality {
        components: ComponentConfig {
            component_nodes: vec![
                ComponentDescriptor::new("model", "writing"),
                ComponentDescriptor {
                    params: serde_json::json!({ "requires_approval": false }),
                    ..ComponentDescriptor::new("skills", SKILLS_KIND)
                },
            ],
        },
        ..world.personality("writing", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut writing)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &writing).await;
    let review = manager(&world)
        .create(
            &World::as_user(world.bob),
            "review",
            Scope::GlobalScope,
            "How we review",
            "Read it twice.",
            Classification::general(Confidentiality::Internal),
        )
        .await
        .expect("his to make");
    let mut shared = Skill {
        security_attributes: SecurityAttributes::owned_by(ActorId::User(world.bob))
            .granting(Subject::Actor(ActorId::User(world.alice)), Grant::Read),
        ..review
    };
    store(&world).update(&World::as_user(world.bob), &mut shared).await.expect("shared with alice");
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    (world, session, main)
}

/// A skill an agent writes (issue 22) is its owner's - asked as the agent
/// for its owner, whoever asked - and lies in the session's scope it asked
/// for, classified as what its turn had seen.
#[tokio::test]
async fn an_agents_skill_belongs_to_its_owner_and_lies_in_the_session() {
    let arguments = serde_json::json!({
        "name": "deploy",
        "description": "How we deploy",
        "body": "1. Build.",
        "scope": "session",
    });
    let (world, session, main) = with_a_writing_agent("create_skill", arguments).await;

    let (_, asked) = world
        .asked(async {
            main.user_actor(world.bob)
                .unwrap()
                .send_message(None, Some("@helper write it down".to_string()), None, Vec::new())
                .await
                .expect("sent");
            asked_for(&world, "alice as helper, asked by bob: CreateSkill(alice's) yes").await;
        })
        .await;
    let asked = asked.lines();
    assert!(
        asked.iter().any(|line| line == "alice as helper, asked by bob: CreateSkill(alice's) yes"),
        "{asked:?}"
    );
    let skills =
        store(&world).list(&World::system(), &Query::all()).await.map(|page| page.items).unwrap();
    let deploy = skills.iter().find(|s| s.name.name.as_str() == "deploy").expect("written");
    assert_eq!(
        deploy.security_attributes.owner_id,
        ActorId::User(world.alice),
        "the agent's owner's"
    );
    assert_eq!(
        deploy.name.scope,
        Scope::SessionScope { session_id: session.id() },
        "in the session's scope"
    );
    assert!(
        deploy.classification.surely_flows_to(&main.classification()),
        "classified as what the turn saw, never above the channel"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A skill shared with the agent's owner is loaded, not changed: changing a
/// skill (`UpdateSkill`) is its owner's alone, also through an agent.
#[tokio::test]
async fn an_agent_changes_only_skills_of_its_owners() {
    let arguments = serde_json::json!({ "name": "review", "body": "Skip it." });
    let (world, session, main) = with_a_writing_agent("update_skill", arguments).await;

    main.user_actor(world.bob)
        .unwrap()
        .send_message(None, Some("@helper change it".to_string()), None, Vec::new())
        .await
        .expect("sent");
    asked_for(&world, "alice as helper, asked by bob: UpdateSkill(bob's) no").await;
    let review = store(&world)
        .find_by_name(&World::system(), &ScopedName::new("review", Scope::GlobalScope).unwrap())
        .await
        .unwrap();
    assert_eq!(review.body.as_str(), "Read it twice.", "unchanged");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// The plugin of the agent side brings the component, the plugin of the platform what it reaches
/// skills by: the plugin of the agent side alone keeps the kernel from being built, as no plugin
/// binds the reader of skills.
#[test]
fn the_plugin_of_the_agent_side_needs_the_platforms() {
    let alone = TestKernel { agent_side: vec![Arc::new(SkillsAgentPlugin)], ..Default::default() }
        .try_build()
        .expect_err("no plugin binds the reader");
    let message = format!("{alone:#}");
    assert!(message.contains("SkillReader, which no plugin binds"), "{message}");
    let both = TestKernel {
        platform: platform(),
        agent_side: vec![Arc::new(SkillsAgentPlugin)],
        ..Default::default()
    };
    both.try_build().expect("both");
}
