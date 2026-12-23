//! The external agent actor in a running channel: what it is given, how it answers, and the remote
//! tasks it keeps open.

use crate::external::testing::{register_remote, CallsRead, ScriptedExternalAgent};
use crate::library::ExternalAgentLibrary;
use anyhow::Result;
use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_body::library::AgentBodyLibrary;
use caelumora_agent_body::prompt::PromptProvider;
use caelumora_agent_body::prompt::{ContextError, Prompt};
use caelumora_agent_body::situation::Situation;
use caelumora_agent_body::testing::{
    register_first_only, register_no_secrets, retry_of_turn_rejected, run_again, shown_by,
    stop_and_wait, turn_given_up,
};
use caelumora_api::component::ComponentFacets;
use caelumora_api::component::ComponentKind;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::RetryRefused;
use caelumora_domain::actor::{ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::actor::{EventContext, RetryTarget};
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::{AgentChannelState, AgentId, Personality, PersonalityKind};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::testing::{founded, make_channel};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::channel::{Channel, ChannelId, HistoryAccess, Participant};
use caelumora_domain::component::testing::make_components;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::ContextItem;
use caelumora_domain::digest;
use caelumora_domain::external_agent::{OpenTaskState, TaskId};
use caelumora_domain::history::Takes;
use caelumora_domain::history::{Heard, Reader, EVERY_POSITION};
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session::testing::{bare_session, make_session};
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::testing::eventually;
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::user::UserId;
use caelumora_domain::work::TurnId;
use caelumora_domain::work::Work;
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::session::channel::testing::*;
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::session::channel::*;
use caelumora_kernel::session::procedure::participant::{LetGo, TakeIn};
use caelumora_kernel::session::testing::*;
use caelumora_kernel::testing::TestKernel;
use caelumora_security::AccessPolicy;
use caelumora_security::Policies;
use caelumora_security::SecurityContext;
use caelumora_store::testing::record_users;
use caelumora_store::testing::stored_agent;
use caelumora_store::Persistence;
use chrono::Utc;
use std::iter;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use tokio::sync::broadcast::Receiver;
use tokio::sync::Semaphore;
use tokio::time;

/// A running channel with alice and an external agent (issue 179) that
/// `remote` stands in for, after alice said "hello". The remote agent is
/// its personality's component, of a kind registered for the test.
async fn with_an_external_agent(remote: Arc<ScriptedExternalAgent>) -> Stuck {
    let channel = external_channel(remote, external_components(), |_, _| None)
        .await
        .expect("the external agent can be run");
    start(channel).await
}

/// The components of an external personality: the remote agent, of the
/// kind `external_channel` registers for it.
fn external_components() -> ComponentConfig {
    make_components(&[("remote", "test_remote")])
}

/// A channel of alice and an external agent with `components`, built but
/// not running - with the agent's state in it `stored`, as a restart
/// finds it.
/// What an agent of a channel `external_channel` builds hears first: its
/// own join, in the name of the channel's owner, alice, who has no name
/// here - recorded as the channel was founded, and read from its history as
/// the agent starts (issue 223), as a founder hears it live.
const FOUNDED: &str = "Channel notice:  added you to the channel.";

/// Where an agent stands in a channel `external_channel` builds once it
/// took in the joins of its founding, alice's and its own (issue 223).
fn after_founding() -> Heard {
    Heard::at(Position::new(2))
}

async fn external_channel(
    remote: Arc<ScriptedExternalAgent>,
    components: ComponentConfig,
    stored: impl FnOnce(AgentId, ChannelId) -> Option<AgentChannelState>,
) -> Result<(Arc<ChannelLoop>, SecurityContext, AgentId, UserId)> {
    // In whose name the remote agent is called, its policy sees (`called_as`).
    let access_policy: Arc<dyn AccessPolicy> = Arc::<CallsRead>::clone(&remote.read);
    let store = Persistence::in_memory(Policies::by_default_rules(access_policy));
    let personality =
        Personality { kind: PersonalityKind::External, components, ..make_personality("remote") };
    let (context, agent_id, alice) = alice_and_an_agent(&store, "hermes", personality).await;

    let components = move |registry: &mut ComponentRegistry| -> Result<(), RegisteredTwice> {
        register_remote(registry, "test_remote", remote)?;
        register_no_secrets(registry)?;
        register_asked(registry)?;
        register_first_only(registry)?;
        Ok(())
    };
    let kernel = TestKernel {
        store,
        components: Box::new(components),
        libraries: vec![Arc::new(AgentBodyLibrary), Arc::new(ExternalAgentLibrary)],
        ..Default::default()
    }
    .build();
    let mut channel = Channel {
        participants: vec![Participant::User(alice), Participant::Agent(agent_id)],
        security_attributes: SecurityAttributes::owned_by(ActorId::User(alice)),
        ..make_channel(SessionId::new(), "main")
    };
    kernel.entity_stores().channels.create(&SecurityContext::system(), &mut channel).await.unwrap();
    // Its participants' joins recorded, as if they had founded it (issue 420).
    kernel.state_store().put(channel.id, &mut founded(&channel)).await.unwrap();
    if let Some(mut stored) = stored(agent_id, channel.id) {
        kernel.state_store().put((agent_id, channel.id), &mut stored).await.unwrap();
    }
    // Stored too, so that a test can change it (issue 424): the document alone, of a session
    // that does not run - the channel runs outside one (`ChannelLoop::outside_a_session`), and
    // what its tests read of the session is its time zone (issue 486).
    let mut session = bare_session(channel.session_id);
    kernel.entity_stores().sessions.create(&SecurityContext::system(), &mut session).await.unwrap();
    let channel = ChannelLoop::outside_a_session(kernel, session, channel).await?;
    Ok((channel, context, agent_id, alice))
}

/// A prompt part that changes every time it is asked: how often it was, the first time 1.
#[derive(Debug, Default)]
struct AskedCount {
    asked: AtomicUsize,
}

#[async_trait::async_trait]
impl PromptProvider for AskedCount {
    async fn get_prompt(&self, _: &Situation<'_>) -> Result<Prompt, ContextError> {
        let asked = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        Ok(Prompt::from(format!("[Asked]\n{asked}")))
    }
}

/// Registers `AskedCount` as the kind `test_asked`.
fn register_asked(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new("test_asked").provides::<dyn PromptProvider>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn PromptProvider>(Arc::new(AskedCount::default()));
            Ok(facets)
        },
    )
}

/// Issue 223: an external agent that starts takes in what it missed from
/// its channel's history, as what it hears - without what it said itself.
#[tokio::test]
async fn an_external_agent_that_starts_takes_in_what_it_missed_without_its_own() {
    use caelumora_domain::message::MessageId;
    let remote = Arc::new(ScriptedExternalAgent::default());
    let (channel, context, agent, _) =
        external_channel(remote, external_components(), |_, _| None).await.unwrap();
    let line = ThreadId::line(channel.id());
    let message = |sender: ActorId, text: &str| Message {
        sender_id: sender,
        content: Some(text.to_string()),
        ..make_message(MessageId::new())
    };
    let said = |text: &str| message(context.initiator_id, text);
    let three = said("three");

    channel
        .record_said(vec![
            said("one"),
            message(ActorId::Agent(agent), "mine"),
            said("two"),
            three.clone(),
        ])
        .await;
    let state = channel.run_until(agent, |state| state.last_message == Some(three.id)).await;
    let kept: Vec<_> =
        state.record.transcript.messages(line).into_iter().map(|m| m.content.unwrap()).collect();
    assert_eq!(kept, ["one", "two", "three"], "what it missed, without its own");
}

#[tokio::test]
async fn an_external_agent_does_not_answer_again() {
    use crate::external::ExternalEvent;
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Message("Hello, alice.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let built = external_channel(Arc::clone(&remote), external_components(), |_, _| None)
        .await
        .expect("the external agent can be run");
    let Stuck { channel, context, agent, mut events, running, .. } = start(built).await;
    let answer = answered(&mut events, agent).await.pop().expect("an answer");

    channel.user_actor(alice_of(&context)).unwrap().request_retry(answer.id).await.expect("asked");
    let ActorEvent::RetryRefused { target, reason } =
        shown_by(&mut events, agent, "RetryRefused").await
    else {
        unreachable!()
    };
    assert_eq!(
        (target, reason),
        (RetryTarget::Message(answer.id), RetryRefused::Elsewhere),
        "the remote agent keeps what it was given"
    );
    running.abort();
}

/// Issue 602: an external agent keeps one remote state in its channel, and so takes part in one
/// thread of it alone: taken into a further thread, it is refused; mentioned there, it is not drawn
/// in, and whoever mentioned it is told so.
#[tokio::test]
async fn an_external_agent_is_not_taken_into_a_further_thread() {
    use caelumora_domain::channel::ThreadOrigin;
    use caelumora_domain::message::MessageId;
    use caelumora_kernel::session::channel::ChannelError;
    let remote = Arc::new(ScriptedExternalAgent::answering(Vec::new()));
    let Stuck { channel, context, agent, running, .. } = with_an_external_agent(remote).await;
    let origin = ThreadOrigin { thread: ThreadId::line(channel.id()), message: MessageId::new() };
    let thread =
        channel.open_thread_by_procedure(&context, ThreadSpec::new(origin)).await.expect("opened");
    let refused = channel
        .take_into_thread_by_procedure(&context, thread, ActorId::Agent(agent))
        .await
        .expect_err("one thread alone");
    assert!(
        matches!(
            refused.downcast_ref::<ChannelError>(),
            Some(ChannelError::InOneThreadAlone { .. })
        ),
        "{refused}"
    );

    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let word = Some("@hermes, in here?".to_string());
    actor.send_message(Some(thread), word, None, Vec::new()).await.expect("sent");
    let hermes = ActorId::Agent(agent);
    let told = |entry: &Envelope| match &entry.event {
        ActorEvent::NotDrawnIn { mentioned, .. } => *mentioned == [hermes],
        _ => false,
    };
    let entries = channel.history_once(|entries| entries.iter().any(told)).await;
    assert!(entries.iter().any(told), "she is told of it");
    let attended = channel.attendance(hermes).await;
    assert!(attended.iter().all(|at| at.thread != thread), "not drawn in");
    running.abort();
}

#[tokio::test]
async fn an_external_agent_s_answer_under_way_is_not_asked_for_again() {
    let remote = Arc::new(ScriptedExternalAgent::default());
    let Stuck { channel, context, agent, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    assert_eq!(channel.turn_of(ActorId::Agent(agent)), None, "it has no turn here to give up");
    retry_of_turn_rejected(&channel, alice_of(&context), agent, TurnId::new()).await;
    running.abort();
}

#[tokio::test]
async fn what_an_external_agents_perceive_processors_drop_is_kept_but_never_given() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![
        vec![Ok(ExternalEvent::Message("Hello, alice.".to_string())), Ok(ExternalEvent::Completed)],
        vec![Ok(ExternalEvent::Completed)],
    ]));
    let mut components = external_components();
    components.component_nodes.push(ComponentDescriptor::new("filter", "test_no_secrets"));
    let built = external_channel(Arc::clone(&remote), components, |_, _| None)
        .await
        .expect("the external agent can be run");
    let Stuck { channel, context, agent, mut events, running, .. } = start(built).await;
    answered(&mut events, agent).await;

    let alice = channel.user_actor(alice_of(&context)).unwrap();
    alice.send_message(None, Some("the secret is 42".to_string()), None, Vec::new()).await.unwrap();
    assert!(
        answered(&mut events, agent).await.is_empty(),
        "nothing new reached it, so it is not asked"
    );

    let contents =
        |messages: Vec<Message>| messages.into_iter().filter_map(|m| m.content).collect::<Vec<_>>();
    let seen = channel.visible_messages(ActorId::Agent(agent), Takes::Threads).await;
    assert_eq!(
        contents(seen.clone()),
        vec!["hello", "Hello, alice.", "the secret is 42"],
        "the channel's history holds all it was offered, and what it said"
    );
    let offered: Vec<MessageId> = seen.iter().map(|m| m.id).collect();
    let given = channel.agent_context(agent).await.in_transcript(&offered).await.expect("read");
    let given: Vec<Message> = seen.into_iter().filter(|m| given.contains(&m.id)).collect();
    assert_eq!(
        contents(given),
        vec!["hello"],
        "its transcript what it was given, on whichever branch"
    );
    assert_eq!(
        remote.sent.lock().unwrap().len(),
        1,
        "the secret was not given to the remote agent"
    );

    alice.send_message(None, Some("and now?".to_string()), None, Vec::new()).await.unwrap();
    answered(&mut events, agent).await;
    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[1].1.said.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        vec!["and now?"],
        "what was dropped is not offered again"
    );
    running.abort();
}

