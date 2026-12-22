//! The user commands in a running channel - `/help`, `/agent wakeup`, `/agent cancel`,
//! `/participant nudge`, `/participant add`, `/agent create`, `/agent usage` - and the nudges they
//! ask for. The commands
//! an agent carries out itself are the agents' (`agent_commands`).

use super::*;
use crate::error::is_forbidden;
use crate::testing::{attributes, shown, World};
use caelumora_api::command::CommandError;
use caelumora_api::session_operations::{
    InvokedIn, SessionOperationsReader, SessionOperationsWriter, TurnCall,
};
use caelumora_domain::actor::Rejection;
use caelumora_domain::agent::{AgentChannelState, AgentId, Personality};
use caelumora_domain::command::CommandVisibility;
use caelumora_domain::message::TokenUsage;
use caelumora_domain::query::Query;
use caelumora_domain::scope::Scope;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::value::text::{Briefing, Summary};
use caelumora_security::{Verb, CANCEL, WAKE};
use serde_json::json;
use std::time::Duration;
use tokio::sync::broadcast::Receiver;
use tokio::time;

#[tokio::test]
async fn help_answers_the_issuer_alone_and_lists_what_they_may_see() {
    let alice = make_user("alice");
    // `/agent wakeup` is hidden from everybody.
    let policy = Policy(|action| {
        !matches!(
            action,
            ActionType::ShowCommand { command, .. } if command.name.as_str() == "agent wakeup"
        )
    });
    let channel = channel_with(&[&alice], Arc::new(policy)).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let mut events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });

    let reply = actor.execute_command(None, "help").await.expect("/help runs");
    assert_eq!(reply.visibility, CommandVisibility::Private, "/help answers the issuer alone");
    let text = reply.output.expect("/help answers here");
    assert!(text.contains("/help"), "{text}");
    assert!(!text.contains("wakeup"), "a hidden command is not listed: {text}");
    let names: Vec<String> =
        actor.visible_commands().await.into_iter().map(|c| c.name.to_string()).collect();
    let participant =
        ["participant add", "participant list", "participant nudge", "participant remove"];
    let agent = ["agent cancel", "agent create", "agent delete", "agent list", "agent usage"];
    assert_eq!(names, [&agent[..], &["help"], &participant].concat());

    // A hidden command is answered as one that does not exist, by its name and its short form.
    let hidden_and_missing = [
        ("agent wakeup", "agent wakeupx"),
        ("wakeup", "wakeupx"),
        ("help agent wakeup", "help agent wakeupx"),
        ("help wakeup", "help wakeupx"),
    ];
    for (hidden, missing) in hidden_and_missing {
        let hidden_error = actor.execute_command(None, hidden).await.expect_err(hidden);
        let missing_error = actor.execute_command(None, missing).await.expect_err(missing);
        let as_missing = missing_error.to_string().replace("wakeupx", "wakeup");
        assert!(matches!(as_command_error(&hidden_error), CommandError::Unknown(_)), "{hidden}");
        assert_eq!(hidden_error.to_string(), as_missing, "/{hidden} as /{missing}");
    }
    // A group is listed by `/help` as far as it may be seen (issue 560).
    let reply = actor.execute_command(None, "help agent").await.expect("/help agent runs");
    let text = reply.output.expect("/help answers here");
    assert!(text.contains("Commands of `/agent`") && text.contains("/agent create"), "{text}");
    assert!(!text.contains("wakeup") && !text.contains("/help"), "{text}");
    // What `/help` does not know is the topic, not `/help` (issue 645).
    let error = actor.execute_command(None, "help nonsense").await.expect_err("no such group");
    let unknown = as_command_error(&error);
    assert!(matches!(unknown, CommandError::Unknown(name) if name == "nonsense"), "{error}");

    // A group of which nothing may be seen is unknown as well.
    let hide_agents = Policy(|action| {
        !matches!(
            action,
            ActionType::ShowCommand { command, .. } if command.name.as_str().starts_with("agent ")
        )
    });
    // Given arguments it takes none of, a hidden command is unknown still (issue 574).
    let hidden = channel_with(&[&alice], Arc::new(hide_agents)).await;
    let hiding = hidden.user_actor(alice.id).unwrap();
    for (hidden, missing) in [("help agent", "help agentx"), ("agent list all", "agentx list all")]
    {
        let hidden_error = hiding.execute_command(None, hidden).await.expect_err(hidden);
        let missing_error = hiding.execute_command(None, missing).await.expect_err(missing);
        let as_missing = missing_error.to_string().replace("agentx", "agent");
        assert!(matches!(as_command_error(&hidden_error), CommandError::Unknown(_)), "{hidden}");
        assert_eq!(hidden_error.to_string(), as_missing, "/{hidden} as /{missing}");
    }

    let quiet = time::timeout(Duration::from_millis(200), events.recv()).await;
    assert!(quiet.is_err(), "a private answer is not sent into the channel: {quiet:?}");
    assert!(channel.history().await.is_empty(), "commands never enter the history");
    running.abort();
}

/// A line is the session's as its issuer sees it - begun by one of the commands they may see, or
/// by one of their groups -, and one begun by a command they may not see is not, so that it is
/// answered as one no command begins (issue 645).
#[tokio::test]
async fn a_line_is_the_sessions_where_it_begins_with_a_command_or_a_group_its_issuer_sees() {
    let alice = make_user("alice");
    let seeing = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
    let actor = seeing.user_actor(alice.id).unwrap();
    let operations = actor.operations(&seeing);
    for line in ["agent wakeup @hermes", "agent wakup @hermes", "agent", "help me"] {
        assert!(operations.begins(line).await, "{line}");
    }
    for line in ["mark @hermes", "agents @hermes"] {
        assert!(!operations.begins(line).await, "{line}");
    }
    let hide_agents = Policy(|action| {
        !matches!(
            action,
            ActionType::ShowCommand { command, .. } if command.name.as_str().starts_with("agent ")
        )
    });
    let hidden = channel_with(&[&alice], Arc::new(hide_agents)).await;
    let actor = hidden.user_actor(alice.id).unwrap();
    let operations = actor.operations(&hidden);
    assert!(operations.begins("help me").await);
    for line in ["agent wakeup @hermes", "agent anything @hermes", "xyzzy @hermes"] {
        assert!(!operations.begins(line).await, "{line}: as a line no command begins");
    }
}

