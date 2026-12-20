//! What a person has an agent carry out in a running channel (issues 269, 645): a call of one of
//! its operations, made in a turn of its own as a model's call is; which moves with the agents'
//! logic (issue 370).

use super::*;
use crate::tool::turn_end::TURN_END_KIND;
use caelumora_api::command::CommandError;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::ComponentDescriptor;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::tool::testing::make_tool_call;
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_kernel::session::command::{CommandContext, CommandReply};
use caelumora_security::{Verb, APPROVE};

/// A running channel with alice and an agent, `helper`, whose operation `mark` a person may invoke,
/// idle after it answered alice's "hello" - or asleep, if it said good-bye.
async fn with_a_marking_agent(asleep: bool) -> Stuck {
    with_a_marking_agent_under(Arc::new(AllowAllPolicy::new()), asleep).await
}

/// `with_a_marking_agent`, under `access_policy`.
async fn with_a_marking_agent_under(access_policy: Arc<dyn AccessPolicy>, asleep: bool) -> Stuck {
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::message::MessageRole;
    use caelumora_domain::tool::ToolCall;
    let stop = ToolCall {
        id: Some("1".to_string()),
        arguments: serde_json::json!({}),
        ..make_tool_call("stop")
    };
    let hi = Message {
        role: MessageRole::Assistant,
        content: Some("Hi.".to_string()),
        tool_calls: if asleep { vec![stop] } else { Vec::new() },
        ..make_message(MessageId::new())
    };
    let components = ComponentConfig {
        component_nodes: vec![
            ComponentDescriptor::new("marking", "test_marking"),
            ComponentDescriptor::new("stop", TURN_END_KIND),
        ],
    };
    let mut stuck =
        with_an_agent_under(access_policy, Arc::new(Scripted::new([hi])), components).await;
    answered(&mut stuck.events, stuck.agent).await;
    settled(&stuck.helper, if asleep { ActorState::Sleeping } else { ActorState::Idle }).await;
    stuck
}

/// Issue 645: a person's call - by its short form (issue 560) - is carried out in a turn of its
/// own, begun as every turn is and ended with its one tool step: the agent says the call, marked as
/// hers, and its result, as it says a model's, in the span of her request and on her word. She
/// answers for the agent, so her invocation is her agreement: it runs unasked, recorded as approved
/// by her.
#[tokio::test]
async fn a_persons_call_is_carried_out_in_a_turn_of_its_own_and_recorded_as_a_call() {
    use caelumora_domain::operation::Invoker;
    let Stuck { channel, context, agent, helper, running, .. } = with_a_marking_agent(false).await;
    let line = ThreadId::line(channel.id());
    let alice = alice_of(&context);
    let actor = channel.user_actor(alice).unwrap();
    let mut watch = actor.watch();

    let reply = actor.execute_command(None, "mk  @helper twice").await.expect("sent to the agent");
    assert!(reply.output.is_none() && reply.span_id.is_some(), "answered later: {reply:?}");
    assert_eq!(reply.command, "mark", "answered by its name");
    let (said, answered, states) = call_events(&mut watch).await;
    let [call] = said.tool_calls.as_slice() else { panic!("one call: {said:?}") };
    assert_eq!(
        (call.function_name.as_str(), call.invoker, &call.arguments),
        ("mark", Invoker::Person(alice), &serde_json::json!({ "text": "twice" })),
        "her call, with what her line gave"
    );
    assert_eq!(said.sender_id, ActorId::Agent(agent), "the agent's message");
    let [result] = answered.tool_results.as_slice() else { panic!("one result: {answered:?}") };
    assert!(result.status.is_ok() && result.content.contains("Marked."), "{result:?}");
    assert_eq!(
        result.decisions.iter().map(|decision| decision.by).collect::<Vec<_>>(),
        [ActorId::User(alice)],
        "approved by her invoking it"
    );
    assert!(states.contains(&ActorState::ExecutingTools), "shown running it: {states:?}");

    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.turns().next().is_none(), "the turn is over");
    assert!(
        matches!(
            state.record.transcript.last(line).map(|node| &node.entry),
            Some(TranscriptEntry::TurnFinished { .. })
        ),
        "its transcript records the turn's end"
    );
    let recorded = channel.history_entries().await.into_iter().any(|item| {
        matches!(
            item.event,
            ActorEvent::CompleteMessageGenerated(ref message)
                if message.tool_calls.iter().any(|c| c.invoker == Invoker::Person(alice))
        )
    });
    assert!(recorded, "the channel's history records the call, and on whose word");
    settled(&helper, ActorState::Idle).await;
    running.abort();
}