fn task(id: &str) -> TaskId {
    TaskId(id.to_string())
}

/// What the remote agent was given in the call `answer` came of: the
/// context recorded with it in the state of `agent` in `channel` (issue 205).
async fn given_for(channel: &ChannelLoop, agent: AgentId, answer: &Message) -> Vec<String> {
    let seen = channel.agent_context(agent).await;
    seen.context_of(answer.id)
        .await
        .expect("recorded with the answer")
        .items
        .into_iter()
        .filter_map(|item| match item {
            ContextItem::Conversation { message } => message.content,
            ContextItem::Prompt { .. } => None,
        })
        .collect()
}

#[tokio::test]
async fn an_external_agent_is_given_what_was_said_since_it_was_last_asked_and_answers_in_the_channel(
) {
    use crate::external::{ExternalEvent, Said};
    use caelumora_domain::context::{ModelProfile, SenderFormat};
    use caelumora_domain::external_agent::ConversationId;

    let conversation = ConversationId("c-1".to_string());
    // Told who said what, by the handle (issue 135).
    let marking = ModelProfile { sender_format: SenderFormat::Prefix, ..ModelProfile::default() };
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![
            vec![
                Ok(ExternalEvent::Conversation(conversation.clone())),
                Ok(ExternalEvent::Started(task("t-1"))),
                Ok(ExternalEvent::Partial("Hel".to_string())),
                Ok(ExternalEvent::Message("Hello, alice.".to_string())),
                Ok(ExternalEvent::Completed),
            ],
            vec![
                Ok(ExternalEvent::Started(task("t-2"))),
                Ok(ExternalEvent::Message("Fine.".to_string())),
                Ok(ExternalEvent::Completed),
            ],
        ])
        .marking(marking),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let line = ThreadId::line(channel.id());

    let first = answered(&mut events, agent).await;
    assert_eq!(first.len(), 1);
    assert_eq!(
        first[0].content.as_deref(),
        Some("Hello, alice."),
        "the whole message replaces its pieces"
    );
    assert_eq!(first[0].sender_id, ActorId::Agent(agent));
    assert_eq!(
        channel.whole_history().await.last().map(|m| m.id),
        Some(first[0].id),
        "in the channel's history"
    );

    let alice = channel.user_actor(alice_of(&context)).unwrap();
    alice.send_message(None, Some("How are you?".to_string()), None, Vec::new()).await.unwrap();
    let second = answered(&mut events, agent).await;
    assert_eq!(second[0].content.as_deref(), Some("Fine."));

    let sent = remote.sent.lock().unwrap().clone();
    let said = |text: &str| Said { sender: "alice".to_string(), text: text.to_string() };
    assert_eq!(sent[0].0, None, "the remote agent opens the conversation");
    let founded = Said { sender: String::new(), text: FOUNDED.to_string() };
    assert_eq!(
        sent[0].1.said,
        vec![founded, said("@alice: hello")],
        "marked with its sender, as the component's profile says"
    );
    assert_eq!(sent[1].0, Some(conversation.clone()), "and keeps it");
    assert_eq!(
        sent[1].1.said,
        vec![said("@alice: How are you?")],
        "only what it has not heard, not its own answer"
    );

    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(state.remote.conversation, Some(conversation));
    assert!(state.remote.open_tasks.is_empty(), "both tasks ended");
    let seen = channel.visible_messages(ActorId::Agent(agent), Takes::Threads).await;
    let kept: Vec<_> = seen.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(
        kept,
        vec!["hello", "Hello, alice.", "How are you?", "Fine."],
        "what it heard and what it answered, in the channel's history"
    );
    let offered: Vec<MessageId> = seen.iter().map(|m| m.id).collect();
    let passed_on = channel.agent_context(agent).await.in_transcript(&offered).await.expect("read");
    let given: Vec<_> =
        seen.into_iter().filter(|m| passed_on.contains(&m.id)).filter_map(|m| m.content).collect();
    assert_eq!(
        given,
        vec!["hello", "How are you?"],
        "what the remote agent was given, on whichever branch"
    );
    assert!(
        state.record.transcript.messages(line).is_empty(),
        "all of it sent: nothing to give next"
    );
    // The context of each answer is what was given in its call (issue 205).
    assert_eq!(
        given_for(&channel, agent, &first[0]).await,
        [FOUNDED, "@alice: hello"],
        "as it was given, marked"
    );
    assert_eq!(
        given_for(&channel, agent, &second[0]).await,
        ["@alice: How are you?"],
        "not what it was given before"
    );
    running.abort();
}

/// Issue 557: what a delegate gives an external agent to read is passed on to its remote agent as
/// given to it, its giver named, and asks it to respond.
#[tokio::test]
async fn an_external_agent_is_given_what_a_delegate_gives_it_to_read_and_answers() {
    use crate::external::ExternalEvent;
    use caelumora_domain::chain::Position;
    use caelumora_domain::channel::{
        Brief, BriefStage, Delegation, GivenBack, Outcome, ThreadId, Word,
    };
    use std::collections::VecDeque;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![
        vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::Message("Hello, alice.".to_string())),
            Ok(ExternalEvent::Completed),
        ],
        vec![
            Ok(ExternalEvent::Started(task("t-2"))),
            Ok(ExternalEvent::Message("Found it.".to_string())),
            Ok(ExternalEvent::Completed),
        ],
    ]));
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    answered(&mut events, agent).await;

    let alice = ActorId::User(alice_of(&context));
    let line = ThreadId::line(channel.id());
    let brief = Message {
        sender_id: alice,
        sender_name: "alice".to_string(),
        content: Some("Look this up.".to_string()),
        ..make_message(MessageId::new())
    };
    // What it is given back of: the brief, by the message carrying its call (issue 690).
    let calling_message = MessageId::new();
    let back = Some(GivenBack { calling_message, outcome: Outcome::Answered });
    let given = |thread| {
        let context = EventContext {
            sender_id: ActorId::Delegate(thread),
            initiator_id: alice,
            thread_id: line,
            ..channel.event_context()
        };
        let message = brief;
        let given = ActorEvent::GivenToRead { recipient: ActorId::Agent(agent), message, back };
        vec![Envelope::new(context, given)]
    };
    // Delegated by the agent to alice, as far as its delegate goes: alice's answer comes back.
    let briefed = Brief {
        message: Message::new(Classification::CHANNEL_DEFAULT),
        calling_message,
        stage: BriefStage::Given { at: Position::START },
    };
    let delegation = Delegation {
        giver: ActorId::Agent(agent),
        recipient: alice,
        initiator: alice,
        briefs: VecDeque::from([briefed]),
        word: Word::NotDue,
        briefed_in: None,
    };
    channel.forge_delegate(delegation, given).await;
    let second = answered(&mut events, agent).await;
    assert_eq!(second[0].content.as_deref(), Some("Found it."), "asked, it answers");

    let sent = remote.sent.lock().unwrap().clone();
    let texts: Vec<_> = sent[1].1.said.iter().map(|said| said.text.clone()).collect();
    assert!(
        matches!(
            texts.as_slice(),
            [given] if given.contains("gave you this to read") && given.contains("Look this up.")
        ),
        "given to it, its giver named: {texts:?}"
    );
    running.abort();
}

/// Where its profile says so, an agent is given when the messages of others
/// were written, in its session's time zone as its turn begins, and the
/// context of its answer tells them so after the time zone changed (issue
/// 424).
#[tokio::test]
async fn an_agent_is_given_the_times_of_messages_in_its_sessions_time_zone_as_its_turn_began() {
    use crate::external::{ExternalEvent, Said};
    use caelumora_domain::context::{ModelProfile, SenderFormat};
    use caelumora_domain::value::time_zone::TimeZone;

    let marking = ModelProfile {
        sender_format: SenderFormat::Prefix,
        message_times: true,
        ..ModelProfile::default()
    };
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![
            vec![
                Ok(ExternalEvent::Started(task("t-1"))),
                Ok(ExternalEvent::Message("Hello.".to_string())),
                Ok(ExternalEvent::Completed),
            ],
            vec![
                Ok(ExternalEvent::Started(task("t-2"))),
                Ok(ExternalEvent::Message("Fine.".to_string())),
                Ok(ExternalEvent::Completed),
            ],
        ])
        .marking(marking),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let first = answered(&mut events, agent).await;

    let berlin = TimeZone::new("Europe/Berlin").unwrap();
    let session = channel.session_controller_of();
    session.set_time_zone(&SecurityContext::system(), Some(berlin.as_str())).await.unwrap();
    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .send_message(None, Some("How are you?".to_string()), None, Vec::new())
        .await
        .unwrap();
    let second = answered(&mut events, agent).await;

    let seen = channel.visible_messages(ActorId::User(alice_of(&context)), Takes::Channel).await;
    let at = |text: &str| {
        seen.iter().find(|m| m.content.as_deref() == Some(text)).expect("said").timestamp
    };
    let (hello, how) = (TimeZone::UTC.format(at("hello")), berlin.format(at("How are you?")));
    let sent = remote.sent.lock().unwrap().clone();
    let said = |text: String| Said { sender: "alice".to_string(), text };
    let founded = Said { sender: String::new(), text: FOUNDED.to_string() };
    assert_eq!(
        sent[0].1.said,
        vec![founded, said(format!("@alice ({hello}): hello"))],
        "in UTC while the session names no time zone"
    );
    assert_eq!(
        sent[1].1.said,
        vec![said(format!("@alice ({how}): How are you?"))],
        "in the session's, once it names one"
    );

    session.set_time_zone(&SecurityContext::system(), Some("Asia/Tokyo")).await.unwrap();
    assert_eq!(
        given_for(&channel, agent, &first[0]).await,
        [FOUNDED.to_string(), format!("@alice ({hello}): hello")],
        "told as it was given, whatever the session's is now"
    );
    assert_eq!(
        given_for(&channel, agent, &second[0]).await,
        [format!("@alice ({how}): How are you?")]
    );
    running.abort();
}

