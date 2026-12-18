//! Questions an agent's tool call puts to the users of a running channel.

use super::*;
use crate::tool::ask_user::ASK_USER_KIND;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::inquiry::{Asked, Inquiry, InquiryReply};
use caelumora_domain::message::testing::make_message;
use caelumora_domain::question::{QuestionError, Questions};
use caelumora_domain::tool::testing::make_tool_call;
use caelumora_domain::tool::{ToolCallResult, ToolResultStatus};
use caelumora_domain::transcript::{Transcript, TranscriptEntry};
use tokio::time;

/// A call of the `asking` tool, the component that gives it -
/// `sensitive` or not - and what the model says once it has its result.
fn a_call_asking(sensitive: bool) -> (Message, Message, ComponentConfig) {
    use caelumora_domain::component::ComponentDescriptor;
    use caelumora_domain::message::MessageRole;
    use caelumora_domain::tool::ToolCall;

    let call = Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("asking")
        }],
        content: None,
        ..make_message(MessageId::new())
    };
    let done = Message {
        role: MessageRole::Assistant,
        content: Some("Done.".to_string()),
        ..make_message(MessageId::new())
    };
    let components = ComponentConfig {
        component_nodes: vec![ComponentDescriptor {
            id: "asking".to_string(),
            kind: "test_asking_tool".to_string(),
            params: serde_json::json!({ "sensitive": sensitive }),
            fail_policy: ComponentFailPolicy::FailClosed,
        }],
    };
    (call, done, components)
}

/// The questions the users are asked, from `events`.
async fn questions_requested(events: &mut broadcast::Receiver<Envelope>) -> Asked<Questions> {
    time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if let ActorEvent::InquiryPut { inquiry: Inquiry::Questions(asked), .. } =
                envelope.event
            {
                break asked;
            }
        }
    })
    .await
    .expect("the users are asked")
}

#[tokio::test]
async fn a_call_waits_for_the_answers_and_the_turn_goes_on_with_them() {
    use caelumora_domain::question::Response;
    let (call, done, components) = a_call_asking(false);
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(Scripted::new([call, done])), components).await;
    let line = ThreadId::line(channel.id());
    let asked = questions_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;
    let alice = alice_of(&context);
    assert_eq!(asked.asks.asked(), [ActorId::User(alice)], "the owner, found among the users");

    // The turn is their record, as for approvals.
    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(
        stored.pending_inquiries().into_iter().map(|q| q.id()).collect::<Vec<_>>(),
        [asked.id]
    );

    let actor = channel.user_actor(alice).unwrap();
    let error = actor
        .answer(asked.id, InquiryReply::Responses(vec![]))
        .await
        .expect_err("one response per question");
    assert!(
        matches!(error.downcast_ref::<ChannelError>(), Some(ChannelError::Question { .. })),
        "{error}"
    );
    actor
        .answer(
            asked.id,
            InquiryReply::Responses(vec![Response::Text { text: "Kaya".to_string() }]),
        )
        .await
        .expect("answered");

    let said: Vec<_> =
        answered(&mut events, agent).await.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(said, ["Done."], "the turn goes on");
    settled(&helper, ActorState::Idle).await;
    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    let result = stored
        .record
        .transcript
        .messages(line)
        .into_iter()
        .flat_map(|m| m.tool_results)
        .next()
        .expect("the call ran");
    assert!(
        result.content.contains("Kaya") && result.content.contains("alice"),
        "the tool gave the model what it was answered: {}",
        result.content
    );
    let recorded = |result: &ToolCallResult| {
        result.answers.as_ref().map(|a| (a.answered_by, a.responses.clone()))
    };
    let kaya = Some((ActorId::User(alice), vec![Response::Text { text: "Kaya".to_string() }]));
    assert_eq!(recorded(&result), kaya, "the transcript keeps the record of the answers");
    let history = channel.whole_history().await;
    assert_eq!(
        history.iter().flat_map(|m| &m.tool_results).map(recorded).next(),
        Some(kaya),
        "and so does the history"
    );
    let error = actor
        .answer(
            asked.id,
            InquiryReply::Responses(vec![Response::Text { text: "again".to_string() }]),
        )
        .await
        .expect_err("closed");
    assert!(
        matches!(
            error.downcast_ref::<ChannelError>(),
            Some(ChannelError::Question { reason: QuestionError::NotOpen, .. })
        ),
        "{error}"
    );
    running.abort();
}