/// Issue 645: a call that fails is answered so, as a model's is: recorded with its result, the
/// turn ended as every turn.
#[tokio::test]
async fn a_persons_call_that_fails_is_answered_with_its_failure() {
    let Stuck { channel, context, helper, running, .. } = with_a_marking_agent(false).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let mut watch = actor.watch();

    actor.execute_command(None, "mark @helper fail").await.expect("sent to the agent");
    let (_, answered, _) = call_events(&mut watch).await;
    let [result] = answered.tool_results.as_slice() else { panic!("one result: {answered:?}") };
    assert!(!result.status.is_ok() && result.content.contains("it was told to"), "{result:?}");
    settled(&helper, ActorState::Idle).await;
    running.abort();
}

/// Issue 645: a person who does not answer for the agent has it act with its owner's rights only
/// as someone who may approve its calls agrees: their call is put to the approver - here nobody
/// may approve it, and it is denied, the turn ending with it.
#[tokio::test]
async fn a_call_of_one_who_does_not_answer_for_the_agent_is_put_to_the_approver() {
    use caelumora_domain::tool::ToolResultStatus;
    let may_not_approve = Policy(|action| {
        !matches!(
            action,
            ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == APPROVE
        )
    });
    let Stuck { channel, context, helper, running, .. } =
        with_a_marking_agent_under(Arc::new(may_not_approve), false).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let mut watch = actor.watch();

    actor.execute_command(None, "mark @helper").await.expect("sent to the agent");
    let (_, answered, _) = call_events(&mut watch).await;
    let [result] = answered.tool_results.as_slice() else { panic!("one result: {answered:?}") };
    assert_eq!(
        (result.status, result.decisions.len()),
        (ToolResultStatus::Denied, 0),
        "put to the approver, not run on her word - and nobody may approve it: {result:?}"
    );
    let told = &result.content;
    assert!(told.contains("No one here can approve"), "and the model is told so: {told}");
    settled(&helper, ActorState::Idle).await;
    running.abort();
}

/// An operation its issuer may invoke as their actor finds it, but no longer as the channel admits
/// the request - their rights changed meanwhile -, is rejected at the channel's door (issues 516,
/// 645): offering is not permitting. Her actor finds the agent by what she may invoke and asks
/// nothing more; the channel asks again, as it admits the request, and tells her alone that it was
/// not let in, as for a command the agent does not carry out. The agent hears nothing of it.
#[tokio::test]
async fn a_command_the_door_no_longer_lets_its_issuer_invoke_is_rejected_there() {
    use caelumora_domain::actor::Rejection;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static INVOKING: AtomicUsize = AtomicUsize::new(0);
    let offered_once = Policy(|action| {
        !matches!(action, ActionType::InvokeOperation { .. })
            || INVOKING.fetch_add(1, Ordering::SeqCst) == 0
    });
    let Stuck { channel, context, agent, running, .. } =
        with_a_marking_agent_under(Arc::new(offered_once), false).await;
    let alice = alice_of(&context);
    let actor = channel.user_actor(alice).unwrap();
    let mut watch = actor.watch();
    let before = channel.history_entries().await.len();

    let reply =
        actor.execute_command(None, "mark @helper twice").await.expect("sent: the channel decides");
    assert!(reply.output.is_none() && reply.span_id.is_some(), "{reply:?}");
    let rejection = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = watch.recv().await.expect("the channel is running");
            if matches!(envelope.event, ActorEvent::EventRejected { .. }) {
                break envelope;
            }
        }
    })
    .await
    .expect("told that it was not let in");
    let ActorEvent::EventRejected { rejected, reason, .. } = rejection.event else {
        unreachable!()
    };
    assert_eq!(
        (rejected.as_str(), reason),
        ("CommandRequested", Rejection::Invalid),
        "not hers to invoke, told as one the agent does not carry out"
    );
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.turns().next().is_none(), "nothing reached the agent");
    let recorded = channel.history_entries().await.split_off(before);
    let recorded: Vec<_> = recorded.into_iter().map(|entry| entry.event).collect();
    assert!(
        matches!(recorded.as_slice(), [ActorEvent::EventRejected { .. }]),
        "in the channel's history only that it was not let in, to her (issue 417): {recorded:?}"
    );
    running.abort();
}