/// A message the remote agent was given that is modified or taken back
/// is told to it with its next call, at its place, in the name of its
/// author (issue 236) - and is part of what that call's answer was given.
#[tokio::test]
async fn an_external_agent_tells_its_remote_agent_of_a_message_it_was_given_that_was_modified_or_taken_back(
) {
    use crate::external::{ExternalEvent, Said};
    use caelumora_domain::context::{ModelProfile, SenderFormat};
    use caelumora_domain::external_agent::ConversationId;

    let marking = ModelProfile { sender_format: SenderFormat::Prefix, ..ModelProfile::default() };
    let answer = |text: &str| {
        vec![Ok(ExternalEvent::Message(text.to_string())), Ok(ExternalEvent::Completed)]
    };
    let mut first = vec![Ok(ExternalEvent::Conversation(ConversationId("c-1".to_string())))];
    first.extend(answer("Hello."));
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![first, answer("Fine."), answer("Bye.")])
            .marking(marking),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    answered(&mut events, agent).await;
    let alice = channel.user_actor(alice_of(&context)).unwrap();
    let id_of = |history: Vec<Message>, text: &str| {
        history
            .into_iter()
            .find(|m| m.content.as_deref() == Some(text))
            .map(|m| m.id)
            .expect("said")
    };

    alice
        .modify_message(
            id_of(channel.whole_history().await, "hello"),
            Some("hello, corrected".to_string()),
            None,
            Vec::new(),
        )
        .await
        .unwrap();
    alice.send_message(None, Some("And?".to_string()), None, Vec::new()).await.unwrap();
    let second = answered(&mut events, agent).await;
    alice.revoke_message(id_of(channel.whole_history().await, "And?")).await.unwrap();
    alice.send_message(None, Some("Well?".to_string()), None, Vec::new()).await.unwrap();
    answered(&mut events, agent).await;

    let sent = remote.sent.lock().unwrap().clone();
    let said = |text: &str| Said { sender: "alice".to_string(), text: text.to_string() };
    assert_eq!(
        sent[1].1.said,
        vec![
            said("@alice: [changed an earlier message \"hello\"; it now reads:] hello, corrected"),
            said("@alice: And?")
        ],
        "told before what was said since"
    );
    assert_eq!(
        sent[2].1.said,
        vec![
            said("@alice: [took back an earlier message \"And?\"; it no longer stands.]"),
            said("@alice: Well?")
        ]
    );
    assert_eq!(
        given_for(&channel, agent, &second[0]).await,
        [
            "@alice: [changed an earlier message \"hello\"; it now reads:] hello, corrected",
            "@alice: And?"
        ],
        "what its answer was given, word for word"
    );
    assert!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .iter()
            .all(|m| m.notice_of.is_none()),
        "a notice is never in the channel's history"
    );
    running.abort();
}

/// An external agent tells where it stands as an agent run here does (issues 243, 667): working
/// from as its answer starts until after it ends.
#[tokio::test]
async fn an_external_agent_tells_that_it_works_while_it_answers() {
    use crate::external::ExternalEvent;
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::Message("Hello, alice.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let Stuck { mut events, agent, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let told = time::timeout(Duration::from_secs(5), async {
        let mut told = Vec::new();
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                // Where it starts, before anything was asked of it.
                ActorEvent::StateChanged(ActorState::Idle) if told.is_empty() => {}
                ActorEvent::StateChanged(ActorState::Idle) => {
                    told.push("Idle");
                    break told;
                }
                ActorEvent::StateChanged(state) => {
                    told.push(if state == ActorState::Planning { "Planning" } else { "other" })
                }
                ActorEvent::ResponseStarted { .. } => told.push("ResponseStarted"),
                ActorEvent::TurnFinished { .. } => told.push("TurnFinished"),
                _ => {}
            }
        }
    })
    .await
    .expect("it answers and is idle again");
    // Where it stands told after what the move did, as by an agent run here (issue 667).
    assert_eq!(told, ["ResponseStarted", "Planning", "TurnFinished", "Idle"]);
    running.abort();
}

/// Issue 645: an external agent carries out no operation a person invokes - it has no turns of a
/// call and no tools: a person's line naming it is refused, saying so.
#[tokio::test]
async fn an_external_agent_offers_a_person_no_operation() {
    use caelumora_api::command::CommandError;
    use caelumora_kernel::session::channel::testing::as_command_error;
    let remote = Arc::new(ScriptedExternalAgent::answering(Vec::new()));
    let Stuck { channel, context, running, .. } = with_an_external_agent(remote).await;
    let actor = channel.user_actor(alice_of(&context)).unwrap();
    let refused = actor.execute_command(None, "mark @hermes once").await.expect_err("refused");
    assert!(
        matches!(
            as_command_error(&refused),
            CommandError::InvalidArguments { command, reason }
                if command == "mark" && reason.contains("@hermes carries out no operation")
        ),
        "{refused}"
    );
    let refused = actor.execute_command(None, "mark once @hermes").await.expect_err("refused");
    assert!(
        matches!(as_command_error(&refused), CommandError::InvalidArguments { .. }),
        "the words before its handle may be an operation: {refused}"
    );
    for line in ["@hermes mark", "Mark @hermes"] {
        let unknown = actor.execute_command(None, line).await.expect_err("refused");
        assert!(
            matches!(as_command_error(&unknown), CommandError::Unknown(_)),
            "the words before its handle are no operation: {unknown}"
        );
    }
    for line in ["mark once", "mark @all once", "mark @channel"] {
        let unnamed = actor.execute_command(None, line).await.expect_err("refused");
        assert!(
            matches!(as_command_error(&unnamed), CommandError::Unknown(name) if name == "mark"),
            "a line that names no one agent is unknown: {unnamed}"
        );
    }
    running.abort();
}

#[tokio::test]
async fn an_external_agent_s_answer_carries_the_turn_its_start_announced() {
    use crate::external::ExternalEvent;
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::Partial("Hel".to_string())),
        Ok(ExternalEvent::Message("Hello, alice.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let Stuck { channel, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;

    let (started, partial, answer) = time::timeout(Duration::from_secs(5), async {
        let (mut started, mut partial) = (None, None);
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                ActorEvent::ResponseStarted { turn_id } => started = Some(turn_id),
                ActorEvent::PartialMessageGenerated(m) => partial = m.turn_id,
                ActorEvent::TurnFinished { messages, .. } => break (started, partial, messages),
                _ => {}
            }
        }
    })
    .await
    .expect("it answers");
    let started = started.expect("its answer announced itself");
    assert_eq!(partial, Some(started), "what it streams is of the turn");
    assert_eq!(
        answer.iter().map(|m| m.turn_id).collect::<Vec<_>>(),
        [Some(started)],
        "and what it answers"
    );
    assert_eq!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .last()
            .and_then(|m| m.turn_id),
        Some(started),
        "recorded so in the channel's history"
    );
    running.abort();
}

#[tokio::test]
async fn an_external_agent_asked_several_times_while_it_answers_is_called_once_after_it() {
    use crate::external::{ExternalEvent, Said};

    let answer = |id: &str, text: &str| {
        vec![
            Ok(ExternalEvent::Started(task(id))),
            Ok(ExternalEvent::Message(text.to_string())),
            Ok(ExternalEvent::Completed),
        ]
    };
    let gate = Arc::new(Semaphore::new(0));
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![
            answer("t-1", "First."),
            answer("t-2", "Second."),
            answer("t-3", "Third."),
        ])
        .gated(Arc::clone(&gate)),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    eventually(Duration::from_secs(5), "the remote agent is asked about hello", async || {
        (!remote.sent.lock().unwrap().is_empty()).then_some(())
    })
    .await;

    // Three messages, each asking the agent, while the remote one works.
    let alice = alice_of(&context);
    let queued = ["one", "two", "three"];
    for text in queued {
        channel
            .user_actor(alice)
            .unwrap()
            .send_message(None, Some(text.to_string()), None, Vec::new())
            .await
            .expect("taken while it answers");
    }
    time::timeout(Duration::from_secs(5), async {
        let mut said = 0;
        while said < queued.len() {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id == ActorId::User(alice)
                && matches!(envelope.event, ActorEvent::CompleteMessageGenerated(_))
            {
                said += 1;
            }
        }
    })
    .await
    .expect("the messages are said in the channel");
    gate.add_permits(3);

    let said = |messages: Vec<Message>| {
        messages.iter().filter_map(|m| m.content.clone()).collect::<Vec<_>>()
    };
    assert_eq!(said(answered(&mut events, agent).await), ["First."]);
    assert_eq!(
        said(answered(&mut events, agent).await),
        ["Second."],
        "one call answers what was queued"
    );

    // Nothing is left to answer: told something new, the agent asks the
    // remote one about it, not about something stale.
    channel
        .user_actor(alice)
        .unwrap()
        .send_message(None, Some("four".to_string()), None, Vec::new())
        .await
        .expect("sent");
    assert_eq!(said(answered(&mut events, agent).await), ["Third."]);
    let sent: Vec<Vec<Said>> =
        remote.sent.lock().unwrap().iter().map(|(_, message)| message.said.clone()).collect();
    let texts = |said: &[Said]| said.iter().map(|s| s.text.clone()).collect::<Vec<_>>();
    assert_eq!(sent.len(), 3, "one call per batch");
    assert_eq!(texts(&sent[1]), queued, "given all that was queued, at once");
    assert_eq!(texts(&sent[2]), ["four"]);
    running.abort();
}

#[tokio::test]
async fn an_external_agent_that_fails_or_cannot_be_reached_fails_its_answer_and_goes_on() {
    use crate::external::{ExternalAgentError, ExternalEvent};

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![
        vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::Failed("out of coffee".to_string())),
        ],
        vec![Err(ExternalAgentError::Connection {
            endpoint: "https://agent.example".to_string(),
            reason: "refused".to_string(),
        })],
    ]));
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(remote).await;

    let failed = turn_given_up(&mut events, agent).await;
    assert!(failed.contains("hermes could not answer: out of coffee"), "{failed}");

    let alice = channel.user_actor(alice_of(&context)).unwrap();
    alice.send_message(None, Some("Still there?".to_string()), None, Vec::new()).await.unwrap();
    let unreachable = turn_given_up(&mut events, agent).await;
    assert!(
        unreachable.contains("cannot reach the external agent at https://agent.example"),
        "{unreachable}"
    );
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "the failed task ended");
    running.abort();
}