/// Issue 645: an operation of the session is invoked by its name alone, as its issuer may - one
/// they may not see is unknown, as is one named by an alias; one they may see but not run is
/// refused -, and a line begun by one they may not see is begun by none they reach.
#[tokio::test]
async fn an_operation_is_invoked_by_its_name_as_its_issuer_may() {
    let alice = make_user("alice");
    // `/agent wakeup` is hidden from everybody, `/agent list` shown but run by nobody.
    let policy = Policy(|action| match action {
        ActionType::ShowCommand { command, .. } => command.name.as_str() != "agent wakeup",
        ActionType::ExecuteCommand { command, .. } => command.name.as_str() != "agent list",
        _ => true,
    });
    let channel = channel_with(&[&alice], Arc::new(policy)).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let operations = actor.operations(&channel);
    let thread = ThreadId::line(channel.id());
    let nothing = json!({});
    let line = InvokedIn { thread, turn_call: None };
    let invoked = async |name| operations.invoke(&OperationName::fixed(name), &nothing, line).await;

    let names: Vec<String> =
        operations.operations().await.into_iter().map(|o| o.name.to_string()).collect();
    assert!(names.contains(&"help".to_string()), "{names:?}");
    assert!(!names.contains(&"agent wakeup".to_string()), "not what they may not see");
    let helped = invoked("help").await.expect("hers to invoke");
    assert_eq!(helped.visibility, CommandVisibility::Private);
    for unknown in ["agent wakeup", "add", "agent wakeupx"] {
        let error = invoked(unknown).await.expect_err(unknown);
        assert!(matches!(&error, CommandError::Unknown(name) if name == unknown), "{error}");
    }
    let refused = invoked("agent list").await.expect_err("shown, not run");
    assert!(matches!(refused, CommandError::Forbidden { .. }), "{refused}");
    // Issue 690: a person's line never passes for a model's call.
    let call = TurnCall { message: MessageId::new(), turn: TurnId::new() };
    let as_a_call = InvokedIn { thread, turn_call: Some(call) };
    let help = OperationName::fixed("help");
    let mixed = operations.invoke(&help, &nothing, as_a_call).await.expect_err("not a call");
    assert!(matches!(mixed, CommandError::Failed { .. }), "{mixed}");
    // A person's line has its arguments read before the operation it begins is invoked: of one
    // shown but not run, arguments it does not read are refused before the run is.
    let unread = actor.execute_command(None, "agent list everyone").await.expect_err("none taken");
    let unread = as_command_error(&unread);
    assert!(matches!(unread, CommandError::InvalidArguments { .. }), "{unread}");
    let refused = actor.execute_command(None, "agent list").await.expect_err("shown, not run");
    let refused = as_command_error(&refused);
    assert!(matches!(refused, CommandError::Forbidden { .. }), "{refused}");

    assert!(operations.begun_by("agent wakeup @hermes").await.is_none(), "as if none began it");
    let begun =
        operations.begun_by("add Bob Smith").await.map(|(c, rest)| (c.name.to_string(), rest));
    assert_eq!(begun, Some(("participant add".to_string(), "Bob Smith")), "by its short form");
}

/// An agent reaches the session's operations through the reader and the writer the kernel binds to
/// its work (issue 645): those its model may invoke and it may see - none for persons alone -,
/// carried out as the agent acting for its owner and reading from its place - a channel its place
/// reads nothing of is none it can describe, though its owner could -, and only in a thread it
/// takes part in.
#[tokio::test]
async fn an_agent_reaches_the_sessions_operations_through_its_work() {
    use crate::kernel::AgentRuntime;
    use crate::session::command::workspace::SHELL_KIND;
    use crate::session::ChannelSpec;
    use crate::testing::{participant_runtime_in, quiet};
    use caelumora_api::runtime::ActorRuntime;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::component::ComponentDescriptor;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::work::Work;
    use serde_json::Value;

    // An agent that runs, so that it takes part; `/workspace run` among the commands.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let shell = |config: &mut AppConfig| {
        config.commands.component_nodes.push(ComponentDescriptor::new("shell", SHELL_KIND));
    };
    let world = World::configured(Vec::new(), vec![Arc::new(answering)], |_| Ok(()), shell).await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let helper = world.agent("helper", world.alice, &plain).await;
    let session = world.shared_session(&[helper], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let hers = World::as_user(world.alice);
    // The agent's channel made public, so that it reads nothing of an internal one.
    main.reclassify_by_procedure(&hers, Classification::PUBLIC).await.expect("hers to lower");
    let secret = ChannelSpec {
        participants: vec![ActorId::User(world.alice)],
        components: quiet(),
        classification: Classification::general(Confidentiality::Internal),
        ..ChannelSpec::new("secret")
    };
    session.create_channel(&hers, secret).await.expect("hers to make");
    let runtime = AgentRuntime::in_test(participant_runtime_in(&main, ActorId::Agent(helper)));
    let event_context =
        EventContext { initiator_id: ActorId::User(world.alice), ..EventContext::default() };
    let work = Work { event_context, classification: Classification::PUBLIC, ..Work::default() };
    let work = runtime.work(&work);
    let reader = work.reader::<dyn SessionOperationsReader>().await.expect("bound to its work");
    let writer = work.writer::<dyn SessionOperationsWriter>().await.expect("bound to its work");
    let line = ThreadId::line(main.id());
    let invoked = async |name, arguments: Value, thread| {
        let call = TurnCall { message: MessageId::new(), turn: TurnId::new() };
        let invoked = InvokedIn { thread, turn_call: Some(call) };
        writer.invoke(&OperationName::fixed(name), &arguments, invoked).await
    };

    let names: Vec<String> =
        reader.operations().await.into_iter().map(|o| o.name.to_string()).collect();
    assert!(names.contains(&"channel list".to_string()), "{names:?}");
    let persons = ["help", "agent wakeup", "agent cancel", "participant nudge", "workspace run"];
    for person in persons {
        assert!(!names.contains(&person.to_string()), "a person's alone, {person}: {names:?}");
    }
    let listed = invoked("channel list", json!({}), line).await.expect("its to invoke");
    assert!(listed.text.contains("main") && !listed.text.contains("secret"), "{}", listed.text);
    let described = invoked("channel describe", json!({ "channel": "main" }), line).await;
    assert!(described.is_ok(), "its own channel: {described:?}");
    let refused = invoked("channel describe", json!({ "channel": "secret" }), line).await;
    assert!(refused.is_err(), "nothing of it read from its place: {refused:?}");
    for unknown in ["help", "workspace run", "channel lists"] {
        let error = invoked(unknown, json!({}), line).await.expect_err(unknown);
        assert!(matches!(&error, CommandError::Unknown(name) if name == unknown), "{error}");
    }
    let elsewhere = invoked("channel list", json!({}), ThreadId::new()).await;
    assert!(
        matches!(&elsewhere, Err(CommandError::Unknown(_))),
        "not in a thread it takes no part in: {elsewhere:?}"
    );
    // Issue 690: a model's call is told with the message that carries it.
    let list = OperationName::fixed("channel list");
    let uncalled =
        writer.invoke(&list, &json!({}), InvokedIn { thread: line, turn_call: None }).await;
    assert!(
        matches!(&uncalled, Err(CommandError::Failed { .. })),
        "not without its call: {uncalled:?}"
    );
    world.kernel.stop_session(&hers, session.id()).await.unwrap();
}