/// An agent whose personality has the component `descriptor` alone, idle in the channel once it
/// greeted it.
async fn with_an_idle_agent_of(descriptor: ComponentDescriptor) -> Stuck {
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::message::MessageRole;
    let hi = Message {
        role: MessageRole::Assistant,
        content: Some("Hi.".to_string()),
        ..make_message(MessageId::new())
    };
    let components = ComponentConfig { component_nodes: vec![descriptor] };
    let model = Arc::new(Scripted::new([hi]));
    let mut stuck = with_an_agent_under(Arc::new(AllowAllPolicy::new()), model, components).await;
    answered(&mut stuck.events, stuck.agent).await;
    settled(&stuck.helper, ActorState::Idle).await;
    stuck
}

/// Issue 645: a function an agent's personality names is its model's tool alone - a person gives a
/// function as a command of the session, never through the agent: a line that names the agent with
/// it finds no operation of the agent.
#[tokio::test]
async fn a_function_is_no_operation_a_person_has_an_agent_carry_out() {
    use caelumora_functions::calculator::CALCULATOR_KIND;
    let stuck =
        with_an_idle_agent_of(ComponentDescriptor::new("calculator", CALCULATOR_KIND)).await;
    let actor = stuck.channel.user_actor(alice_of(&stuck.context)).unwrap();
    let refused = actor.execute_command(None, "calculate @helper 2 + 2").await.expect_err("none");
    assert!(
        matches!(
            as_command_error(&refused),
            CommandError::InvalidArguments { command, reason }
                if command == "calculate" && reason.contains("@helper carries out no operation")
        ),
        "{refused}"
    );
    stuck.running.abort();
}

/// Issue 645: reading another channel's history is an agent's model's alone - a person reads a
/// channel in their own name, through the REST server, the web UI and the terminal: a line that
/// names the agent with `read_history` finds no operation of the agent's.
#[tokio::test]
async fn reading_a_history_is_no_operation_a_person_has_an_agent_carry_out() {
    use crate::components::channel_history::CHANNEL_HISTORY_KIND;
    let stuck =
        with_an_idle_agent_of(ComponentDescriptor::new("history", CHANNEL_HISTORY_KIND)).await;
    let actor = stuck.channel.user_actor(alice_of(&stuck.context)).unwrap();
    let refused = actor.execute_command(None, "read history @helper main").await.expect_err("none");
    assert!(
        matches!(
            as_command_error(&refused),
            CommandError::InvalidArguments { reason, .. }
                if reason.contains("@helper carries out no operation")
        ),
        "{refused}"
    );
    stuck.running.abort();
}

/// Issue 645: an agent run here whose operations its issuer may not invoke carries out none for
/// them; a line that names it is refused, saying so, as for an external agent - but one that names
/// it by a group handle names no one agent, and is unknown.
#[tokio::test]
async fn a_line_naming_an_agent_that_carries_out_nothing_for_its_issuer_is_refused_saying_so() {
    let may_invoke_nothing = Policy(|action| !matches!(action, ActionType::InvokeOperation { .. }));
    let Stuck { channel, context, running, .. } =
        with_a_marking_agent_under(Arc::new(may_invoke_nothing), false).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let refused = actor.execute_command(None, "mark @helper twice").await.expect_err("refused");
    assert!(
        matches!(
            as_command_error(&refused),
            CommandError::InvalidArguments { command, reason }
                if command == "mark" && reason.contains("@helper carries out no operation")
        ),
        "{refused}"
    );
    let grouped = actor.execute_command(None, "mark @all twice").await.expect_err("refused");
    assert!(
        matches!(as_command_error(&grouped), CommandError::Unknown(name) if name == "mark"),
        "{grouped}"
    );
    running.abort();
}

