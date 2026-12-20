//! The session's operations an agent's model invokes (issue 645): the component
//! `session_operations` offering those its personality names as tools, the kernel carrying each
//! call out in the agent's context - asked as every call is, approved where the operation asks for
//! it, recorded as the agent's message and classified as the channel -, also where the agent acts
//! on itself.

use crate::testing::{
    asking_helper, calling, calling_once, offered_operations, operation_result, saying, Answer,
};
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::approval::ApprovalStrategy;
use caelumora_domain::inquiry::InquiryReply;
use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::user::UserId;
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::testing::{approval_put, World};
use serde_json::json;
use std::time::Duration;
use tokio::time;

/// The owner of the agent in these tests: alice.
fn alice(world: &World) -> UserId {
    world.alice
}

/// Has alice answer the approval her agent's call is put to with `approved`.
async fn alice_answers(main: &ChannelLoop, world: &World, approved: bool) {
    let alice = main.user_actor(world.alice).expect("alice takes part");
    let mut hers = alice.watch();
    asking_helper(main, world).await;
    let approval = approval_put(&mut hers).await;
    alice.answer(approval, InquiryReply::Approval { approved }).await.expect("hers to answer");
}

/// How the agent's call of `tool` ended once it acted on itself (issue 645): its result, where the
/// channel recorded one, or none where its turn was given up because it left.
async fn ended_on_itself(main: &ChannelLoop, agent: ActorId, tool: &str) -> Option<ToolCallResult> {
    let entries = main
        .history_once(|entries| {
            entries.iter().any(|e| match &e.event {
                ActorEvent::CompleteMessageGenerated(m) => {
                    m.tool_results.iter().any(|r| r.tool_name == tool)
                }
                ActorEvent::TurnGivenUp { reason: GivenUpReason::Left, .. } => {
                    e.context.sender_id == agent
                }
                _ => false,
            })
        })
        .await;
    let result = entries.iter().find_map(|e| match &e.event {
        ActorEvent::CompleteMessageGenerated(m) => {
            m.tool_results.iter().find(|r| r.tool_name == tool).cloned()
        }
        _ => None,
    });
    result
}