/// A command of the channel is issued by its name or its short form, and `/help` tells both,
/// describes it by either, and lists a group (issue 560).
#[tokio::test]
async fn a_command_is_issued_and_described_by_its_name_or_its_short_form() {
    let alice = make_user("alice");
    let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
    let actor = channel.user_actor(alice.id).unwrap();

    let reply = actor.execute_command(None, "agent   wakeup").await.expect("by its name");
    let answer = (reply.command.as_str(), reply.output.as_deref());
    assert_eq!(answer, ("agent wakeup", Some("No agent was asleep.")));
    let error = actor.execute_command(None, "participant nudge").await.expect_err("nobody named");
    assert!(
        matches!(
            as_command_error(&error),
            CommandError::InvalidArguments { command, reason }
                if command == "participant nudge" && reason == "it takes <participant>"
        ),
        "refused by what it takes (issue 583): {error}"
    );

    let help = |line: &'static str| {
        let actor = Arc::clone(&actor);
        async move { actor.execute_command(None, line).await.expect("/help runs").output.unwrap() }
    };
    let all = help("help").await;
    assert!(all.contains("- `/agent wakeup [agent]` (also `/wakeup`) — Wakes"), "{all}");
    assert!(all.contains("- `/participant add <name>` (also `/add`) — Brings"), "{all}");
    assert!(all.contains("- `/agent create <personality> [as <name>]` — Makes"), "{all}");
    let by_short = help("help add").await;
    assert!(by_short.starts_with("`/participant add <name>` (also `/add`) — Brings"), "{by_short}");
    assert_eq!(help("help participant add").await, by_short, "by its name as by its short form");
    let group = help("help participant").await;
    assert!(group.contains("/participant add") && group.contains("/participant nudge"), "{group}");
    assert!(!group.contains("/agent") && !group.contains("`/help"), "{group}");
}

#[tokio::test]
async fn wakeup_is_announced_to_the_channel_in_the_issuers_name() {
    let alice = make_user("alice");
    let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let mut events = channel.observe();
    let mut following = actor.watch();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });

    // By its short form (issue 560): what is announced is its name.
    let reply = actor.execute_command(None, "wakeup").await.expect("/wakeup runs");
    assert_eq!(reply.command, "agent wakeup");
    let shown = time::timeout(Duration::from_secs(2), following.recv())
        .await
        .expect("shown")
        .map(|e| e.event);
    assert!(
        matches!(shown, Ok(ActorEvent::CommandExecuted { .. })),
        "the issuer sees it from its own actor (issue 220)"
    );
    assert_eq!(reply.visibility, CommandVisibility::Channel, "the answer goes to the channel");
    assert_eq!(
        reply.output.as_deref(),
        Some("No agent was asleep."),
        "and back to the issuer, whom the channel does not route it to"
    );

    let envelope = time::timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("the announcement arrives")
        .unwrap();
    assert_eq!(envelope.context.sender_id, ActorId::User(alice.id));
    match envelope.event {
        ActorEvent::CommandExecuted { command, output, .. } => {
            assert_eq!(command, "agent wakeup");
            assert_eq!(output, "No agent was asleep.");
        }
        other => panic!("expected CommandExecuted, got {:?}", other.kind()),
    }
    assert!(channel.history().await.is_empty(), "commands never enter the history");
    running.abort();
}

#[tokio::test]
async fn wakeup_reports_refusals_and_unknown_agents() {
    let alice = make_user("alice");
    let refuse_waking = Policy(|action| {
        !matches!(
            action,
            ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == WAKE
        )
    });
    let channel = channel_with(&[&alice], Arc::new(refuse_waking)).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let error = actor.execute_command(None, "wakeup").await.expect_err("waking is refused");
    assert!(matches!(as_command_error(&error), CommandError::Forbidden { .. }), "{error}");
    assert!(is_forbidden(&error), "{error}");

    let refuse_running = Policy(|action| {
        !matches!(
            action,
            ActionType::ExecuteCommand { command, .. } if command.name.as_str() == "agent wakeup"
        )
    });
    let channel = channel_with(&[&alice], Arc::new(refuse_running)).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let error = actor.execute_command(None, "wakeup").await.expect_err("running it is refused");
    assert!(
        matches!(as_command_error(&error), CommandError::Forbidden { .. }),
        "visible but not runnable: {error}"
    );

    let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let error = actor.execute_command(None, "wakeup @nobody").await.expect_err("no such agent");
    assert!(matches!(as_command_error(&error), CommandError::InvalidArguments { .. }), "{error}");
    let error = actor.execute_command(None, "").await.expect_err("empty");
    assert!(matches!(as_command_error(&error), CommandError::Empty), "{error}");
    let error = actor.execute_command(None, "nonsense").await.expect_err("unknown");
    assert!(matches!(as_command_error(&error), CommandError::Unknown(_)), "{error}");
}