#[tokio::test]
async fn what_an_external_agent_could_not_send_is_sent_with_its_next_call() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Message("Back again.".to_string())),
            Ok(ExternalEvent::Completed),
        ]])
        .unreachable_for(1),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let unreachable = turn_given_up(&mut events, agent).await;
    assert!(unreachable.contains("cannot reach the external agent"), "{unreachable}");

    let alice = channel.user_actor(alice_of(&context)).unwrap();
    alice.send_message(None, Some("Still there?".to_string()), None, Vec::new()).await.unwrap();
    answered(&mut events, agent).await;
    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1.said.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        [FOUNDED, "hello", "Still there?"],
        "nothing lost, nothing twice"
    );
    running.abort();
}

/// The components of an external personality with prompt parts (issue
/// 204): a fixed one, and one that changes every time it is asked.
fn external_components_with_prompts() -> ComponentConfig {
    let mut components = external_components();
    let mut frame = ComponentDescriptor::new("frame", "system_prompt");
    frame.params =
        serde_json::json!({ "prompt": "[Frame]\nBe brief.", "position": "before_turn_input" });
    components.component_nodes.push(frame);
    components.component_nodes.push(ComponentDescriptor::new("asked", "test_asked"));
    components
}

#[tokio::test]
async fn an_external_agent_is_given_its_prompt_parts_first_and_again_only_when_they_change() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![
        vec![Ok(ExternalEvent::Message("Hello, alice.".to_string())), Ok(ExternalEvent::Completed)],
        vec![Ok(ExternalEvent::Message("Fine.".to_string())), Ok(ExternalEvent::Completed)],
    ]));
    let built =
        external_channel(Arc::clone(&remote), external_components_with_prompts(), |_, _| None)
            .await
            .expect("the external agent can be run");
    let Stuck { channel, context, agent, mut events, running, .. } = start(built).await;
    let first = answered(&mut events, agent).await;
    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .send_message(None, Some("How are you?".to_string()), None, Vec::new())
        .await
        .unwrap();
    answered(&mut events, agent).await;

    let sent = remote.sent.lock().unwrap().clone();
    let prompts = &sent[0].1.prompts;
    assert_eq!(
        prompts,
        &["[Frame]\nBe brief.", "[Asked]\n1"],
        "first, in the order of the configuration, whatever their position"
    );
    assert_eq!(sent[1].1.prompts, ["[Asked]\n2"], "again only what changed");

    // What it was given is the context of its answer (issue 205).
    let seen = channel.agent_context(agent).await;
    let items = seen.context_of(first[0].id).await.expect("recorded with the answer").items;
    let given_prompts: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            ContextItem::Prompt { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(given_prompts, [prompts[0].as_str(), prompts[1].as_str()]);
    running.abort();
}

/// An external agent with `FirstOnly`, its part as `rules`.
fn external_components_with_rules() -> ComponentConfig {
    let mut components = external_components();
    components.component_nodes.push(ComponentDescriptor::new("rules", "test_first_only"));
    components
}

#[tokio::test]
async fn a_part_given_that_holds_nothing_any_more_is_withdrawn_once() {
    use crate::external::ExternalEvent;

    let answer =
        || vec![Ok(ExternalEvent::Message("Fine.".to_string())), Ok(ExternalEvent::Completed)];
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![answer(), answer(), answer()]));
    let built =
        external_channel(Arc::clone(&remote), external_components_with_rules(), |_, _| None)
            .await
            .expect("the external agent can be run");
    let Stuck { channel, context, agent, mut events, running, .. } = start(built).await;
    answered(&mut events, agent).await;
    for text in ["How are you?", "Still there?"] {
        channel
            .user_actor(alice_of(&context))
            .unwrap()
            .send_message(None, Some(text.to_string()), None, Vec::new())
            .await
            .unwrap();
        answered(&mut events, agent).await;
    }

    let sent = remote.sent.lock().unwrap().clone();
    let prompts: Vec<_> = sent.iter().map(|(_, outbound)| outbound.prompts.clone()).collect();
    assert_eq!(
        prompts,
        [vec!["[Rules]\nBe brief.".to_string()], vec!["[Rules]\nNo longer.".to_string()], vec![]],
        "the part, then its withdrawal, then nothing"
    );
    running.abort();
}

#[tokio::test]
async fn a_part_a_failed_send_did_not_give_is_not_given_once_it_holds_nothing() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Message("Back again.".to_string())),
            Ok(ExternalEvent::Completed),
        ]])
        .unreachable_for(1),
    );
    let built =
        external_channel(Arc::clone(&remote), external_components_with_rules(), |_, _| None)
            .await
            .expect("the external agent can be run");
    let Stuck { channel, context, agent, mut events, running, .. } = start(built).await;
    turn_given_up(&mut events, agent).await;

    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .send_message(None, Some("Still there?".to_string()), None, Vec::new())
        .await
        .unwrap();
    answered(&mut events, agent).await;
    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].1.prompts.is_empty(),
        "neither what no longer holds nor its withdrawal: it never had it: {:?}",
        sent[0].1.prompts
    );
    running.abort();
}

#[tokio::test]
async fn after_a_restart_an_external_agent_is_given_only_the_prompt_parts_it_was_not_given() {
    use crate::external::ExternalEvent;
    use caelumora_domain::external_agent::ConversationId;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Message("Hello again.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    // Before the restart it was given the frame, and a part that changed since.
    let mut stored = AgentChannelState::default();
    stored.remote.converse_in(ConversationId("c-1".to_string()));
    stored.remote.give("frame".to_string(), digest::prompt("[Frame]\nBe brief."));
    stored.remote.give("asked".to_string(), digest::prompt("[Asked]\n0"));
    stored.heard = after_founding();
    let built =
        external_channel(Arc::clone(&remote), external_components_with_prompts(), |_, _| {
            Some(stored)
        })
        .await
        .expect("the external agent can be run");
    let Stuck { agent, mut events, running, .. } = start(built).await;
    answered(&mut events, agent).await;

    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(
        sent[0].1.prompts,
        ["[Asked]\n1"],
        "what it has is not given again, what changed is"
    );
    running.abort();
}

#[tokio::test]
async fn the_prompt_parts_an_external_agent_could_not_send_are_sent_with_its_next_call() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Message("Back again.".to_string())),
            Ok(ExternalEvent::Completed),
        ]])
        .unreachable_for(1),
    );
    let built =
        external_channel(Arc::clone(&remote), external_components_with_prompts(), |_, _| None)
            .await
            .expect("the external agent can be run");
    let Stuck { channel, context, agent, mut events, running, .. } = start(built).await;
    turn_given_up(&mut events, agent).await;

    channel
        .user_actor(alice_of(&context))
        .unwrap()
        .send_message(None, Some("Still there?".to_string()), None, Vec::new())
        .await
        .unwrap();
    answered(&mut events, agent).await;
    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.prompts.len(), 2, "not lost with the send that failed");
    running.abort();
}

#[tokio::test]
async fn after_a_restart_an_external_agent_sends_what_it_heard_but_had_not_sent() {
    use crate::external::ExternalEvent;

    let said = |text: &str| Message {
        sender_name: "bob".to_string(),
        content: Some(text.to_string()),
        ..make_message(MessageId::new())
    };
    let stored = |_: AgentId, channel: ChannelId| {
        let line = ThreadId::line(channel);
        let mut stored = AgentChannel::default();
        stored.record_heard(line, vec![said("sent before")]);
        stored.start_anew(line);
        stored.record_heard(line, vec![said("heard, then the crash")]);
        stored.catch_up_to(after_founding());
        Some(stored.state().clone())
    };
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Message("Noted.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let built = external_channel(Arc::clone(&remote), external_components(), stored).await.unwrap();
    let Stuck { agent, mut events, running, .. } = start(built).await;

    answered(&mut events, agent).await;
    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(
        sent[0].1.said.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["heard, then the crash", "hello"]
    );
    running.abort();
}

#[tokio::test]
async fn a_cancel_ends_the_answer_of_an_external_agent_and_its_remote_task() {
    use crate::external::ExternalEvent;

    // The remote agent takes the task on and then works on it for ever.
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::Partial("Let me think".to_string())),
    ]]));
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_external_agent(Arc::clone(&remote)).await;
    settled(&helper, ActorState::Planning).await;
    time::sleep(Duration::from_millis(50)).await;

    channel.cancel(&context, None).await.expect("permitted");
    let ended = answered(&mut events, agent).await;
    assert_eq!(
        ended.first().and_then(|m| m.content.as_deref()),
        Some("Let me think"),
        "what came so far"
    );
    settled(&helper, ActorState::Idle).await;
    assert_eq!(
        remote.cancelled.lock().unwrap().as_slice(),
        &[task("t-1")],
        "the remote task is cancelled too"
    );
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty());
    running.abort();
}

/// Issue 591: a cancel ends an open task that works between requests as it ends one under way:
/// the remote task cancelled, and what came of it so far said as the end of the turn whose answer
/// was deferred to it - the agent named as one that had something to end -, also right as the
/// answer was deferred, before the task is followed again.
#[tokio::test]
async fn a_cancel_ends_an_open_task_between_requests_and_says_what_came_so_far() {
    use crate::external::{ExternalAgentError, ExternalEvent};
    use caelumora_domain::work::TurnId;

    // The answer breaks off; followed again, the task works on for ever, saying nothing.
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::Partial("Let me".to_string())),
            Err(ExternalAgentError::Connection {
                endpoint: "https://agent.example".to_string(),
                reason: "reset".to_string(),
            }),
        ]])
        .resuming(vec![Vec::new()]),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let deferred = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if let ActorEvent::TurnFinished { turn_id, deferred: true, .. } = envelope.event {
                break turn_id;
            }
        }
    })
    .await
    .expect("the answer deferred");

    let ended = channel.cancel(&context, None).await.expect("permitted");
    assert_eq!(ended, ["hermes"], "it had something to end");
    let end = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            if let ActorEvent::TurnFinished { turn_id, messages, .. } = envelope.event {
                break (turn_id, messages);
            }
        }
    })
    .await
    .expect("the task's end said");
    let (turn, said): (TurnId, Vec<Message>) = end;
    assert_eq!(turn, deferred, "as the end of the turn whose answer was deferred");
    let content = said.first().and_then(|m| m.content.as_deref());
    assert_eq!(content, Some("Let me"), "what came so far");
    assert_eq!(remote.cancelled.lock().unwrap().as_slice(), &[task("t-1")], "cancelled there");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "and forgotten");
    running.abort();
}