/// Waits until `main` no longer lists `agent`, within the time a leave waits for its actor.
async fn gone(main: &ChannelLoop, agent: ActorId) {
    time::timeout(Duration::from_secs(10), async {
        while main.channel().lists(agent) {
            time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("it is gone from the channel");
}

/// Waits until `agent` is deleted.
async fn deleted(world: &World, agent: AgentId) {
    time::timeout(Duration::from_secs(10), async {
        let agents = world.entity_store::<Agent>();
        while agents.get_deleted(&World::system(), agent).await.is_err() {
            time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("it is deleted");
}

/// An agent's model is offered the session's operations its personality names, and no other:
/// `channel_list` is carried out by the kernel and answered with what it told, classified as the
/// channel; `channel_describe`, which is not named, and `help`, which is named but a person's
/// alone, are unknown tools.
#[tokio::test]
async fn an_agent_invokes_the_sessions_operations_its_personality_names() {
    let call = |name: &str| {
        let called = calling(name, json!({}));
        Box::new(move |_: &[_]| called.clone()) as Answer
    };
    let done = saying("done");
    let answers = vec![
        call("channel_list"),
        call("channel_describe"),
        call("help"),
        Box::new(move |_: &[_]| done.clone()),
    ];
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, _) =
        offered_operations(alice, &["channel_list", "help"], answers, any).await;
    asking_helper(&main, &world).await;

    let (listed, classification) = operation_result(&main, "channel_list").await;
    assert_eq!(listed.status, ToolResultStatus::Ok, "{listed:?}");
    assert!(listed.content.contains("main"), "what the kernel told: {}", listed.content);
    assert_eq!(classification, main.channel().classification, "classified as the channel");
    for unoffered in ["channel_describe", "help"] {
        let (unknown, _) = operation_result(&main, unoffered).await;
        assert_eq!(unknown.status, ToolResultStatus::UnknownTool, "{unoffered}: {unknown:?}");
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An operation that changes the session asks whoever answers for the agent before it is carried
/// out: approved by alice, `channel_create` makes the channel, founded by the agent - the
/// participant acting -, whose owner is alice; declined, it makes none; in a channel without an
/// approver nobody can approve it, and it is denied at once.
#[tokio::test]
async fn an_agent_makes_a_channel_once_whoever_answers_for_it_approved() {
    let making = || calling_once("channel_create", json!({ "name": "side" }));
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, helper) =
        offered_operations(alice, &["channel_create"], making(), any).await;
    alice_answers(&main, &world, true).await;
    let (made, _) = operation_result(&main, "channel_create").await;
    assert_eq!(made.status, ToolResultStatus::Ok, "{made:?}");
    let side = session.channel_named("side").expect("made in the session");
    assert!(side.channel().lists(ActorId::Agent(helper)), "founded by the agent");
    assert_eq!(side.channel().security_attributes.owner_id, ActorId::User(world.alice));
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let (world, session, main, _) =
        offered_operations(alice, &["channel_create"], making(), any).await;
    alice_answers(&main, &world, false).await;
    let (declined, _) = operation_result(&main, "channel_create").await;
    assert_eq!(declined.status, ToolResultStatus::Denied, "{declined:?}");
    assert!(session.channel_named("side").is_none(), "none made");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let (world, session, main, _) =
        offered_operations(alice, &["channel_create"], making(), None).await;
    asking_helper(&main, &world).await;
    let (unapproved, _) = operation_result(&main, "channel_create").await;
    assert_eq!(unapproved.status, ToolResultStatus::Denied, "nobody to approve it");
    assert!(session.channel_named("side").is_none(), "none made");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What an operation does in the channel it is invoked in is heard there - its call stamped so -:
/// `channel_rename`, approved by alice, renames the agent's channel; declined, it keeps its name.
#[tokio::test]
async fn a_renaming_of_the_channel_by_an_agent_is_heard_there() {
    let renaming = || calling_once("channel_rename", json!({ "name": "renamed" }));
    let any = Some(ApprovalStrategy::Any);
    let (world, session, main, _) =
        offered_operations(alice, &["channel_rename"], renaming(), any).await;
    alice_answers(&main, &world, true).await;
    let (renamed, _) = operation_result(&main, "channel_rename").await;
    assert_eq!(renamed.status, ToolResultStatus::Ok, "{renamed:?}");
    assert!(renamed.heard, "a public act: {renamed:?}");
    assert_eq!(main.channel().name.as_str(), "renamed");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let (world, session, main, _) =
        offered_operations(alice, &["channel_rename"], renaming(), any).await;
    alice_answers(&main, &world, false).await;
    let (declined, _) = operation_result(&main, "channel_rename").await;
    assert_eq!(declined.status, ToolResultStatus::Denied, "{declined:?}");
    assert_eq!(main.channel().name.as_str(), "main", "unchanged");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// An agent acts on itself by the session's operations, each approved by alice, from inside its
/// own call (D9 of issue 645), and its call ends, recorded, never hanging: it leaves its channel
/// (`channel_leave`) or is taken out of it (`participant_remove` naming itself) - gone from the
/// channel within the time a leave waits for its actor, its call interrupted as the turn ended
/// with its leave -, or is deleted (`agent_delete` naming itself) - its call answered, the agent
/// deleted, resting in the channel (issue 314).
#[tokio::test]
async fn an_agent_acting_on_itself_ends_its_call_and_leaves() {
    let acts = [
        ("channel_leave", json!({}), ToolResultStatus::Interrupted),
        ("participant_remove", json!({ "participant": "helper" }), ToolResultStatus::Interrupted),
        ("agent_delete", json!({ "agent": "helper" }), ToolResultStatus::Ok),
    ];
    for (tool, arguments, status) in acts {
        let any = Some(ApprovalStrategy::Any);
        let answers = calling_once(tool, arguments);
        let (world, session, main, helper) = offered_operations(alice, &[tool], answers, any).await;
        let agent = ActorId::Agent(helper);
        alice_answers(&main, &world, true).await;
        match tool {
            // A deleted agent rests in its channels (issue 314): deleted, no longer listed among
            // the agents taking part.
            "agent_delete" => deleted(&world, helper).await,
            _ => gone(&main, agent).await,
        }
        let ended = ended_on_itself(&main, agent, tool).await.expect("its result recorded");
        assert_eq!(ended.status, status, "{tool}: {ended:?}");
        world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
    }
}