/// A line that names an agent carrying out no operation its issuer may invoke is refused as that
/// agent's only where it could be one of its operations (issue 645): a line of the session's, as
/// its issuer sees it, is unknown; one begun by a command they may not see is answered as one no
/// command begins, so that a hidden command is not found by trying names; and a handle naming
/// several agents, or none after the operation, names none.
#[tokio::test]
async fn a_line_is_refused_as_an_agents_only_where_it_could_be_one_of_its_operations() {
    let hide_agents = Policy(|action| {
        !matches!(
            action,
            ActionType::ShowCommand { command, .. } if command.name.as_str().starts_with("agent ")
        )
    });
    let names = ["Sassy", "Dr. Who", "Dr-Who"];
    let (channel, alice, _) = channel_with_sleepers_under(&names, Arc::new(hide_agents)).await;
    let actor = channel.user_actor(alice).unwrap();
    let mut refusals = Vec::new();
    let lines =
        ["agent wakeup @sassy", "wakeup @sassy", "agentx wakeup @sassy", "mark once @sassy"];
    for line in lines {
        let error = actor.execute_command(None, line).await.expect_err(line);
        match as_command_error(&error) {
            CommandError::InvalidArguments { reason, .. } => refusals.push(reason.clone()),
            other => panic!("{line}: refused as the agent's, not {other:?}"),
        }
    }
    let reason = "@sassy carries out no operation you may invoke here";
    assert_eq!(refusals, [reason; 4], "a hidden command is answered as a missing one");
    for line in ["participant lsit @sassy", "mark @dr-who", "@sassy mark", "Mark @sassy"] {
        let error = actor.execute_command(None, line).await.expect_err(line);
        assert!(matches!(as_command_error(&error), CommandError::Unknown(_)), "{line}: {error}");
    }
}

#[tokio::test]
async fn wakeup_wakes_the_agent_named_and_refuses_an_ambiguous_name() {
    let (channel, alice, sleepers) = channel_with_sleepers(&["Sassy", "Dr. Who", "Dr-Who"]).await;
    let actor = channel.user_actor(alice).unwrap();

    let reply =
        actor.execute_command(None, "wakeup @Sassy").await.expect("found regardless of case");
    assert_eq!(reply.output.as_deref(), Some("Woke Sassy."));
    assert!(sleepers[0].woken() && !sleepers[1].woken(), "it alone");
    let reply =
        actor.execute_command(None, "wakeup Dr. Who").await.expect("by its name, spaces and all");
    assert_eq!(reply.output.as_deref(), Some("Woke Dr. Who."));

    let error = actor.execute_command(None, "wakeup @dr-who").await.expect_err("ambiguous");
    assert!(
        matches!(
            as_command_error(&error),
            CommandError::InvalidArguments { reason, .. } if reason.contains("Dr-Who and Dr. Who")
        ),
        "{error}"
    );
    assert!(!sleepers[2].woken(), "nobody is picked");
}

/// Issue 611: `/agent cancel` with an agent ends its turn and leaves it in the channel, which is
/// not kept quiet; everybody is told, by the command's name, and whether it had a turn.
#[tokio::test]
async fn cancel_ends_the_turn_of_the_agent_named_and_leaves_it_in_the_channel() {
    let Stuck { channel, context, agent, helper, running, .. } = stuck_in_a_turn().await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();

    let reply = actor.execute_command(None, "cancel @helper").await.expect("/cancel runs");
    assert_eq!(reply.command, "agent cancel", "by its short form");
    assert_eq!(
        (reply.output.as_deref(), reply.visibility),
        (Some("Ended the turn of helper."), CommandVisibility::Channel),
        "told to everybody"
    );
    settled(&helper, ActorState::Idle).await;
    assert_eq!(channel.turn_of(ActorId::Agent(agent)), None, "its turn is ended");
    assert!(channel.actor(ActorId::Agent(agent)).is_some(), "and it is still in the channel");
    assert!(!channel.is_quiet(ThreadId::line(channel.id())), "the others are still asked");

    let reply = actor.execute_command(None, "cancel @helper").await.expect("/cancel runs");
    assert_eq!(reply.output.as_deref(), Some("helper had no turn."), "nothing left to end");
    running.abort();
}

/// Issue 611: `/agent cancel` issued in a thread ends the turns of that thread and keeps it quiet;
/// issued in the line, those of the whole channel. It names whose turns it ended.
#[tokio::test]
async fn cancel_ends_the_turns_of_the_thread_it_is_issued_in_or_of_the_channel() {
    let Stuck { channel, context, helper, running, .. } = stuck_in_a_turn().await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let line = ThreadId::line(channel.id());
    let thread = aside(&channel, &context).await;

    let reply = actor.execute_command(Some(thread), "agent cancel").await.expect("it runs");
    assert_eq!(
        reply.output.as_deref(),
        Some("No agent had a turn; this thread is quiet until someone speaks.")
    );
    assert!(channel.is_quiet(thread) && !channel.is_quiet(line), "the thread alone");
    assert!(channel.turn_of(helper.id()).is_some(), "the turn in the line goes on");

    let reply = actor.execute_command(None, "agent cancel").await.expect("it runs");
    assert_eq!(
        reply.output.as_deref(),
        Some("Ended the turn of helper; this channel is quiet until someone speaks.")
    );
    settled(&helper, ActorState::Idle).await;
    assert_eq!(channel.turn_of(helper.id()), None, "its turn is ended");
    assert!(channel.is_quiet(line), "the channel is quiet");
    running.abort();
}

/// Issue 611: `/agent cancel`, `/cancel` for short, asks for `CancelChannel`, as cancelling does
/// over REST, and names nobody it does not find.
#[tokio::test]
async fn cancel_reports_refusals_and_unknown_agents() {
    let alice = make_user("alice");
    let refuse_cancelling = Policy(|action| {
        !matches!(
            action,
            ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == CANCEL
        )
    });
    let channel = channel_with(&[&alice], Arc::new(refuse_cancelling)).await;
    let actor = channel.user_actor(alice.id).unwrap();
    for line in ["cancel", "cancel @alice"] {
        let error = actor.execute_command(None, line).await.expect_err("cancelling is refused");
        assert!(matches!(as_command_error(&error), CommandError::Forbidden { .. }), "{error}");
    }
    assert!(!channel.is_quiet(ThreadId::line(channel.id())), "nothing was cancelled");

    let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
    let actor = channel.user_actor(alice.id).unwrap();
    let error = actor.execute_command(None, "cancel @nobody").await.expect_err("no such agent");
    assert!(matches!(as_command_error(&error), CommandError::InvalidArguments { .. }), "{error}");
}