/// Issue 645: a line's handle names among the agents that carry its operation out. Of Dr. Who and
/// Dr-Who, whose handle `@dr-who` is, it names Dr. Who where Dr. Who alone carries `mark` out;
/// where both do, it names several, and the line is refused saying so.
#[tokio::test]
async fn a_handle_names_among_the_agents_that_carry_the_operation_out() {
    use caelumora_domain::component::ComponentConfig;
    use caelumora_security::Policies;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::EntityStores;
    let marking = |name: &str, marks: bool| Personality {
        components: ComponentConfig {
            component_nodes: [ComponentDescriptor::new("marking", "test_marking")]
                .into_iter()
                .filter(|_| marks)
                .collect(),
        },
        ..make_personality(name)
    };
    let running = |others_mark: bool| async move {
        let store = Persistence::in_memory();
        let (context, dr_who, alice) =
            alice_and_an_agent(&store, "Dr. Who", marking("one", true)).await;
        let stores = EntityStores::open(&store, &Policies::permitting_all()).unwrap();
        let other = marking("other", others_mark);
        let dr_dash_who = stored_agent(&stores, "Dr-Who", other, context.initiator_id).await.id;
        let kernel = agent_kernel(store, Arc::new(AllowAllPolicy::new()), Arc::new(NeverAnswers));
        let channel = channel_of_alice_and(kernel, alice, &[dr_who, dr_dash_who]).await;
        let running = tokio::spawn({
            let channel = Arc::clone(&channel);
            async move { channel.run().await }
        });
        (channel, alice, dr_who, running)
    };

    let (channel, alice, dr_who, task) = running(false).await;
    let mut events = channel.observe();
    let actor = channel.user_actor(alice).unwrap();
    let asked = actor.execute_command(None, "mark @dr-who").await.expect("Dr. Who carries it");
    assert!(asked.span_id.is_some(), "{asked:?}");
    let requested = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if let ActorEvent::CommandRequested { agent, .. } = envelope.event {
                break agent;
            }
        }
    });
    let agent = requested.await.expect("a request is sent");
    assert_eq!(agent, ActorId::Agent(dr_who), "the one of the two that carries it out");
    task.abort();

    let (channel, alice, _, task) = running(true).await;
    let actor = channel.user_actor(alice).unwrap();
    let several = actor.execute_command(None, "mark @dr-who").await.expect_err("both carry it");
    assert!(
        matches!(
            as_command_error(&several),
            CommandError::InvalidArguments { reason, .. } if reason.contains("names several agents")
        ),
        "{several}"
    );
    task.abort();
}

#[tokio::test]
async fn a_command_of_an_agent_names_its_agent() {
    let Stuck { channel, context, running, .. } = with_a_marking_agent(false).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let error = |result: Result<CommandReply>| result.expect_err("refused");

    let unnamed = error(actor.execute_command(None, "mark twice").await);
    assert!(
        matches!(
            as_command_error(&unnamed),
            CommandError::InvalidArguments { reason, .. }
                if reason.contains("@helper") && reason.contains("@all")
        ),
        "{unnamed}"
    );
    let named = actor
        .execute_command(None, "mark @Helper twice")
        .await
        .expect("named regardless of case (issue 277)");
    assert!(named.span_id.is_some(), "it is asked: {named:?}");
    let nobody = error(actor.execute_command(None, "mark @nobody twice").await);
    assert!(
        matches!(
            as_command_error(&nobody),
            CommandError::InvalidArguments { reason, .. } if reason.contains("@helper")
        ),
        "{nobody}"
    );
    let unknown = error(actor.execute_command(None, "nonsense @helper").await);
    assert!(
        matches!(as_command_error(&unknown), CommandError::Unknown(name) if name == "nonsense"),
        "{unknown}"
    );
    let all =
        actor.execute_command(None, "mark @all").await.expect("every agent that carries it out");
    assert!(all.span_id.is_some() && all.output.is_none(), "all of them asked: {all:?}");
    let channel_wide = actor
        .execute_command(None, "mark @channel")
        .await
        .expect("a group handle, as a mention (issue 401)");
    assert!(channel_wide.span_id.is_some(), "all of them asked: {channel_wide:?}");
    running.abort();
}