/// Issue 591: lowering the channel gives an open task up that works between requests, as one under
/// way: the remote task cancelled, nothing of it said, the turn whose answer was deferred given up
/// as lowered.
#[tokio::test]
async fn lowering_the_channel_gives_up_an_open_task_between_requests() {
    use crate::external::{ExternalAgentError, ExternalEvent};
    use caelumora_domain::confidentiality::Confidentiality;

    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::Partial("Let me".to_string())),
            Err(ExternalAgentError::Connection {
                endpoint: "https://agent.example".to_string(),
                reason: "reset".to_string(),
            }),
        ]])
        .resuming(vec![Vec::new()]),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    assert!(answered(&mut events, agent).await.is_empty(), "the answer deferred");

    channel
        .reclassify_by_procedure(&context, Classification::general(Confidentiality::Public))
        .await
        .expect("permitted");
    let told = turn_given_up(&mut events, agent).await;
    assert!(told.contains("lowered"), "{told}");
    assert_eq!(remote.cancelled.lock().unwrap().as_slice(), &[task("t-1")], "cancelled there");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "and forgotten");
    assert!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .iter()
            .all(|m| m.sender_id != ActorId::Agent(agent)),
        "nothing of it is said"
    );
    running.abort();
}

/// Issue 591: a cancel leaves an open task that asked back: it is under way no longer, and waits
/// for the next request.
#[tokio::test]
async fn a_cancel_leaves_an_open_task_that_asked_back() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::InputRequired("Which one?".to_string())),
    ]]));
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let asked = answered(&mut events, agent).await;
    assert_eq!(asked[0].content.as_deref(), Some("Which one?"), "it asks back");
    settled(&helper, ActorState::Idle).await;

    let ended = channel.cancel(&context, None).await.expect("permitted");
    assert!(ended.is_empty(), "nothing to end: {ended:?}");
    time::sleep(Duration::from_millis(50)).await;
    assert!(remote.cancelled.lock().unwrap().is_empty(), "not cancelled there");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(state.remote.asking(), Some(&task("t-1")), "it still asks back");
    running.abort();
}

#[tokio::test]
async fn an_external_agent_removed_while_it_answers_cancels_its_task_and_gives_its_answer_up() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![Ok(
        ExternalEvent::Started(task("t-1")),
    )]]));
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_external_agent(Arc::clone(&remote)).await;
    settled(&helper, ActorState::Planning).await;
    time::sleep(Duration::from_millis(50)).await;

    channel.remove_participant(&context, ActorId::Agent(agent)).await.expect("permitted");
    eventually(Duration::from_secs(5), "the remote task is cancelled", async || {
        (!remote.cancelled.lock().unwrap().is_empty()).then_some(())
    })
    .await;
    // It says so, as an agent does (issue 262), and answers nothing.
    let farewell = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                ActorEvent::TurnGivenUp { reason, .. } => break reason,
                ActorEvent::TurnFinished { .. } => panic!("a stopped agent answers nothing"),
                _ => {}
            }
        }
    })
    .await
    .expect("the agent tells the channel it gave its answer up");
    assert_eq!(farewell, GivenUpReason::Left);
    running.abort();
}

/// What a deleted channel does with its actors before it aborts its
/// task (`SessionLoop::remove_channel`, issue 187): an external agent
/// has cancelled the remote task it followed by the time `end_actors`
/// returns, and every actor - the approver too - ended by itself.
#[tokio::test]
async fn a_deleted_channel_waits_for_its_external_agent_to_cancel_its_open_task() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::InputRequired("Which city?".to_string())),
    ]]));
    let Stuck { channel, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    answered(&mut events, agent).await;

    let leaving = Instant::now();
    channel.leave_all_actors().await;
    assert!(leaving.elapsed() < STOP_GRACE, "every actor ended by itself");
    assert_eq!(
        *remote.cancelled.lock().unwrap(),
        vec![task("t-1")],
        "the open task is cancelled before the channel is aborted"
    );
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "and that is stored");
    while let Ok(envelope) = events.try_recv() {
        let given_up = matches!(envelope.event, ActorEvent::TurnGivenUp { .. });
        assert!(
            !(given_up && envelope.context.sender_id == ActorId::Agent(agent)),
            "its turn ended with the question, which was its answer: nothing is given up (issue 659)"
        );
    }
    // Then its task is aborted, as deleting the channel does (issue 593).
    running.abort();
}

/// Issue 659: an external agent removed from its channel while the task its answer was deferred to
/// still works cancels the task and gives that turn up, as it leaves.
#[tokio::test]
async fn an_external_agent_removed_while_its_deferred_task_works_gives_its_turn_up() {
    use crate::external::{ExternalAgentError, ExternalEvent};

    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Err(ExternalAgentError::Connection {
                endpoint: "https://agent.example".to_string(),
                reason: "reset".to_string(),
            }),
        ]])
        .resuming(vec![vec![Ok(ExternalEvent::Message("Still at it. ".to_string()))]]),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let from_agent = |envelope: &Envelope| envelope.context.sender_id == ActorId::Agent(agent);
    let deferred = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if let ActorEvent::TurnFinished { turn_id, deferred: true, .. } = envelope.event {
                if from_agent(&envelope) {
                    break turn_id;
                }
            }
        }
    })
    .await
    .expect("its answer deferred to its task");

    channel.remove_participant(&context, ActorId::Agent(agent)).await.expect("permitted");
    let given_up = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if let ActorEvent::TurnGivenUp { turn_id, reason } = envelope.event.clone() {
                if from_agent(&envelope) {
                    break (turn_id, reason);
                }
            }
        }
    })
    .await
    .expect("the turn is given up as it leaves");
    assert_eq!(given_up, (deferred, GivenUpReason::Left), "the deferred turn, as it left");
    assert_eq!(*remote.cancelled.lock().unwrap(), [task("t-1")], "its task cancelled");
    running.abort();
}

/// A channel that merely stops keeps its external agent's open task
/// (issue 377): nothing is cancelled, and the task stays stored, to be
/// followed again when the channel runs again.
#[tokio::test]
async fn a_stopped_channel_keeps_its_external_agents_open_task() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::InputRequired("Which city?".to_string())),
    ]]));
    let Stuck { channel, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    answered(&mut events, agent).await;

    stop_and_wait(&channel, running).await;
    assert!(remote.cancelled.lock().unwrap().is_empty(), "nothing is cancelled");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(
        state.remote.open_tasks.iter().map(|t| t.task.clone()).collect::<Vec<_>>(),
        [task("t-1")],
        "the task stays stored"
    );
}

/// Stopped while it answers (issue 377), an external agent leaves the
/// answer to its remote task: nothing is cancelled, nothing given up, and
/// what came so far is said with the rest once the task ends - followed
/// again when the channel runs again.
#[tokio::test]
async fn an_external_agent_stopped_while_it_answers_says_the_answer_when_its_channel_runs_again() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::Message("Let me think. ".to_string())),
        ]])
        .resuming(vec![vec![
            Ok(ExternalEvent::Message("Found it.".to_string())),
            Ok(ExternalEvent::Completed),
        ]]),
    );
    let Stuck { channel, agent, helper, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    settled(&helper, ActorState::Planning).await;
    time::sleep(Duration::from_millis(50)).await;

    stop_and_wait(&channel, running).await;
    assert!(remote.cancelled.lock().unwrap().is_empty(), "the remote task is not cancelled");
    while let Ok(envelope) = events.try_recv() {
        let ended = matches!(
            envelope.event,
            ActorEvent::TurnGivenUp { .. } | ActorEvent::TurnFinished { .. }
        );
        assert!(
            !(envelope.context.sender_id == ActorId::Agent(agent) && ended),
            "the answer does not end now: {:?}",
            envelope.event
        );
    }
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(
        state.remote.open_tasks.iter().map(|t| t.task.clone()).collect::<Vec<_>>(),
        [task("t-1")],
        "the task stays stored"
    );

    let (_restarted, mut events, running) = run_again(&channel).await;
    let said: Vec<_> =
        answered(&mut events, agent).await.iter().filter_map(|m| m.content.clone()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("Let me think.") && said[0].contains("Found it."),
        "what came before the stop, with the rest: {said:?}"
    );
    assert!(remote.cancelled.lock().unwrap().is_empty());
    running.abort();
}

/// Issue 659: an external agent let go from its channel and taken in again while its session did
/// not run takes part in a new membership: as it starts again it gives the task up as it leaves,
/// the remote agent asked to cancel it and the turn given up, rather than follow it again.
#[tokio::test]
async fn an_external_agent_taken_in_again_while_stopped_gives_its_task_up_as_it_starts() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::Message("Let me think. ".to_string())),
    ]]));
    let components = {
        let remote = Arc::clone(&remote);
        move |registry: &mut ComponentRegistry| register_remote(registry, "test_remote", remote)
    };
    let kernel = TestKernel {
        components: Box::new(components),
        libraries: vec![Arc::new(AgentBodyLibrary), Arc::new(ExternalAgentLibrary)],
        ..Default::default()
    }
    .build();
    let alice = make_user("alice");
    let mut participants = record_users(kernel.entity_stores(), &[&alice]).await;
    let hermes = stored_agent(
        kernel.entity_stores(),
        "hermes",
        Personality {
            kind: PersonalityKind::External,
            components: make_components(&[("remote", "test_remote")]),
            ..make_personality("remote")
        },
        ActorId::User(alice.id),
    )
    .await;
    let context = SecurityContext::new(ActorId::User(alice.id));
    participants.push(Participant::Agent(hermes.id));
    let session =
        create(&kernel, &context, Session { participants, ..make_session("away", alice.id) });
    let session = session.await.unwrap();
    let agent = ActorId::Agent(hermes.id);
    let channel =
        session.create_channel(&context, spec("talk", vec![ActorId::User(alice.id), agent]));
    let channel = channel.await.unwrap();
    let said = Some("hello".to_string());
    channel.user_actor(alice.id).unwrap().send_message(None, said, None, Vec::new()).await.unwrap();
    settled(&channel.actor_of(agent).unwrap(), ActorState::Planning).await;
    time::sleep(Duration::from_millis(50)).await;
    let (id, talk) = (session.id(), channel.id());
    drop((session, channel));
    kernel.stop_session(&context, id).await.unwrap();

    let procedures = kernel.procedures();
    procedures.run(LetGo::removed(&context, id, agent, Some(talk))).await.unwrap();
    procedures
        .run(TakeIn::added(&context, id, agent, Some((talk, HistoryAccess::All))))
        .await
        .unwrap();
    kernel.open_session(&context, id).await.unwrap();

    eventually(Duration::from_secs(5), "the remote task is cancelled as it starts", async || {
        (!remote.cancelled.lock().unwrap().is_empty()).then_some(())
    })
    .await;
    assert_eq!(*remote.cancelled.lock().unwrap(), [task("t-1")], "the task of before");
    let stored = kernel.state_store().get((hermes.id, talk)).await.unwrap();
    let stored: AgentChannelState = stored.unwrap_or_default();
    assert!(stored.remote.open_tasks.is_empty(), "forgotten, not followed again");
    let history = kernel.history_store().entries(talk, &Reader::Channel, EVERY_POSITION).await;
    let given_up = history.unwrap().into_iter().find_map(|node| match node.entry.envelope.event {
        ActorEvent::TurnGivenUp { reason, .. } if node.entry.sender == agent => Some(reason),
        _ => None,
    });
    assert_eq!(given_up, Some(GivenUpReason::Left), "its turn given up, as it left");
    kernel.stop_session(&context, id).await.unwrap();
}