/// The next end of a turn of `agent` on `events`, with its envelope.
async fn turn_finished(events: &mut Receiver<Envelope>, agent: AgentId) -> Envelope {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id == ActorId::Agent(agent)
                && matches!(envelope.event, ActorEvent::TurnFinished { .. })
            {
                break envelope;
            }
        }
    })
    .await
    .expect("the agent answers")
}

#[tokio::test]
async fn a_nudged_agent_responds_in_the_name_of_who_nudged_it_and_the_history_keeps_nothing_of_the_nudge(
) {
    let Stuck { channel, context, agent, helper, mut events, running } =
        start(scripted_channel(Script::Answers("Again.".to_string())).await).await;
    let alice = alice_of(&context);
    answered(&mut events, agent).await;
    settled(&helper, ActorState::Idle).await;
    let mut following = channel.user_actor(alice).unwrap().watch();

    let actor = channel.user_actor(alice).unwrap();
    let reply = actor.execute_command(None, "nudge @helper").await.expect("/nudge runs");
    assert_eq!(
        (reply.output.as_deref(), reply.visibility),
        (Some("Asked helper to respond."), CommandVisibility::Private),
        "told to the issuer alone"
    );

    let finished = turn_finished(&mut events, agent).await;
    let ActorEvent::TurnFinished { messages, .. } = &finished.event else { unreachable!() };
    assert_eq!(
        messages.iter().map(|m| m.content.as_deref()).collect::<Vec<_>>(),
        [Some("Again.")],
        "it responds without being told anything new"
    );
    assert_eq!(
        (finished.context.sender_id, finished.context.initiator_id),
        (ActorId::Agent(agent), ActorId::User(alice)),
        "by the agent, on her word"
    );
    let said: Vec<_> = channel.history().await.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(said, ["hello", "Again.", "Again."], "the nudge leaves nothing in the history");
    while let Ok(Some(envelope)) = following.try_recv() {
        assert!(
            !matches!(
                envelope.event,
                ActorEvent::NudgeRequested { .. } | ActorEvent::ResponseRequested { .. }
            ),
            "nor is it shown: {}",
            envelope.event.kind()
        );
    }
    running.abort();
}

/// Issue 602: what a user says, nudges or issues happens in the thread they name: a message is
/// said there, and a nudge reaches whom it asks where it names - routed by that thread's moderator,
/// which asks whom it names there - and is rejected where they take no part.
#[tokio::test]
async fn a_user_says_and_nudges_in_the_thread_they_name() {
    let Stuck { channel, context, agent, helper, mut events, running } =
        start(scripted_channel(Script::Answers("Here.".to_string())).await).await;
    let (alice, helper_id) = (alice_of(&context), ActorId::Agent(agent));
    answered(&mut events, agent).await;
    settled(&helper, ActorState::Idle).await;
    let thread = aside(&channel, &context).await;
    let elsewhere = aside(&channel, &context).await;
    channel.take_into_thread_by_procedure(&context, thread, helper_id).await.expect("taken in");
    let actor = channel.user_actor(alice).unwrap();

    actor.send_message(Some(thread), Some("aside".to_string()), None, Vec::new()).await.unwrap();
    let said = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("open");
            if matches!(
                &envelope.event,
                ActorEvent::CompleteMessageGenerated(m) if m.content.as_deref() == Some("aside")
            ) {
                break envelope;
            }
        }
    })
    .await
    .expect("said");
    assert_eq!(said.context.thread_id, thread, "said in the thread she names");
    let ActorEvent::CompleteMessageGenerated(message) = &said.event else { unreachable!() };
    let said_in = channel.said_in(message.id).await.map(|(_, thread)| thread);
    assert_eq!(said_in, Some(thread), "where it is asked for again");

    // The channel's policy asks the helper to answer what is said in its thread too: the nudge's
    // request is the one after the aside's.
    let asked_there = |e: &&Envelope| {
        matches!(e.event, ActorEvent::ResponseRequested { .. }) && e.context.thread_id == thread
    };
    let helper = &helper;
    let asked = |times| async move {
        while scripted(helper).heard().iter().filter(asked_there).count() < times {
            time::sleep(Duration::from_millis(10)).await;
        }
    };
    let timeout = Duration::from_secs(5);
    time::timeout(timeout, asked(1)).await.expect("the helper is asked what is said there");
    actor.request_response(helper_id, Some(thread)).await.expect("on its way");
    time::timeout(timeout, asked(2))
        .await
        .expect("the helper is asked in the thread it takes part in");

    let mut hers = actor.watch();
    actor.request_response(helper_id, Some(elsewhere)).await.expect("on its way");
    let ActorEvent::EventRejected { rejected, reason, .. } =
        shown(&mut hers, "EventRejected").await
    else {
        unreachable!()
    };
    assert_eq!((rejected.as_str(), reason), ("NudgeRequested", Rejection::Invalid), "not there");

    // A `/nudge` asks in the thread it is issued in, of whom takes part there.
    let reply = actor.execute_command(Some(thread), "nudge @helper").await.expect("asked");
    assert_eq!(reply.output.as_deref(), Some("Asked helper to respond."));
    let error =
        actor.execute_command(Some(elsewhere), "nudge @helper").await.expect_err("not there");
    assert!(matches!(as_command_error(&error), CommandError::InvalidArguments { .. }), "{error}");
    running.abort();
}

