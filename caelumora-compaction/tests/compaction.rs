//! Compaction through the whole kernel (issues 16, 284, 464): the library joined to the world of
//! the security suite - the ownership policy, recording what it is asked, and alice, bob and carol
//! (`caelumora_kernel::testing`) - with the agents whose model runs here (`InternalAgents`). An
//! agent compacts on its own as an activity before a model call, and when its owner asks with
//! `/compact`.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{
    activities_until_the_turn_ends, register_scripted, saying,
};
use caelumora_agent_internal::tool::sleep::SLEEP_KIND;
use caelumora_compaction::component::COMPACTION_KIND;
use caelumora_compaction::library::CompactionLibrary;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::{AgentId, Personality};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::inquiry::InquiryReply;
use caelumora_domain::message::{CallMeasures, Message};
use caelumora_domain::tool::testing::make_tool_call;
use caelumora_domain::tool::ToolCall;
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{approval_put, call_answered, World};
use serde_json::json;
use std::sync::Arc;

/// The `compaction` component, as a personality lists it.
fn compaction() -> ComponentDescriptor {
    ComponentDescriptor::new("compaction", COMPACTION_KIND)
}

/// `message` as a call of a model whose context holds 1000 tokens answered it, given `prompt`
/// tokens.
fn measured(prompt: u64, message: Message) -> Message {
    Message {
        measures: Some(CallMeasures {
            prompt_tokens: Some(prompt),
            completion_tokens: Some(10),
            context_size: Some(1000),
            ..CallMeasures::default()
        }),
        ..message
    }
}

/// A world whose model, of the kind `scripted`, gives `answers`, one per call.
async fn world(answers: Vec<Message>) -> World {
    World::with(
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(CompactionLibrary)],
        |registry| register_scripted(registry, "scripted", answers),
    )
    .await
}

/// The agent `helper` of alice in `world`, with the scripted model and `listed`, in a session she
/// shares with bob, and its channel.
async fn helper_with(
    world: &World,
    listed: Vec<ComponentDescriptor>,
) -> (Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    let mut components = vec![ComponentDescriptor::new("model", "scripted")];
    components.extend(listed);
    let mut personality = Personality {
        components: ComponentConfig { component_nodes: components },
        ..world.personality("helping", None, &[]).await
    };
    world
        .kernel
        .entity_stores()
        .personalities
        .update(&World::system(), &mut personality)
        .await
        .unwrap();
    let helper = world.agent("helper", world.alice, &personality).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    (session, main, helper)
}

/// The agent `helper` of alice, with the sleep tool and `listed`, that answered her "@helper
/// hello" with "Hi." and then heard "@helper take a nap", which it answers by calling the sleep
/// tool, its context full once that call is in - 910 of 1000 -, and then by `afterwards`, one
/// answer a call; and what it told of its activities in the turn of the nap, and how that turn
/// ended. Mentioned, since nobody else asks it.
async fn napping_with(
    listed: Vec<ComponentDescriptor>,
    afterwards: Vec<Message>,
) -> (World, Arc<SessionLoop>, Arc<ChannelLoop>, AgentId, (Vec<String>, Result<Vec<Message>, String>))
{
    let nap = ToolCall {
        id: Some("1".to_string()),
        arguments: json!({ "seconds": 0 }),
        ..make_tool_call("sleep")
    };
    let mut script = vec![
        measured(100, saying("Hi.")),
        measured(900, Message { tool_calls: vec![nap], ..saying("") }),
    ];
    script.extend(afterwards);
    let world = world(script).await;
    let sleep = ComponentDescriptor {
        params: json!({ "requires_approval": false }),
        ..ComponentDescriptor::new("sleep", SLEEP_KIND)
    };
    let (session, main, helper) = helper_with(&world, [vec![sleep], listed].concat()).await;
    let mut events = main.observe();
    let alice = main.user_actor(world.alice).unwrap();
    alice.send_message(None, Some("@helper hello".to_string()), None, Vec::new()).await.unwrap();
    activities_until_the_turn_ends(&mut events, helper).await.1.expect("answered");
    alice
        .send_message(None, Some("@helper take a nap".to_string()), None, Vec::new())
        .await
        .unwrap();
    let napped = activities_until_the_turn_ends(&mut events, helper).await;
    (world, session, main, helper, napped)
}