/// Issue 602: a command is issued in the thread its issuer names, of an agent that takes part
/// there: in a thread its agent takes no part in, it is carried out by nobody there; taken into
/// the thread, the agent is asked.
#[tokio::test]
async fn a_command_of_an_agent_is_issued_in_a_thread_it_takes_part_in() {
    use caelumora_domain::channel::ThreadOrigin;
    let Stuck { channel, context, agent, running, .. } = with_a_marking_agent(false).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let origin = ThreadOrigin { thread: ThreadId::line(channel.id()), message: MessageId::new() };
    let thread =
        channel.open_thread_by_procedure(&context, ThreadSpec::new(origin)).await.expect("opened");

    let nobody = actor.execute_command(Some(thread), "mark @helper").await.expect_err("nobody");
    assert!(
        matches!(as_command_error(&nobody), CommandError::Unknown(name) if name == "mark"),
        "{nobody}"
    );
    let helper = ActorId::Agent(agent);
    channel.take_into_thread_by_procedure(&context, thread, helper).await.expect("taken in");
    let asked = actor.execute_command(Some(thread), "mark @helper").await.expect("asked there");
    assert!(asked.span_id.is_some(), "{asked:?}");
    running.abort();
}

/// Issue 645: a sleeping agent carries a person's call out asleep, and sleeps on: a call wakes
/// nobody.
#[tokio::test]
async fn a_sleeping_agent_carries_out_a_persons_call_and_sleeps_on() {
    let Stuck { channel, context, helper, running, .. } = with_a_marking_agent(true).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let mut watch = actor.watch();

    actor.execute_command(None, "mark @helper asleep").await.expect("sent to the agent");
    let (_, answered, states) = call_events(&mut watch).await;
    assert!(answered.tool_results.iter().all(|r| r.status.is_ok()), "carried out asleep");
    assert!(
        states.iter().all(|s| *s == ActorState::Sleeping),
        "shown asleep all along: {states:?}"
    );
    assert_eq!(helper.turns().expect("an agent's turns").state(), ActorState::Sleeping);
    running.abort();
}

#[tokio::test]
async fn help_lists_the_commands_of_the_agents_with_their_handles() {
    use caelumora_kernel::session::command::ChannelCommand;
    use serde_json::json;
    let Stuck { channel, context, running, .. } = with_a_marking_agent(false).await;
    // This channel's session has no commands of its own: `/help` is run
    // as it would be among them.
    let executor = Arc::new(CommandExecutor::empty(Arc::new(AllowAllPolicy::new())));
    let issuer = channel.user_actor(alice_of(&context)).expect("alice takes part");
    let thread = ThreadId::line(channel.id());
    let help = CommandContext::of_person(&issuer, Arc::clone(&channel), executor, thread);

    let all = HelpCommand::new().execute(&json!({}), &help).await.expect("/help runs").text;
    assert!(all.contains("`/mark @agent [text]` (also `/mk`) — Marks. (@helper)"), "{all}");
    let one = HelpCommand::new()
        .execute(&json!({ "topic": "mark" }), &help)
        .await
        .expect("/help runs")
        .text;
    assert!(one.contains("Carried out by @helper"), "{one}");
    let short = HelpCommand::new()
        .execute(&json!({ "topic": "mk" }), &help)
        .await
        .expect("/help runs")
        .text;
    assert_eq!(short, one, "described by its short form as by its name");
    running.abort();
}