/// Issue 690: a person's command is said in its thread, as a message is: it runs only where they
/// may say something. In a thread closed, or one the channel does not have, it fails as a message
/// there does (`ChannelError::ThreadNotOpen`), and in a closed circle they are outside of
/// (`ClosedCircle`), before it is looked for - not with what the command itself would answer, a
/// nudge of one who takes no part there (`InvalidArguments`).
#[tokio::test]
async fn a_persons_command_runs_only_where_they_may_say_something() {
    use caelumora_domain::channel::Circle;
    let Stuck { channel, context, agent, helper, mut events, running } =
        start(scripted_channel(Script::Answers("Here.".to_string())).await).await;
    answered(&mut events, agent).await;
    settled(&helper, ActorState::Idle).await;
    let closed = aside(&channel, &context).await;
    assert!(channel.close_thread_by_procedure(&context, closed).await.expect("closed"));
    let origin = ThreadOrigin { thread: ThreadId::line(channel.id()), message: MessageId::new() };
    let circle = ThreadSpec { circle: Circle::Closed, ..ThreadSpec::new(origin) };
    let circle = channel.open_thread_by_procedure(&context, circle).await.expect("opened");
    let actor = channel.user_actor(alice_of(&context)).unwrap();

    let not_open: fn(Option<&ChannelError>) -> bool =
        |refused| matches!(refused, Some(ChannelError::ThreadNotOpen { .. }));
    let outside: fn(Option<&ChannelError>) -> bool =
        |refused| matches!(refused, Some(ChannelError::ClosedCircle { .. }));
    for (thread, refused_so) in [(closed, not_open), (ThreadId::new(), not_open), (circle, outside)]
    {
        for line in ["help", "nudge @helper"] {
            let refused = actor.execute_command(Some(thread), line).await.expect_err("not said");
            let refused = refused.downcast_ref::<ChannelError>();
            assert!(refused_so(refused), "/{line}: {refused:?}");
        }
    }
    running.abort();
}

/// Issue 602: a nudge ends the quiet of the thread it names alone, not of every thread of whom it
/// asks; and a request to answer a turn again is made in the thread the turn runs in.
#[tokio::test]
async fn a_nudge_ends_the_quiet_of_its_thread_and_a_turn_is_asked_again_where_it_runs() {
    let Stuck { channel, context, agent, running, .. } = stuck_in_a_turn().await;
    let (alice, helper_id) = (alice_of(&context), ActorId::Agent(agent));
    let line = ThreadId::line(channel.id());
    let thread = aside(&channel, &context).await;
    channel.take_into_thread_by_procedure(&context, thread, helper_id).await.expect("taken in");
    channel.cancel_actors_held(None);
    let quiet = |thread| channel.thread(thread).is_some_and(|held| held.is_quiet());
    assert!(quiet(line) && quiet(thread), "both quiet after the cancel");

    let actor = channel.user_actor(alice).unwrap();
    actor.request_response(helper_id, Some(thread)).await.expect("on its way");
    time::timeout(Duration::from_secs(5), async {
        while quiet(thread) {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the thread named is quiet no longer");
    assert!(quiet(line), "the line stays quiet");
    running.abort();

    let Stuck { channel, context, agent, mut events, running, .. } = stuck_in_a_turn().await;
    let (alice, helper_id) = (alice_of(&context), ActorId::Agent(agent));
    let turn = channel.turn_of(helper_id).expect("a turn under way");
    let line = ThreadId::line(channel.id());
    channel.user_actor(alice).unwrap().request_retry_of_turn(helper_id, turn).await.unwrap();
    let asked = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("open");
            if matches!(envelope.event, ActorEvent::RetryRequested { .. }) {
                break envelope;
            }
        }
    })
    .await
    .expect("asked again");
    assert_eq!(asked.context.thread_id, line, "where its turn runs");
    running.abort();
}

/// Issue 595: `/agent wakeup` issued in a thread ends the quiet of that thread alone; issued in the
/// line, of the whole channel.
#[tokio::test]
async fn wakeup_ends_the_quiet_of_the_thread_it_is_issued_in_or_of_the_channel() {
    let alice = make_user("alice");
    let channel = channel_with(&[&alice], Arc::new(AllowAllPolicy::new())).await;
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });
    let context = SecurityContext::new(ActorId::User(alice.id));
    let line = ThreadId::line(channel.id());
    let thread = aside(&channel, &context).await;
    channel.cancel(&context, None).await.expect("permitted");
    assert!(channel.is_quiet(line) && channel.is_quiet(thread), "both quiet after the cancel");

    let actor = channel.user_actor(alice.id).unwrap();
    actor.execute_command(Some(thread), "wakeup").await.expect("/wakeup runs in the thread");
    assert!(!channel.is_quiet(thread), "the thread it is issued in is quiet no longer");
    assert!(channel.is_quiet(line), "the line stays quiet");
    actor.execute_command(None, "wakeup").await.expect("/wakeup runs in the line");
    assert!(!channel.is_quiet(line), "issued in the line, the whole channel is quiet no longer");
    running.abort();
}

#[tokio::test]
async fn a_nudge_wakes_the_agent_it_names_and_ends_a_quiet_channel() {
    let Stuck { channel, context, agent, helper, mut events, running } =
        start(scripted_channel(Script::Answers("Awake.".to_string())).await).await;
    answered(&mut events, agent).await;
    settled(&helper, ActorState::Idle).await;
    channel.cancel(&context, None).await.expect("permitted");

    let actor = channel.user_actor(alice_of(&context)).unwrap();
    actor.execute_command(None, "nudge helper").await.expect("/nudge runs");

    let finished = turn_finished(&mut events, agent).await;
    let ActorEvent::TurnFinished { messages, .. } = &finished.event else { unreachable!() };
    assert_eq!(
        messages.iter().map(|m| m.content.as_deref()).collect::<Vec<_>>(),
        [Some("Awake.")],
        "asked, though the channel was quiet"
    );
    assert!(scripted(&helper).woken(), "and woken");
    assert!(!channel.is_quiet(ThreadId::line(channel.id())), "its thread is quiet no longer");
    running.abort();
}

/// Whether an agent asked to respond is answering already is the agent's to tell, not the
/// issuer's (issue 567): an agent in a turn is asked as any.
#[tokio::test]
async fn an_agent_in_a_turn_is_asked_as_any() {
    let Stuck { channel, context, running, .. } = stuck_in_a_turn().await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();

    let reply = actor.execute_command(None, "nudge @helper").await.expect("answered, not failed");
    assert_eq!(reply.output.as_deref(), Some("Asked helper to respond."));
    running.abort();
}