#[tokio::test]
async fn a_message_instead_of_the_answers_declines_them_and_is_heard_after_the_turn() {
    let (call, done, components) = a_call_asking(false);
    // The last for the turn that answers the message.
    let model = Scripted::new([call, done.clone(), done]);
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(model), components).await;
    let line = ThreadId::line(channel.id());
    questions_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;

    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .send_message(None, Some("rather not".to_string()), None, Vec::new())
        .await
        .unwrap();
    let said: Vec<_> =
        answered(&mut events, agent).await.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(said, ["Done."], "the turn goes on without the answers");
    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    let result = stored
        .record
        .transcript
        .messages(line)
        .into_iter()
        .flat_map(|m| m.tool_results)
        .next()
        .expect("the call is answered");
    assert_eq!(result.status, ToolResultStatus::Declined);
    let heard = || async {
        let stored = channel.stored_agent_channel_state(agent).await.unwrap();
        let messages = stored.record.transcript.messages(line);
        messages.iter().filter(|m| m.content.as_deref() == Some("rather not")).count()
    };
    time::timeout(Duration::from_secs(5), async {
        while heard().await == 0 {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the message is heard after the turn");
    settled(&helper, ActorState::Idle).await;
    assert_eq!(heard().await, 1, "once: peeked at to decline, not taken twice");
    running.abort();
}

/// The questions of `asked` answered by alice of `context` in `channel` with a name, and the call
/// that asked them answered with her answers rather than declined - the next result in the line.
async fn answered_by_her(
    channel: &ChannelLoop,
    context: &SecurityContext,
    agent: AgentId,
    asked: &Asked<Questions>,
) {
    use caelumora_domain::question::Response;
    let line = ThreadId::line(channel.id());
    let responses = vec![Response::Text { text: "Kaya".to_string() }];
    let actor = channel.user_actor(alice_of(context)).unwrap();
    actor.answer(asked.id, InquiryReply::Responses(responses)).await.expect("still hers to answer");
    let result = time::timeout(Duration::from_secs(5), async {
        loop {
            let stored = channel.stored_agent_channel_state(agent).await.unwrap();
            let messages = stored.record.transcript.messages(line);
            if let Some(result) = messages.into_iter().flat_map(|m| m.tool_results).next() {
                break result;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the call is answered");
    assert_eq!(result.status, ToolResultStatus::Ok, "with the answers, not declined");
}

/// Issue 690: a message said before the questions were put declines none of them - waiting in
/// the agent's inbox as its call asks them, it names nothing its writer's actor knew to decline.
#[tokio::test]
async fn a_message_said_before_the_questions_were_put_declines_none_of_them() {
    let (call, done, components) = a_call_asking(false);
    let model = Arc::new(Gated::new([call, done], 0));
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::<Gated>::clone(&model), components).await;
    asked(&model, 1).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    actor.send_message(None, Some("rather not".to_string()), None, Vec::new()).await.unwrap();
    model.gate.add_permits(1);
    let asked = questions_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;

    model.gate.add_permits(1);
    answered_by_her(&channel, &context, agent, &asked).await;
    running.abort();
}

/// Issue 690: a message said while the call waited for its approval, before it asked, declines
/// none of its questions.
#[tokio::test]
async fn a_message_said_while_the_call_awaited_its_approval_declines_none_of_its_questions() {
    use caelumora_domain::approval::{ApprovalRule, Reach, RuleDecision, ToolMatcher};
    let (call, done, components) = a_call_asking(false);
    let built = agent_channel(
        Arc::new(AllowAllPolicy::new()),
        Arc::new(Scripted::new([call, done])),
        components,
    )
    .await;
    let ask = ApprovalRule::new(
        ToolMatcher { tool: "asking".to_string(), arguments: Default::default() },
        RuleDecision::Ask,
        Reach::Everywhere,
        None,
    )
    .unwrap();
    built.0.controller().set_approval_rules(&SecurityContext::system(), vec![ask]).await.unwrap();
    let Stuck { channel, context, agent, helper, mut events, running } = start(built).await;
    let approval = approval_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    actor.send_message(None, Some("rather not".to_string()), None, Vec::new()).await.unwrap();
    actor.answer(approval.id, InquiryReply::Approval { approved: true }).await.expect("approved");
    let asked = questions_requested(&mut events).await;

    answered_by_her(&channel, &context, agent, &asked).await;
    running.abort();
}

/// Issue 690: a message naming the questions of a turn that waits, not heard yet as the agent
/// stops - held in a step of another thread meanwhile -, is heard after it runs again: the
/// questions are declined once, and the message is heard once.
#[tokio::test]
async fn a_message_unheard_as_the_agent_stopped_declines_once_as_it_runs_again() {
    use caelumora_domain::channel::ThreadOrigin;
    let (call, done, components) = a_call_asking(false);
    let model = Arc::new(Gated::new([call, done.clone(), done.clone(), done.clone(), done], 1));
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::<Gated>::clone(&model), components).await;
    let line = ThreadId::line(channel.id());
    let asked_there = questions_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;
    let alice = alice_of(&context);
    let actor = channel.user_actor(alice).unwrap();
    let origin = ThreadOrigin { thread: line, message: MessageId::new() };
    let elsewhere = channel.open_thread_by_procedure(&context, ThreadSpec::new(origin)).await;
    let elsewhere = elsewhere.expect("opened");
    let say =
        |thread, text: &str| actor.send_message(thread, Some(text.to_string()), None, Vec::new());
    say(Some(elsewhere), "@helper, think it over").await.expect("said there");
    asked(&model, 2).await;
    say(None, "rather not").await.expect("said where the questions wait");
    until_said(&channel, alice, "rather not").await;

    stop_and_wait(&channel, running).await;
    let heard = |transcript: &Transcript| {
        let messages = transcript.messages(line);
        messages.iter().filter(|m| m.content.as_deref() == Some("rather not")).count()
    };
    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(heard(&stored.record.transcript), 0, "not heard before the stop");

    let (_restarted, mut events, running) = run_again(&channel).await;
    model.gate.add_permits(4);
    time::timeout(Duration::from_secs(5), async {
        loop {
            let stored = channel.stored_agent_channel_state(agent).await.unwrap();
            if heard(&stored.record.transcript) > 0 && stored.turn(line).is_none() {
                break;
            }
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the questions declined, and the message heard");
    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(heard(&stored.record.transcript), 1, "heard once");
    let results: Vec<_> = stored
        .record
        .transcript
        .messages(line)
        .into_iter()
        .flat_map(|m| m.tool_results)
        .map(|result| result.status)
        .collect();
    assert_eq!(results, [ToolResultStatus::Declined], "declined once");
    let mut closed = 0;
    while let Ok(envelope) = events.try_recv() {
        if matches!(envelope.event, ActorEvent::InquiryClosed { id, .. } if id == asked_there.id) {
            closed += 1;
        }
    }
    assert_eq!(closed, 1, "closed once");
    running.abort();
}

/// Issue 690: what the user says elsewhere, or what the channel does not let in, declines nothing:
/// the agent declines its questions only as it hears the one it asked in the thread its turn waits
/// in - a message in another thread it hears, a message classified above the channel it never
/// does -, and the questions are answered after.
#[tokio::test]
async fn a_message_elsewhere_or_not_let_in_declines_nothing() {
    use caelumora_domain::channel::ThreadOrigin;
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    let (call, done, components) = a_call_asking(false);
    let model = Scripted::new([call, done.clone(), done]);
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(model), components).await;
    let line = ThreadId::line(channel.id());
    let asked = questions_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;
    let alice = alice_of(&context);
    let actor = channel.user_actor(alice).unwrap();

    // At a message of its own, not one said at the line, which the agent would hear there.
    let origin = ThreadOrigin { thread: line, message: MessageId::new() };
    let spec = ThreadSpec::new(origin);
    let elsewhere = channel.open_thread_by_procedure(&context, spec).await.expect("opened");
    let say = |thread, text: &str, classification| {
        actor.send_message(thread, Some(text.to_string()), classification, Vec::new())
    };
    // Mentioned, the agent takes part there, and hears it.
    say(Some(elsewhere), "@helper, rather not", None).await.expect("said in the other thread");
    let above = Classification::general(Confidentiality::Confidential);
    let refused = say(None, "rather not", Some(above));
    refused.await.expect("sent, for the channel to refuse as it comes");

    answered_by_her(&channel, &context, agent, &asked).await;
    running.abort();
}

#[tokio::test]
async fn sensitive_answers_reach_the_tool_alone_and_are_never_stored() {
    use caelumora_domain::question::Response;
    let (call, done, components) = a_call_asking(true);
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(Scripted::new([call, done])), components).await;
    let asked = questions_requested(&mut events).await;
    assert_eq!(asked.asks.shown_to(), Some(vec![ActorId::User(alice_of(&context))]));
    settled(&helper, ActorState::WaitingForUser).await;

    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .answer(
            asked.id,
            InquiryReply::Responses(vec![Response::Text { text: "hunter2".to_string() }]),
        )
        .await
        .expect("answered");
    answered(&mut events, agent).await;
    settled(&helper, ActorState::Idle).await;
    let stored =
        serde_json::to_string(&channel.stored_agent_channel_state(agent).await.unwrap()).unwrap();
    assert!(!stored.contains("hunter2"), "neither in the turn nor in the transcript");
    assert!(
        channel.whole_history().await.iter().all(|m| !format!("{m:?}").contains("hunter2")),
        "nor in the history"
    );
    running.abort();
}

#[tokio::test]
async fn ask_user_asks_whom_it_names_and_gives_the_model_the_answers() {
    use caelumora_domain::component::ComponentDescriptor;
    use caelumora_domain::message::MessageRole;
    use caelumora_domain::question::Response;
    use caelumora_domain::tool::ToolCall;

    let ask = |id: &str, whom: &str| Message {
        role: MessageRole::Assistant,
        tool_calls: vec![ToolCall {
            id: Some(id.to_string()),
            arguments: serde_json::json!({
                "questions": [{ "header": "Name", "question": "What should it be called?" }],
                "ask": [whom],
            }),
            ..make_tool_call("ask_user")
        }],
        content: None,
        ..make_message(MessageId::new())
    };
    let done = Message {
        role: MessageRole::Assistant,
        content: Some("Done.".to_string()),
        ..make_message(MessageId::new())
    };
    let components =
        ComponentConfig { component_nodes: vec![ComponentDescriptor::new("ask", ASK_USER_KIND)] };
    let model = Scripted::new([ask("1", "@carol"), ask("2", "@alice"), done]);
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(model), components).await;
    let line = ThreadId::line(channel.id());

    // Nobody called carol takes part: the first call is answered at
    // once, and the model asks alice.
    let asked = questions_requested(&mut events).await;
    assert_eq!(asked.asks.asked(), [ActorId::User(alice_of(&context))]);
    settled(&helper, ActorState::WaitingForUser).await;
    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .answer(
            asked.id,
            InquiryReply::Responses(vec![Response::Text { text: "Caelumora".to_string() }]),
        )
        .await
        .expect("answered");
    let said: Vec<_> =
        answered(&mut events, agent).await.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(said, ["Done."]);

    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    let results: Vec<_> =
        stored.record.transcript.messages(line).into_iter().flat_map(|m| m.tool_results).collect();
    let [unknown, answer] = results.as_slice() else { panic!("two calls: {results:?}") };
    assert_eq!(unknown.status, ToolResultStatus::InvalidArguments);
    assert!(
        unknown.content.contains("@carol"),
        "the model is told whom it named: {}",
        unknown.content
    );
    assert!(
        answer.content.contains("Caelumora") && answer.content.contains("alice"),
        "{}",
        answer.content
    );
    running.abort();
}

#[tokio::test]
async fn questions_nobody_asked_is_left_to_answer_go_unanswered_and_the_turn_goes_on() {
    let (call, done, components) = a_call_asking(false);
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(Scripted::new([call, done])), components).await;
    let line = ThreadId::line(channel.id());
    let asked = questions_requested(&mut events).await;
    settled(&helper, ActorState::WaitingForUser).await;
    let alice = ActorId::User(alice_of(&context));

    channel.remove_participant(&context, alice).await.expect("she may leave her channel");
    time::timeout(Duration::from_secs(5), async {
        while !matches!(
            events.recv().await.expect("the channel is running").event,
            ActorEvent::InquiryClosed { id, .. } if id == asked.id
        ) {}
    })
    .await
    .expect("the questions are closed");
    let said: Vec<_> =
        answered(&mut events, agent).await.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(said, ["Done."], "the turn goes on without the answers");
    let stored = channel.stored_agent_channel_state(agent).await.unwrap();
    let result = stored
        .record
        .transcript
        .messages(line)
        .into_iter()
        .flat_map(|m| m.tool_results)
        .next()
        .expect("the call is answered");
    assert_eq!(result.status, ToolResultStatus::NotExecuted);
    assert!(result.answers.is_none(), "unanswered, not declined by anyone");
    // Noted where it may stand: after the results, never between the call and them (issue 389).
    let entries: Vec<_> =
        stored.record.transcript.entries(line).map(|node| node.entry.clone()).collect();
    let results = entries
        .iter()
        .position(|e| matches!(e, TranscriptEntry::Message(m) if !m.tool_results.is_empty()))
        .expect("the results");
    let left = entries
        .iter()
        .position(|e| {
            matches!(
                e,
                TranscriptEntry::ParticipantLeft { participant, .. } if *participant == alice
            )
        })
        .expect("noted");
    assert!(left > results, "{entries:?}");
    running.abort();
}