#[tokio::test]
async fn an_external_agent_that_asked_back_is_answered_within_the_same_task() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![
        vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::InputRequired("Which city?".to_string())),
        ],
        vec![
            Ok(ExternalEvent::Message("Sunny in Bonn.".to_string())),
            Ok(ExternalEvent::Completed),
        ],
    ]));
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;

    let question = answered(&mut events, agent).await;
    assert_eq!(question[0].content.as_deref(), Some("Which city?"), "the question is the answer");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(
        state.remote.open_tasks.iter().map(|t| (t.task.clone(), t.state)).collect::<Vec<_>>(),
        vec![(task("t-1"), OpenTaskState::InputRequired)]
    );

    let alice = channel.user_actor(alice_of(&context)).unwrap();
    alice.send_message(None, Some("Bonn".to_string()), None, Vec::new()).await.unwrap();
    let answer = answered(&mut events, agent).await;
    assert_eq!(answer[0].content.as_deref(), Some("Sunny in Bonn."));
    assert_eq!(
        remote.sent.lock().unwrap()[1].1.answers,
        Some(task("t-1")),
        "the reply continues the task that asked"
    );
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "and it ended");
    assert_eq!(
        given_for(&channel, agent, &question[0]).await,
        [FOUNDED, "hello"],
        "the question back came of the first call"
    );
    assert_eq!(
        given_for(&channel, agent, &answer[0]).await,
        ["Bonn"],
        "the answer of the call that answered it (issue 205)"
    );
    running.abort();
}

#[tokio::test]
async fn a_task_taken_up_again_is_done_as_the_call_that_took_it_up_though_the_remote_agent_does_not_tell_it(
) {
    use crate::external::{ExternalAgentError, ExternalEvent};

    // The answer to the question comes without the task told again,
    // and breaks off; re-attached, the task finishes (issue 213).
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![
            vec![
                Ok(ExternalEvent::Started(task("t-1"))),
                Ok(ExternalEvent::InputRequired("Which city?".to_string())),
            ],
            vec![
                Ok(ExternalEvent::Partial("Sun".to_string())),
                Err(ExternalAgentError::Connection {
                    endpoint: "https://agent.example".to_string(),
                    reason: "reset".to_string(),
                }),
            ],
        ])
        .resuming(vec![vec![
            Ok(ExternalEvent::Message("Sunny in Bonn.".to_string())),
            Ok(ExternalEvent::Completed),
        ]]),
    );
    let Stuck { channel, context, agent, mut events, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    answered(&mut events, agent).await;

    let alice = channel.user_actor(alice_of(&context)).unwrap();
    alice.send_message(None, Some("Bonn".to_string()), None, Vec::new()).await.unwrap();
    let (request, said) = time::timeout(Duration::from_secs(5), async {
        let mut answers = Vec::new();
        while answers.len() < 2 {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            if let ActorEvent::TurnFinished { messages, .. } = envelope.event {
                answers.push((envelope.context, messages));
            }
        }
        (answers.remove(0), answers.remove(0))
    })
    .await
    .expect("answered with nothing, and said unasked");
    assert!(request.1.is_empty(), "the answer broke off: the task goes on");
    assert_eq!(said.1[0].content.as_deref(), Some("Sunny in Bonn."));
    assert_eq!(
        said.0.span_id, request.0.span_id,
        "in the span of the request that took it up, not the first one"
    );
    assert_eq!(
        given_for(&channel, agent, &said.1[0]).await,
        ["Bonn"],
        "with what the call that took it up was given"
    );
    running.abort();
}

#[tokio::test]
async fn an_external_personality_that_names_no_remote_agent_cannot_be_run() {
    let remote = Arc::new(ScriptedExternalAgent::default());
    let refused = external_channel(remote, Default::default(), |_, _| None)
        .await
        .expect_err("nothing to reach");
    let message = format!("{refused:#}");
    assert!(
        message.contains("no component provides ExternalAgent, and it has no default"),
        "{message}"
    );
}

#[tokio::test]
async fn an_open_task_whose_answer_broke_off_is_followed_and_its_end_said_unasked() {
    use crate::external::{ExternalAgentError, ExternalEvent};

    // The connection breaks while the remote agent works; re-attached,
    // it finishes.
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Err(ExternalAgentError::Connection {
                endpoint: "https://agent.example".to_string(),
                reason: "reset".to_string(),
            }),
        ]])
        .resuming(vec![vec![
            Ok(ExternalEvent::Message("Here it is.".to_string())),
            Ok(ExternalEvent::Completed),
        ]]),
    );
    let Stuck { channel, agent, mut events, running, .. } = with_an_external_agent(remote).await;

    assert!(
        answered(&mut events, agent).await.is_empty(),
        "the request is answered with nothing: the task has not failed, it goes on (issue 195)"
    );
    let mut woke = false;
    let said = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                ActorEvent::WakeupRequested => woke = true,
                ActorEvent::TurnFinished { messages, .. } => break messages,
                _ => {}
            }
        }
    })
    .await
    .expect("said without being asked");
    assert!(!woke, "nobody is woken for it: sleeping agents hear it all the same (issue 199)");
    assert_eq!(said[0].content.as_deref(), Some("Here it is."));
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "the task ended");
    assert_eq!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .last()
            .and_then(|m| m.content.clone())
            .as_deref(),
        Some("Here it is."),
        "recorded as said"
    );
    assert_eq!(
        given_for(&channel, agent, &said[0]).await,
        [FOUNDED, "hello"],
        "with what the call that began the task was given (issue 205)"
    );
    running.abort();
}

/// Issue 591: the answer to a request whose task outlives it is deferred, and the task's end ends
/// the same turn - with what came of it, or with nothing said if nothing did -, so that whoever
/// waits for the answer is not left waiting; it continues the answer to the request, in its span
/// and as far from the last user's message (issue 45).
#[tokio::test]
async fn a_request_whose_task_outlives_it_defers_its_answer_to_the_tasks_end() {
    use crate::external::{ExternalAgentError, ExternalEvent};
    use caelumora_domain::work::TurnId;

    let finished = [
        vec![Ok(ExternalEvent::Message("Here it is.".to_string())), Ok(ExternalEvent::Completed)],
        vec![Ok(ExternalEvent::Completed)],
    ];
    for (resumed, said) in finished.into_iter().zip([Some("Here it is."), None]) {
        let remote = Arc::new(
            ScriptedExternalAgent::answering(vec![vec![
                Ok(ExternalEvent::Started(task("t-1"))),
                Err(ExternalAgentError::Connection {
                    endpoint: "https://agent.example".to_string(),
                    reason: "reset".to_string(),
                }),
            ]])
            .resuming(vec![resumed]),
        );
        let Stuck { agent, mut events, running, .. } = with_an_external_agent(remote).await;

        let ends = time::timeout(Duration::from_secs(5), async {
            let mut ends: Vec<(TurnId, Vec<Message>, bool, EventContext)> = Vec::new();
            while ends.len() < 2 {
                let envelope = events.recv().await.expect("the channel is running");
                if envelope.context.sender_id != ActorId::Agent(agent) {
                    continue;
                }
                if let ActorEvent::TurnFinished { turn_id, messages, deferred } = envelope.event {
                    ends.push((turn_id, messages, deferred, envelope.context));
                }
            }
            ends
        })
        .await
        .expect("the request answered, and its task's end said");
        let (request, task_end) = (&ends[0], &ends[1]);
        assert_eq!(task_end.3.span_id, request.3.span_id, "in the span of the request");
        assert_eq!(task_end.3.agent_hops, request.3.agent_hops, "as far from the user's message");
        assert!(request.1.is_empty() && request.2, "the request's answer deferred: {said:?}");
        assert_eq!(task_end.0, request.0, "the task's end ends the same turn: {said:?}");
        assert!(!task_end.2, "and is no longer deferred: {said:?}");
        let content = task_end.1.first().and_then(|m| m.content.as_deref());
        assert_eq!(content, said, "with what came of it");
        running.abort();
    }
}

/// Issue 591: an open task whose following breaks off, or that cannot be followed, is followed
/// again after a pause, within the same run, and its end said; one its remote agent does not know -
/// as it is followed, or as it is asked to be - is given up as failed, as the turn whose answer was
/// deferred to it.
#[tokio::test]
async fn an_open_task_whose_following_broke_off_is_followed_again_or_given_up_if_unknown() {
    use crate::external::{ExternalAgentError, ExternalEvent};

    let broken = || ExternalAgentError::Connection {
        endpoint: "https://agent.example".to_string(),
        reason: "reset".to_string(),
    };
    let unknown =
        || ExternalAgentError::UnknownTask { endpoint: "https://agent.example".to_string() };
    let request = || vec![Ok(ExternalEvent::Started(task("t-1"))), Err(broken())];
    let ends = || {
        vec![Ok(ExternalEvent::Message("Here it is.".to_string())), Ok(ExternalEvent::Completed)]
    };
    let remote = || ScriptedExternalAgent::answering(vec![request()]);

    let broke_off = remote().resuming(vec![vec![Err(broken())], ends()]);
    let refused = remote().failing_to_resume(vec![broken()]).resuming(vec![ends()]);
    for (remote, how) in [(broke_off, "its following broke off"), (refused, "it was refused")] {
        let remote = Arc::new(remote);
        let Stuck { agent, mut events, running, .. } =
            with_an_external_agent(Arc::clone(&remote)).await;
        assert!(answered(&mut events, agent).await.is_empty(), "the answer deferred: {how}");
        let said = answered(&mut events, agent).await;
        assert_eq!(said[0].content.as_deref(), Some("Here it is."), "followed again: {how}");
        let resumed = remote.called_as().iter().filter(|(call, _)| *call == "resume").count();
        assert_eq!(resumed, 2, "followed twice in the same run: {how}");
        running.abort();
    }

    let in_its_stream = remote().resuming(vec![vec![Err(unknown())]]);
    let as_asked = remote().failing_to_resume(vec![unknown()]);
    for (remote, how) in [(in_its_stream, "in its stream"), (as_asked, "as asked")] {
        let Stuck { channel, agent, mut events, running, .. } =
            with_an_external_agent(Arc::new(remote)).await;
        let ends = time::timeout(Duration::from_secs(5), async {
            let mut ends = Vec::new();
            while ends.len() < 2 {
                let envelope = events.recv().await.expect("the channel is running");
                if envelope.context.sender_id != ActorId::Agent(agent) {
                    continue;
                }
                match envelope.event {
                    ActorEvent::TurnFinished { turn_id, deferred, .. } => {
                        ends.push((turn_id, None, deferred));
                    }
                    ActorEvent::TurnGivenUp { turn_id, reason } => {
                        ends.push((turn_id, Some(reason), false));
                    }
                    _ => {}
                }
            }
            ends
        })
        .await
        .expect("the request answered, and its task given up");
        assert!(ends[0].2, "the answer deferred: {how}");
        assert_eq!(ends[1].0, ends[0].0, "the turn whose answer was deferred ends: {how}");
        assert!(
            matches!(
                &ends[1].1,
                Some(GivenUpReason::Failed { message }) if message.contains("no longer knows")
            ),
            "given up as failed, {how}: {:?}",
            ends[1].1
        );
        let state = channel.stored_agent_channel_state(agent).await.unwrap();
        assert!(state.remote.open_tasks.is_empty(), "and forgotten: {how}");
        running.abort();
    }
}