#[tokio::test]
async fn an_agent_whose_context_fills_up_compacts_it_on_its_own_before_its_next_call() {
    let (world, session, main, helper, (told, answer)) = napping_with(
        vec![compaction()],
        vec![measured(800, saying("They greeted each other.")), measured(300, saying("Done."))],
    )
    .await;

    assert_eq!(
        told,
        [
            "started compacting its context".to_string(),
            "busy".to_string(),
            "finished: helper compacted its context: 2 messages replaced, 3 kept as they were."
                .to_string(),
        ],
        "the users see it compact, and what came of it"
    );
    let said: Vec<_> = answer
        .expect("answered")
        .iter()
        .filter_map(|m| m.content.clone())
        .filter(|c| !c.is_empty())
        .collect();
    assert_eq!(said, ["Done."], "the turn goes on, the summary no part of its answer");
    let recorded = main.history_entries().await.into_iter().any(|item| {
        matches!(
            item.event,
            ActorEvent::ActivityFinished { activity, .. } if activity == "compacting its context"
        )
    });
    assert!(recorded, "the channel records it where it happened");
    let stored = main.stored_agent_channel_state(helper).await.unwrap();
    let now: Vec<_> = stored
        .record
        .transcript
        .messages(ThreadId::line(main.id()))
        .into_iter()
        .filter_map(|m| m.content)
        .filter(|c| !c.is_empty())
        .collect();
    assert!(
        now[0].contains("They greeted each other.")
            && !now.iter().any(|c| c == "@helper hello" || c == "Hi."),
        "the older messages replaced: {now:?}"
    );
    assert_eq!(
        stored.thread(ThreadId::line(main.id())).and_then(|part| part.used).map(|u| u.calls),
        Some(4),
        "the summary's call counts as used"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

#[tokio::test]
async fn a_compaction_that_fails_ends_the_turn() {
    // The model writes no summary.
    let (world, session, main, helper, (told, ended)) =
        napping_with(vec![compaction()], vec![saying("")]).await;

    assert_eq!(told, ["started compacting its context".to_string(), "busy".to_string()]);
    assert_eq!(
        ended.err().as_deref(),
        Some("helper could not compact its context: its model wrote no summary"),
        "given up: the call it was to make room for would not fit"
    );
    let stored = main.stored_agent_channel_state(helper).await.unwrap();
    assert!(
        stored
            .record
            .transcript
            .messages(ThreadId::line(main.id()))
            .iter()
            .any(|m| m.content.as_deref() == Some("Hi.")),
        "the transcript as it was"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

#[tokio::test]
async fn an_agent_whose_personality_does_not_list_compaction_does_not_compact() {
    let (world, session, main, helper, (told, answer)) =
        napping_with(Vec::new(), vec![measured(300, saying("Done."))]).await;

    assert!(told.is_empty(), "nothing done of its own accord: {told:?}");
    assert!(answer.is_ok(), "the call made with the context as it is");
    let stored = main.stored_agent_channel_state(helper).await.unwrap();
    assert!(
        stored
            .record
            .transcript
            .messages(ThreadId::line(main.id()))
            .iter()
            .any(|m| m.content.as_deref() == Some("Hi.")),
        "nothing replaced"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Compacting a shared agent's context is a person's call of its operation `compact` (issues 16,
/// 645): alice, who answers for her `helper`, has it run unasked - the agent has nothing to compact
/// yet, and says so -; bob, who takes part but does not answer for it, has his put to her, and it
/// runs once she approved it, in a call turn that waited for her meanwhile.
#[tokio::test]
async fn compacting_an_agents_context_is_put_to_whoever_answers_for_it() {
    let world = world(vec![Message::new(Classification::PUBLIC)]).await;
    let (session, main, helper) = helper_with(&world, vec![compaction()]).await;
    world.kernel.open_session(&World::as_user(world.bob), session.id()).await.expect("he opens it");
    let alice = main.user_actor(world.alice).unwrap();
    let bob = main.user_actor(world.bob).unwrap();
    let (mut hers, mut his) = (alice.watch(), bob.watch());

    alice.execute_command(None, "compact @helper").await.expect("hers");
    let hers_answered = call_answered(&mut hers).await;
    assert!(
        hers_answered.status.is_ok() && hers_answered.content.contains("nothing to compact"),
        "carried out for her unasked, with nothing to compact yet: {hers_answered:?}"
    );
    assert_eq!(hers_answered.decisions.len(), 1, "her invocation is her approval");

    bob.execute_command(None, "compact @helper").await.expect("his to ask for");
    let approval = approval_put(&mut hers).await;
    let stored = main.stored_agent_channel_state(helper).await.unwrap();
    let waits = stored.turns().any(|turn| turn.is_call() && !turn.pending_inquiries().is_empty());
    assert!(waits, "his call turn waits for her");
    alice
        .answer(approval, InquiryReply::Approval { approved: true })
        .await
        .expect("hers to approve");
    let his_answered = call_answered(&mut his).await;
    assert!(his_answered.status.is_ok(), "run once she approved it: {his_answered:?}");
    assert_eq!(
        his_answered.decisions.iter().map(|decision| decision.by).collect::<Vec<_>>(),
        [ActorId::User(world.alice)],
        "approved by her"
    );
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