/// Whether a turn can be answered again the channel decides as it admits the request (issue
/// 567): one that is neither the agent's turn under way nor its last given up is rejected, and the
/// user told - their actor asks nothing of the agent.
#[tokio::test]
async fn a_turn_that_cannot_be_answered_again_is_rejected_at_the_door() {
    let Stuck { channel, context, agent, running, .. } = stuck_in_a_turn().await;
    let alice = channel.user_actor(alice_of(&context)).unwrap();
    let mut hers = alice.watch();
    alice.request_retry_of_turn(ActorId::Agent(agent), TurnId::new()).await.expect("on its way");
    let ActorEvent::EventRejected { rejected, reason, .. } =
        shown(&mut hers, "EventRejected").await
    else {
        unreachable!()
    };
    assert_eq!((rejected.as_str(), reason), ("RetryRequested", Rejection::Invalid));
    assert!(channel.turn_of(ActorId::Agent(agent)).is_some(), "its turn goes on");
    running.abort();
}

#[tokio::test]
async fn only_someone_else_in_the_channel_is_nudged() {
    let Stuck { channel, context, running, .. } = stuck_in_a_turn().await;
    let alice = alice_of(&context);
    let actor = channel.user_actor(alice).unwrap();

    for line in ["nudge @nobody", "nudge alice"] {
        let error = actor.execute_command(None, line).await.expect_err("names nobody else here");
        let error = as_command_error(&error);
        assert!(matches!(error, CommandError::InvalidArguments { .. }), "{line:?}: {error}");
    }
    let error = actor.request_response(ActorId::User(alice), None).await.expect_err("herself");
    assert!(
        matches!(error.downcast_ref::<ChannelError>(), Some(ChannelError::NudgesItself { .. })),
        "{error}"
    );
    // Whether whom it asks takes part is the channel's to decide, as it admits the request.
    let mut hers = actor.watch();
    actor.request_response(ActorId::Agent(AgentId::new()), None).await.expect("on its way");
    let ActorEvent::EventRejected { rejected, reason, .. } =
        shown(&mut hers, "EventRejected").await
    else {
        unreachable!()
    };
    assert_eq!((rejected.as_str(), reason), ("NudgeRequested", Rejection::Invalid), "a stranger");
    running.abort();
}

#[tokio::test]
async fn a_nudged_user_is_shown_who_asks_them_to_respond() {
    let (alice, bob) = (make_user("alice"), make_user("bob"));
    let channel = channel_with(&[&alice, &bob], Arc::new(AllowAllPolicy::new())).await;
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });
    let mut his = channel.user_actor(bob.id).unwrap().watch();

    let actor = channel.user_actor(alice.id).unwrap();
    let reply = actor.execute_command(None, "nudge Bob").await.expect("/nudge runs");
    assert_eq!(reply.output.as_deref(), Some("Asked bob to respond."));

    let asked =
        time::timeout(Duration::from_secs(5), his.recv()).await.expect("he is asked").unwrap();
    assert!(matches!(asked.event, ActorEvent::ResponseRequested { .. }), "{}", asked.event.kind());
    assert_eq!(asked.context.sender_id, ActorId::User(alice.id), "by her");
    assert!(channel.history().await.is_empty(), "the history keeps nothing of it");
    running.abort();
}