#[tokio::test]
async fn an_answer_that_broke_off_is_said_once_in_full_when_its_task_ends() {
    use crate::external::{ExternalAgentError, ExternalEvent};

    let broken = || {
        vec![
            Ok(ExternalEvent::Started(task("t-1"))),
            Ok(ExternalEvent::Partial("Here ".to_string())),
            Ok(ExternalEvent::Partial("it".to_string())),
            Err(ExternalAgentError::Connection {
                endpoint: "https://agent.example".to_string(),
                reason: "reset".to_string(),
            }),
        ]
    };
    // Re-attached, one remote agent gives the whole result again (as
    // A2A's GetTask does), the other only what is new.
    for (resumed, expected) in [
        (
            vec![
                Ok(ExternalEvent::Message("Here it is.".to_string())),
                Ok(ExternalEvent::Completed),
            ],
            "Here it is.",
        ),
        (
            vec![Ok(ExternalEvent::Message("is.".to_string())), Ok(ExternalEvent::Completed)],
            "Here it\n\nis.",
        ),
    ] {
        let remote =
            Arc::new(ScriptedExternalAgent::answering(vec![broken()]).resuming(vec![resumed]));
        let Stuck { channel, agent, mut events, running, .. } =
            with_an_external_agent(remote).await;

        assert!(answered(&mut events, agent).await.is_empty(), "nothing is said cut off");
        let said = answered(&mut events, agent).await;
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].content.as_deref(), Some(expected), "said once, in full");
        let own: Vec<_> = channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .into_iter()
            .filter(|m| m.sender_id == ActorId::Agent(agent))
            .filter_map(|m| m.content)
            .collect();
        assert_eq!(own, vec![expected.to_string()], "and recorded once");
        running.abort();
    }
}

#[tokio::test]
async fn an_external_agent_answers_as_what_it_was_given_whatever_it_declares() {
    use crate::external::ExternalEvent;

    // It declares to bring in nothing that is not public; it was told
    // what is internal.
    let remote = Arc::new(
        ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Partial("He".to_string())),
            Ok(ExternalEvent::Message("Hello, alice.".to_string())),
            Ok(ExternalEvent::Completed),
        ]])
        .declaring(Classification::PUBLIC),
    );
    let Stuck { mut events, agent, running, .. } = with_an_external_agent(remote).await;

    let mut partials = Vec::new();
    let answer = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            match envelope.event {
                ActorEvent::PartialMessageGenerated(m) => partials.push(m.classification),
                ActorEvent::TurnFinished { messages, .. } => break messages,
                _ => {}
            }
        }
    })
    .await
    .expect("the agent answers");
    assert_eq!(
        answer[0].classification,
        Classification::CHANNEL_DEFAULT,
        "what it was given, not what it declares"
    );
    assert_eq!(partials, [Classification::CHANNEL_DEFAULT], "its pieces too");
    running.abort();
}

#[tokio::test]
async fn a_task_is_stored_as_soon_as_it_is_begun() {
    use crate::external::ExternalEvent;

    // The remote agent takes the request on, and is still at work.
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![Ok(
        ExternalEvent::Started(task("t-1")),
    )]]));
    let Stuck { channel, context, agent, running, .. } =
        with_an_external_agent(Arc::clone(&remote)).await;
    let line = ThreadId::line(channel.id());
    let alice = alice_of(&context);

    let state = eventually(
        Duration::from_secs(5),
        "stored before the task ends, as a crash would find it",
        async || {
            let state = channel.stored_agent_channel_state(agent).await.unwrap();
            (!state.remote.open_tasks.is_empty()).then_some(state)
        },
    )
    .await;
    assert_eq!(
        state.remote.open_tasks.iter().map(|t| (t.task.clone(), t.state)).collect::<Vec<_>>(),
        vec![(task("t-1"), OpenTaskState::Working)]
    );
    assert!(
        state.record.transcript.messages(line).is_empty(),
        "what it was given for it is sent: a restart gives nothing twice"
    );
    let work = state.remote.work_of(&task("t-1")).expect("with the work it is");
    assert!(work.context.transcript.is_some(), "with what it was given for it");
    let sent = remote.sent.lock().unwrap().clone();
    assert_eq!(
        sent[0].1.said.last().map(|s| s.text.as_str()),
        Some("hello"),
        "which was sent, after who joined: a branch no head reaches is the store's (issue 602)"
    );
    let sent_as = remote.called_as()[0].1.clone();
    assert_eq!(
        (sent_as.caller_id, sent_as.principal_id, sent_as.initiator_id),
        (ActorId::Agent(agent), ActorId::User(alice), work.initiator()),
        "in the agent's name, with its owner's rights, for whoever began the request"
    );
    assert_eq!(
        work.event_context.sender_id,
        ActorId::Agent(agent),
        "the request's envelope, continued in the agent's name"
    );
    assert_eq!(
        work.classification,
        Classification::CHANNEL_DEFAULT,
        "bound by the channel as it began"
    );
    running.abort();
}

#[tokio::test]
async fn after_a_restart_an_open_task_is_followed_again_and_one_that_asked_back_waits() {
    use crate::external::ExternalEvent;
    use caelumora_domain::external_agent::{OpenTask, RemoteState};

    let stored = AgentChannelState {
        remote: RemoteState {
            open_tasks: vec![
                OpenTask {
                    task: task("t-working"),
                    since: Utc::now(),
                    state: OpenTaskState::Working,
                    unsaid: None,
                    work: None,
                },
                OpenTask {
                    task: task("t-asking"),
                    since: Utc::now(),
                    state: OpenTaskState::InputRequired,
                    unsaid: None,
                    work: None,
                },
            ],
            ..RemoteState::default()
        },
        ..AgentChannelState::default()
    };
    let remote = Arc::new(ScriptedExternalAgent::default().resuming(vec![vec![
        Ok(ExternalEvent::Message("Finished while you were away.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let (channel, _, agent, owner) =
        external_channel(Arc::clone(&remote), external_components(), |_, _| Some(stored))
            .await
            .unwrap();
    let mut events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });

    let said = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel is running");
            if envelope.context.sender_id != ActorId::Agent(agent) {
                continue;
            }
            if let ActorEvent::CompleteMessageGenerated(message) = envelope.event {
                break message;
            }
        }
    })
    .await
    .expect("the agent speaks");
    assert_eq!(
        said.content.as_deref(),
        Some("Finished while you were away."),
        "what it did meanwhile, unasked"
    );
    assert!(said.turn_id.is_none(), "of no turn: answered by itself (issue 258)");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(
        state.remote.open_tasks.iter().map(|t| t.task.clone()).collect::<Vec<_>>(),
        vec![task("t-asking")],
        "the one that asked back waits for the next request"
    );
    assert!(remote.sent.lock().unwrap().is_empty(), "nothing was sent to it");
    let called_as: Vec<_> = remote
        .called_as()
        .iter()
        .map(|(call, security)| {
            (*call, security.initiator_id, security.owner_id, security.principal_id)
        })
        .collect();
    assert_eq!(called_as, [("resume", ActorId::Agent(agent), ActorId::User(owner), ActorId::User(owner))], "a task stored without its contexts is followed as the agent itself, on its own initiative and its owner's behalf (issue 341)");
    running.abort();
}

#[tokio::test]
async fn an_open_task_is_followed_and_told_of_in_the_contexts_of_the_request_that_began_it() {
    use crate::external::ExternalEvent;
    use caelumora_domain::external_agent::{OpenTask, RemoteState};

    let bob = ActorId::User(UserId::new());
    // Bob's request, answered by the agent - continued in its name.
    let request =
        EventContext::new(SessionId::default(), ChannelId::default(), bob, "bob".to_string());
    let begun = request.clone();
    let stored = move |agent, channel| {
        let hermes = ActorId::Agent(agent);
        Some(AgentChannelState {
            remote: RemoteState {
                open_tasks: vec![OpenTask {
                    task: task("t-1"),
                    since: Utc::now(),
                    state: OpenTaskState::Working,
                    unsaid: None,
                    work: Some(Work::new(
                        EventContext {
                            span_id: begun.span_id,
                            ..EventContext::new(SessionId::default(), channel, bob, "bob")
                        }
                        .next(hermes, "hermes".to_string()),
                        None,
                        Classification::CHANNEL_DEFAULT,
                        Default::default(),
                    )),
                }],
                ..RemoteState::default()
            },
            ..AgentChannelState::default()
        })
    };
    let remote = Arc::new(ScriptedExternalAgent::default().resuming(vec![vec![
        Ok(ExternalEvent::Message("Done for bob.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let (channel, _, agent, _) =
        external_channel(Arc::clone(&remote), external_components(), stored).await.unwrap();
    let mut events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });

    let told = time::timeout(Duration::from_secs(5), async {
        loop {
            let envelope = events.recv().await.expect("the channel runs");
            if envelope.context.sender_id == ActorId::Agent(agent)
                && matches!(envelope.event, ActorEvent::CompleteMessageGenerated(_))
            {
                return envelope;
            }
        }
    })
    .await
    .expect("what came of the task is said");
    assert_eq!(told.context.initiator_id, bob, "said on bob's request");
    assert_eq!(told.context.span_id, request.span_id, "in its span");
    let called_as: Vec<_> =
        remote.called_as().iter().map(|(call, security)| (*call, security.initiator_id)).collect();
    assert_eq!(called_as, [("resume", bob)], "followed in bob's name, as it was begun");
    running.abort();
}

/// The state of external agent `agent` in `channel` with one task `standing` so, begun while its
/// channel was confidential - above the channel as it is now - in its own name.
fn begun_above(
    agent: AgentId,
    channel: ChannelId,
    open: &str,
    standing: OpenTaskState,
) -> AgentChannelState {
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::external_agent::{OpenTask, RemoteState};
    let own = ActorId::Agent(agent);
    let work = Work::new(
        EventContext::new(SessionId::default(), channel, own, "hermes".to_string()),
        None,
        Classification::general(Confidentiality::Confidential),
        Default::default(),
    );
    AgentChannelState {
        remote: RemoteState {
            open_tasks: vec![OpenTask {
                task: task(open),
                since: Utc::now(),
                state: standing,
                unsaid: None,
                work: Some(work),
            }],
            ..RemoteState::default()
        },
        ..AgentChannelState::default()
    }
}

#[tokio::test]
async fn lowering_the_channel_gives_up_an_external_agents_answer_under_way() {
    use crate::external::ExternalEvent;
    use caelumora_domain::confidentiality::Confidentiality;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Started(task("t-1"))),
        Ok(ExternalEvent::Partial("Let me think".to_string())),
    ]]));
    let Stuck { channel, context, agent, helper, mut events, running } =
        with_an_external_agent(Arc::clone(&remote)).await;
    settled(&helper, ActorState::Planning).await;
    time::sleep(Duration::from_millis(50)).await;

    channel
        .reclassify_by_procedure(&context, Classification::general(Confidentiality::Public))
        .await
        .expect("permitted");
    let told = turn_given_up(&mut events, agent).await;
    assert!(told.contains("lowered"), "{told}");
    settled(&helper, ActorState::Idle).await;
    assert_eq!(
        remote.cancelled.lock().unwrap().as_slice(),
        &[task("t-1")],
        "the remote task is cancelled"
    );
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "and forgotten");
    assert!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .iter()
            .all(|m| m.sender_id != ActorId::Agent(agent)),
        "nothing of the answer is recorded"
    );
    running.abort();
}

