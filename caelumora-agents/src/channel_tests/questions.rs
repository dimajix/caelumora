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
use caelumora_domain::transcript::TranscriptEntry;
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
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_agent(Arc::new(Scripted::new([call, done])), components).await;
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
    time::timeout(Duration::from_secs(5), async {
        while !channel
            .stored_agent_channel_state(agent)
            .await
            .unwrap()
            .record
            .transcript
            .messages(line)
            .iter()
            .any(|m| m.content.as_deref() == Some("rather not"))
        {
            time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the message is heard after the turn");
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