/// `/participant add` and `/agent create` (issue 555) refuse what they cannot use: nothing named or
/// a text that is no name, before they look anything up; with nothing after `as`, the word is the
/// end of the personality named (issue 645) - `plain as` -, which the lookup does not find.
#[tokio::test]
async fn participant_add_and_agent_create_refuse_what_they_cannot_use() {
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let actor = session.channels()[0].user_actor(world.alice).unwrap();
    let too_long = "x".repeat(101);
    let named_too_long = format!("plain as {too_long}");
    for (command, args) in [
        ("add", ""),
        ("add", too_long.as_str()),
        ("agent create", ""),
        ("agent create", "plain as "),
        ("agent create", too_long.as_str()),
        ("agent create", named_too_long.as_str()),
    ] {
        let error =
            actor.execute_command(None, &format!("{command} {args}")).await.expect_err("unusable");
        assert!(
            matches!(as_command_error(&error), CommandError::InvalidArguments { .. }),
            "/{command} {args}: {error}"
        );
    }
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// The commands of the groups refuse what they cannot use (issue 560) before they change anything:
/// the lists take nothing, `/participant remove`, `/agent delete`, `/agent usage`,
/// `/channel describe` refuses what names nobody - `/agent usage` a user,
/// too -, `/channel rename`, `summary` and `briefing` a text that does not fit.
#[tokio::test]
async fn the_commands_of_the_groups_refuse_what_they_cannot_use() {
    let world = World::new().await;
    let rename_too_long = format!("channel rename {}", "x".repeat(101));
    let create_too_long = format!("channel create {}", "x".repeat(101));
    let summary_too_long = format!("channel summary {}", "x".repeat(Summary::MAX_CHARS + 1));
    let briefing_too_long = format!("channel briefing {}", "x".repeat(Briefing::MAX_CHARS + 1));
    let session = world.shared_session(&[], &[]).await;
    let actor = session.channels()[0].user_actor(world.alice).unwrap();
    for line in [
        "participant list everyone",
        "participant remove",
        "participant remove zed",
        "agent list everyone",
        "agent delete",
        "agent delete zed",
        "agent usage zed",
        "agent usage alice",
        "channel list everyone",
        "channel describe nowhere",
        "channel create",
        &create_too_long,
        "channel delete",
        "channel delete nowhere",
        "channel join",
        "channel join nowhere",
        "channel leave zed",
        "channel leave bob",
        "channel rename",
        &rename_too_long,
        &summary_too_long,
        &briefing_too_long,
    ] {
        let error = actor.execute_command(None, line).await.expect_err("unusable");
        assert!(
            matches!(as_command_error(&error), CommandError::InvalidArguments { .. }),
            "/{line}: {error}"
        );
    }
    let in_main = world.participants(world.alice, session.id(), session.channels()[0].id()).await;
    assert_eq!(in_main.len(), 2, "nobody was removed");
    assert_eq!(session.channels().len(), 1, "no channel was made");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/channel create` makes its channel with an approver deciding by `Any`, as the web UI's dialog
/// does, whose actor runs - without one, nobody could approve a call there (issue 610).
#[tokio::test]
async fn a_channel_made_by_command_has_an_approver() {
    use caelumora_domain::approval::ApprovalStrategy;
    use caelumora_domain::channel::InternalActor;
    let world = World::new().await;
    let session = world.shared_session(&[], &[]).await;
    let alice = session.channels()[0].user_actor(world.alice).unwrap();

    alice.execute_command(None, "channel create side").await.expect("hers to make");

    let side = session.channel_named("side").expect("made and running");
    let stored =
        world.kernel.entity_stores().channels.get(&World::system(), side.id()).await.unwrap();
    assert!(
        matches!(
            stored.internal_actors.as_slice(),
            [InternalActor::Approver(approver)] if approver.strategy == ApprovalStrategy::Any
        ),
        "{:?}",
        stored.internal_actors
    );
    assert!(side.actor(stored.internal_actors[0].actor_id()).is_some(), "and its actor runs");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent create` names the agent after the personality, unless the last `as` names it - so
/// that a personality's name may hold one (issue 555).
#[tokio::test]
async fn agent_create_names_the_agent_after_the_personality_or_after_the_last_as() {
    let world = World::new().await;
    world.personality("plain", Some(world.alice), &[]).await;
    world.personality("Writer as Editor", Some(world.alice), &[]).await;
    let session = world.shared_session(&[], &[]).await;
    let alice = session.channels()[0].user_actor(world.alice).unwrap();
    let made = |args: &'static str| {
        let alice = Arc::clone(&alice);
        async move {
            let line = format!("agent create {args}");
            alice.execute_command(None, &line).await.unwrap().output.unwrap()
        }
    };
    let plain = made("plain").await;
    assert!(plain.starts_with("Made the agent plain of plain"), "{plain}");
    let bob = made("Writer as Editor as Bob").await;
    assert!(bob.starts_with("Made the agent Bob of Writer as Editor"), "{bob}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent create` finds a personality from the channel, the innermost first, and makes an agent
/// of one of the channel's scope there - the only place it makes agents (issue 555).
#[tokio::test]
async fn agent_create_makes_the_agent_of_a_personality_of_the_channel_in_the_channel() {
    let world = World::new().await;
    world.personality("plain", Some(world.alice), &[]).await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let in_main = Scope::ChannelScope { session_id: session.id(), channel_id: main.id() };
    let mut own = Personality {
        name: ScopedName::new("plain", in_main.clone()).unwrap(),
        security_attributes: attributes(Some(world.alice), &[]),
        ..make_personality("plain")
    };
    world.kernel.entity_stores().personalities.create(&World::system(), &mut own).await.unwrap();

    let alice = main.user_actor(world.alice).unwrap();
    alice.execute_command(None, "agent create plain as Scout").await.expect("made");
    let stores = world.kernel.entity_stores();
    let agents = stores.agents.list(&World::system(), &Query::all()).await.unwrap().items;
    let scout = agents.into_iter().find(|agent| agent.name.name == "scout").unwrap();
    assert_eq!(scout.personality_id, own.id, "the channel's, nearer than the global one");
    assert_eq!(scout.name.scope, in_main, "in the channel's scope");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// `/agent usage` tells each agent taking part how full its context is and what its calls used,
/// input and output apart, and adds up the calls of them all; named, it tells one agent alone
/// (issue 573) - its context's size where its model says it, and in a channel without agents, that
/// there are none.
#[tokio::test]
async fn agent_usage_tells_the_context_and_the_calls_of_each_agent_and_their_totals() {
    // Agents that run, so that they take part.
    let answering = ScriptedAgents(Script::Answers("ok".to_string()));
    let world = World::with(Vec::new(), vec![Arc::new(answering)], |_| Ok(())).await;
    let plain = world.personality("plain", Some(world.alice), &[]).await;
    let helper = world.agent("helper", world.alice, &plain).await;
    let scout = world.agent("scout", world.alice, &plain).await;
    let runner = world.agent("runner", world.alice, &plain).await;
    let session = world.shared_session(&[helper, scout, runner], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let states = world.kernel.state_store();
    let mut state =
        states.get::<AgentChannelState>((helper, main.id())).await.unwrap().unwrap_or_default();
    state.threads.entry(ThreadId::line(main.id())).or_default().used = Some(TokenUsage {
        calls: 3,
        prompt_tokens: 9000,
        completion_tokens: 600,
        context_size: Some(8192),
        context_tokens: 2048,
    });
    states.put((helper, main.id()), &mut state).await.unwrap();
    // One whose model does not say how large its context is.
    let mut state =
        states.get::<AgentChannelState>((runner, main.id())).await.unwrap().unwrap_or_default();
    state.threads.entry(ThreadId::line(main.id())).or_default().used = Some(TokenUsage {
        calls: 1,
        prompt_tokens: 500,
        completion_tokens: 20,
        context_size: None,
        context_tokens: 520,
    });
    states.put((runner, main.id()), &mut state).await.unwrap();
    let alice = main.user_actor(world.alice).unwrap();

    let reply = alice.execute_command(None, "agent usage").await.expect("hers to read");
    assert_eq!(reply.visibility, CommandVisibility::Private, "answered to her alone");
    assert_eq!(
        reply.output.as_deref(),
        Some(
            "What the agents of this channel used:\n\n\
             - helper (@helper): 2048 of 8192 tokens in its context (25 %); 3 calls used 9000 \
             input and 600 output tokens\n\
             - scout (@scout): no calls counted\n\
             - runner (@runner): 520 tokens in its context, its size unknown; 1 call used 500 \
             input and 20 output tokens\n\
             \nIn all: 4 calls used 9500 input and 620 output tokens."
        )
    );
    let one = alice.execute_command(None, "agent usage @scout").await.unwrap().output.unwrap();
    assert_eq!(one, "scout (@scout): no calls counted", "the one named alone, without a total");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();

    let without = world.shared_session(&[], &[]).await;
    let alice = without.channels()[0].user_actor(world.alice).unwrap();
    let none = alice.execute_command(None, "agent usage").await.unwrap().output.unwrap();
    assert_eq!(none, "No agent takes part in this channel.", "nothing to add up");
    world.kernel.stop_session(&World::as_user(world.alice), without.id()).await.unwrap();
}