#[tokio::test]
async fn a_task_begun_before_its_channel_was_lowered_is_given_up_instead_of_followed() {
    let remote = Arc::new(ScriptedExternalAgent::default());
    let (channel, _, agent, _) =
        external_channel(Arc::clone(&remote), external_components(), |agent, channel| {
            Some(begun_above(agent, channel, "t-1", OpenTaskState::Working))
        })
        .await
        .unwrap();
    let mut events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });

    let told = turn_given_up(&mut events, agent).await;
    assert!(told.contains("lowered"), "{told}");
    let calls: Vec<&str> = remote.called_as().iter().map(|(call, _)| *call).collect();
    assert_eq!(calls, ["cancel"], "cancelled, not followed");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "and forgotten");
    running.abort();
}

#[tokio::test]
async fn a_task_that_asked_back_before_its_channel_was_lowered_is_not_taken_up() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::answering(vec![vec![
        Ok(ExternalEvent::Message("Hello.".to_string())),
        Ok(ExternalEvent::Completed),
    ]]));
    let built = external_channel(Arc::clone(&remote), external_components(), |agent, channel| {
        Some(begun_above(agent, channel, "t-1", OpenTaskState::InputRequired))
    })
    .await
    .unwrap();
    let Stuck { mut events, agent, running, .. } = start(built).await;

    answered(&mut events, agent).await;
    assert_eq!(
        remote.cancelled.lock().unwrap().as_slice(),
        &[task("t-1")],
        "the task that asked back is cancelled"
    );
    assert_eq!(remote.sent.lock().unwrap()[0].1.answers, None, "and the request begins a new one");
    running.abort();
}

/// The state of an external agent with one task working, as a restart
/// finds it.
fn working_on(open: &str) -> AgentChannelState {
    use caelumora_domain::external_agent::{OpenTask, RemoteState};
    AgentChannelState {
        remote: RemoteState {
            open_tasks: vec![OpenTask {
                task: task(open),
                since: Utc::now(),
                state: OpenTaskState::Working,
                unsaid: None,
                work: None,
            }],
            ..RemoteState::default()
        },
        ..AgentChannelState::default()
    }
}

/// Whether `agent` said anything - a message or an answer - among the
/// events published so far.
fn said_anything(events: &mut Receiver<Envelope>, agent: AgentId) -> bool {
    iter::from_fn(|| events.try_recv().ok()).any(|envelope| {
        envelope.context.sender_id == ActorId::Agent(agent)
            && matches!(
                envelope.event,
                ActorEvent::CompleteMessageGenerated(_) | ActorEvent::TurnFinished { .. }
            )
    })
}

#[tokio::test]
async fn a_followed_task_that_fails_says_so_and_keeps_nothing_of_what_came_before() {
    use crate::external::ExternalEvent;

    let remote = Arc::new(ScriptedExternalAgent::default().resuming(vec![vec![
        Ok(ExternalEvent::Message("Half of it".to_string())),
        Ok(ExternalEvent::Failed("out of coffee".to_string())),
    ]]));
    let (channel, _, agent, _) =
        external_channel(remote, external_components(), |_, _| Some(working_on("t-1")))
            .await
            .unwrap();
    let mut events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });

    let failed = turn_given_up(&mut events, agent).await;
    assert!(failed.contains("hermes could not finish: out of coffee"), "{failed}");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert!(state.remote.open_tasks.is_empty(), "the failed task ended");
    assert!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .iter()
            .all(|m| m.sender_id != ActorId::Agent(agent)),
        "nothing the channel never saw is recorded as said"
    );
    running.abort();
}

#[tokio::test]
async fn a_followed_task_whose_stream_breaks_says_nothing_and_stays_open() {
    use crate::external::{ExternalAgentError, ExternalEvent};

    let remote = Arc::new(ScriptedExternalAgent::default().resuming(vec![vec![
        Ok(ExternalEvent::Message("Half of it".to_string())),
        Err(ExternalAgentError::Connection {
            endpoint: "https://agent.example".to_string(),
            reason: "reset".to_string(),
        }),
    ]]));
    let (channel, _, agent, _) =
        external_channel(remote, external_components(), |_, _| Some(working_on("t-1")))
            .await
            .unwrap();
    let mut events = channel.observe();
    let running = tokio::spawn({
        let channel = Arc::clone(&channel);
        async move { channel.run().await }
    });
    time::sleep(Duration::from_millis(200)).await;

    assert!(!said_anything(&mut events, agent), "no half answer is published");
    let state = channel.stored_agent_channel_state(agent).await.unwrap();
    assert_eq!(
        state.remote.open_tasks.iter().map(|t| (t.task.clone(), t.state)).collect::<Vec<_>>(),
        vec![(task("t-1"), OpenTaskState::Working)],
        "left open, to be followed again"
    );
    assert!(
        channel
            .visible_messages(ActorId::Agent(agent), Takes::Threads)
            .await
            .iter()
            .all(|m| m.sender_id != ActorId::Agent(agent)),
        "nothing is recorded as said"
    );
    running.abort();
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn an_external_agent_is_told_who_is_in_its_channel_and_who_joined_or_left_since() {
    use crate::external::ExternalEvent;

    let answer = |text: &str| {
        vec![Ok(ExternalEvent::Message(text.to_string())), Ok(ExternalEvent::Completed)]
    };
    let remote = Arc::new(ScriptedExternalAgent::answering(vec![
        answer("Hello."),
        answer("Hi, bob."),
        answer("Back."),
    ]));
    let store = Persistence::in_memory(Policies::permitting_all());
    let components = {
        let remote = Arc::clone(&remote);
        move |registry: &mut ComponentRegistry| register_remote(registry, "test_remote", remote)
    };
    let kernel = TestKernel {
        store: store.clone(),
        components: Box::new(components),
        libraries: vec![Arc::new(AgentBodyLibrary), Arc::new(ExternalAgentLibrary)],
        ..Default::default()
    }
    .build();

    let (alice, bob) = (make_user("alice"), make_user("bob"));
    let participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
    let hermes = stored_agent(
        kernel.entity_stores(),
        "hermes",
        Personality {
            kind: PersonalityKind::External,
            components: make_components(&[
                ("remote", "test_remote"),
                ("participants", "channel_participants"),
            ]),
            ..make_personality("remote")
        },
        ActorId::User(alice.id),
    )
    .await;

    let alice_ctx = SecurityContext::new(ActorId::User(alice.id));
    let mut session = make_session("roster", UserId::new());
    session.participants = participants;
    session.participants.push(Participant::Agent(hermes.id));
    let session = create(&kernel, &alice_ctx, session).await.unwrap();
    let channel = session
        .create_channel(
            &alice_ctx,
            spec("talk", vec![ActorId::User(alice.id), ActorId::Agent(hermes.id)]),
        )
        .await
        .unwrap();
    let alice_actor = channel.user_actor(alice.id).unwrap();
    // Following from the moment it is called, as the user would.
    let answered = || {
        let mut events = alice_actor.watch();
        async move {
            time::timeout(Duration::from_secs(5), async {
                loop {
                    let envelope = events.recv().await.expect("the channel is running");
                    if envelope.context.sender_id == ActorId::Agent(hermes.id)
                        && matches!(envelope.event, ActorEvent::TurnFinished { .. })
                    {
                        break;
                    }
                }
            })
            .await
            .expect("the agent answers")
        }
    };

    let waiting = answered();
    channel
        .user_actor(alice.id)
        .unwrap()
        .send_message(None, Some("hello".to_string()), None, Vec::new())
        .await
        .unwrap();
    waiting.await;
    let waiting = answered();
    let into = Some((channel.id(), HistoryAccess::All));
    session.add_participant(&alice_ctx, ActorId::User(bob.id), into).await.unwrap();
    channel
        .user_actor(alice.id)
        .unwrap()
        .send_message(None, Some("bob is here".to_string()), None, Vec::new())
        .await
        .unwrap();
    waiting.await;

    let sent = remote.sent.lock().unwrap().clone();
    let first = &sent[0].1.prompts;
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(
        first[0].starts_with("[Who is in this channel]\nYou are hermes (@hermes).\n"),
        "{}",
        first[0]
    );
    assert!(
        first[0].contains("- alice (@alice), a person.") && !first[0].contains("bob"),
        "{}",
        first[0]
    );
    let second = &sent[1].1.prompts;
    assert_eq!(second.len(), 1, "{second:?}");
    assert!(
        second[0].ends_with("- alice (@alice), a person.\n- bob (@bob), a person."),
        "the whole roster again: {}",
        second[0]
    );
    assert!(
        !second[0].contains("Since you were last told"),
        "what changed is told by the notice alone (issue 410): {}",
        second[0]
    );
    let told =
        |call: usize| sent[call].1.said.iter().map(|said| said.text.clone()).collect::<Vec<_>>();
    assert_eq!(
        told(1),
        ["Channel notice: @alice added @bob to the channel.", "bob is here"],
        "and told that bob joined, where it happened (issue 408)"
    );

    // Who joined or left while it was away is caught up with in order.
    channel.remove_participant(&alice_ctx, ActorId::Agent(hermes.id)).await.unwrap();
    channel.remove_participant(&alice_ctx, ActorId::User(bob.id)).await.unwrap();
    let into = Some((channel.id(), HistoryAccess::All));
    session.add_participant(&alice_ctx, ActorId::Agent(hermes.id), into).await.unwrap();
    let waiting = answered();
    channel
        .user_actor(alice.id)
        .unwrap()
        .send_message(None, Some("welcome back".to_string()), None, Vec::new())
        .await
        .unwrap();
    waiting.await;
    let sent = remote.sent.lock().unwrap().clone();
    let told = sent[2].1.said.iter().map(|said| said.text.clone()).collect::<Vec<_>>();
    assert_eq!(
        told,
        [
            "Channel notice: @alice removed you from the channel.",
            "Channel notice: @alice removed @bob from the channel.",
            "Channel notice: @alice added you to the channel.",
            "welcome back",
        ]
    );
    kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
}
