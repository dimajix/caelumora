//! Sub-agents through the whole kernel (issues 558, 690): the plugin joined to the world of the
//! security suite (`caelumora_kernel::testing`), its operations a session's - an agent's model
//! starting a sub-agent through `session_operations`, given back what it answered, asking it again
//! and ending it; a person doing the same by command.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use caelumora_agent_body::testing::{agent_runtime, work_for};
use caelumora_agent_external::external::testing::{register_remote, ScriptedExternalAgent};
use caelumora_agent_external::external::{ExternalAgentError, ExternalEvent};
use caelumora_agent_external::library::ExternalAgentLibrary;
use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{
    calling, prompts_with, register_answering, register_scripted, Answer,
};
use caelumora_agent_internal::tool::session_operations::SESSION_OPERATIONS_KIND;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::operation::tool_text;
use caelumora_api::session_operations::{InvokedIn, SessionOperationsWriter, TurnCall};
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope};
use caelumora_domain::agent::{
    Agent, AgentChannelState, AgentId, Personality, PersonalityId, PersonalityKind,
};
use caelumora_domain::channel::{GivenBack, Outcome, ThreadId, ThreadOrigin};
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::config::sections::Sections;
use caelumora_domain::config::AppConfig;
use caelumora_domain::external_agent::TaskId;
use caelumora_domain::lock::Key;
use caelumora_domain::message::testing::make_message;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::operation::{Invoker, Invokers};
use caelumora_domain::query::Query;
use caelumora_domain::role::RoleId;
use caelumora_domain::scope::Scope;
use caelumora_domain::testing::eventually;
use caelumora_domain::tool::ToolResultStatus;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::operation_name::OperationName;
use caelumora_domain::work::TurnId;
use caelumora_kernel::component::testing::{built, descriptor};
use caelumora_kernel::component::ComponentRegistry;
use caelumora_kernel::lock::testing::Held;
use caelumora_kernel::session::channel::{ChannelError, ChannelLoop, ThreadSpec};
use caelumora_kernel::session::command::CommandProvider;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{participant_runtime_in, World, STAFF};
use caelumora_subagents::command::{
    ASK_SUBAGENT, END_SUBAGENT, PRESENTATION, START_SUBAGENT, SUBAGENTS_KIND, SUBAGENT_SHORT_FORM,
};
use caelumora_subagents::plugin::SubAgentsPlugin;
use caelumora_subagents::{NAMESPACE, PROMPTS, SUBAGENTS};
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// The names a model calls the operations by.
const START: &str = "start_subagent";
const ASK: &str = "ask_subagent";
const END: &str = "end_subagent";

/// The personalities a sub-agent may be of in every session of the world (issue 690): the
/// session's, configured as the kernel's commands are.
const PERSONALITIES: [&str; 9] = [
    "researcher",
    "remote",
    "remarker",
    "assistant",
    "research assistant",
    "secret",
    "unlimited",
    "other",
    "staff",
];

fn said(text: &str) -> Message {
    Message {
        role: MessageRole::Assistant,
        content: Some(text.to_string()),
        classification: Classification::general(Confidentiality::Internal),
        ..make_message(MessageId::new())
    }
}

/// The component of an agent's personality that offers its model the operations on sub-agents
/// (`session_operations`, issue 690).
fn operations() -> ComponentDescriptor {
    ComponentDescriptor {
        params: serde_json::json!({ "operations": [START, ASK, END] }),
        ..ComponentDescriptor::new("subagents", SESSION_OPERATIONS_KIND)
    }
}

/// The world with sub-agents, whose model "leading" answers `leading`, one per call, and then
/// none - a turn that calls it again never ends -, whose model "researching" answers what it is
/// given, whose model "remarking" remarks on a tool it calls before it answers - "found it", if it
/// was given its brief framed as one (issue 619) -, and whose model "silent" answers nothing.
async fn world(leading: Vec<Answer>) -> World {
    configured_world(leading, None, |_| Ok(())).await
}

/// The world `world` makes, with the kind "remote" too: `remote`, the remote agent an external
/// personality's agents are (issue 591).
async fn world_with_remote(leading: Vec<Answer>, remote: Arc<ScriptedExternalAgent>) -> World {
    let register =
        move |registry: &mut ComponentRegistry| register_remote(registry, "remote", remote);
    configured_world(leading, None, register).await
}

/// The world `world` makes, with the kinds `register` registers too and the sub-agents of the
/// plugin, whose section of the configuration is `limits` if any. Every session is given the
/// operations on sub-agents of `PERSONALITIES`, as the kernel's commands.
async fn configured_world(
    leading: Vec<Answer>,
    limits: Option<serde_json::Value>,
    register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
) -> World {
    let register = move |registry: &mut ComponentRegistry| -> Result<(), RegisteredTwice> {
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
    let configure = |config: &mut AppConfig| {
        config.plugins.extend(limits.map(|limits| (SUBAGENTS.to_string(), limits)));
        let subagents = ComponentDescriptor {
            params: serde_json::json!({ "personalities": PERSONALITIES }),
            ..ComponentDescriptor::new("subagents", SUBAGENTS_KIND)
        };
        config.commands.component_nodes.push(subagents);
    };
    let platform = |sections: &mut Sections| {
        let plugin = SubAgentsPlugin::configured(sections).unwrap();
        vec![Arc::new(plugin) as _]
    };
    World::configured(
        platform,
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(ExternalAgentLibrary)],
        register,
        configure,
    )
    .await
}

/// What the model "leading" answers to start a researcher, ask it again in the turn that reads
/// its first answer, and leave it without a word in the turn that reads its second.
fn leading_a_researcher() -> Vec<Answer> {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start =
        calling(START, serde_json::json!({ "personality": "researcher", "brief": "Find it." }));
    let ask_again: Answer = Box::new(|messages| {
        let thread = started(messages);
        calling(ASK, serde_json::json!({ "subagent": thread, "brief": "And more?" }))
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
    serde_json::from_value(result_of(messages, START)["thread"].clone()).unwrap()
}

/// The thread `opener` opened among `entries`, where it hangs, and the message it hangs at: the one
/// carrying the call that started a sub-agent (issue 690).
fn opened_by(entries: &[Envelope], opener: ActorId) -> (ThreadId, ThreadOrigin, &Message) {
    let opened = entries.iter().find_map(|e| match &e.event {
        ActorEvent::ThreadOpened { thread, origin } if e.context.sender_id == opener => {
            Some((*thread, *origin))
        }
        _ => None,
    });
    let (thread, origin) = opened.unwrap();
    let calling = entries.iter().find_map(|e| match &e.event {
        ActorEvent::CompleteMessageGenerated(message) if message.id == origin.message => {
            Some(message)
        }
        _ => None,
    });
    (thread, origin, calling.unwrap())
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

/// The operations of the session as the model of `actor` in `main` invokes them, its work asked
/// by `user` (issue 690): a giver of sub-agents, each call made in a turn of its own unless named.
struct Giver(Arc<dyn SessionOperationsWriter>);

impl Giver {
    /// The giver the work of `actor` in `main` is, asked by `user`.
    async fn of(main: &Arc<ChannelLoop>, actor: ActorId, user: UserId) -> Self {
        let runtime = agent_runtime(participant_runtime_in(main, actor));
        let internal = Classification::general(Confidentiality::Internal);
        let work = runtime.work(&work_for(ActorId::User(user), internal));
        Self(work.writer::<dyn SessionOperationsWriter>().await.unwrap())
    }

    /// The operation `name` invoked with `arguments` by a call of `turn` in the thread `from`, what
    /// it told the model read as the tools' results were (issue 616).
    async fn invoke(
        &self,
        name: &'static str,
        arguments: serde_json::Value,
        from: ThreadId,
        turn: TurnId,
    ) -> CommandResult<serde_json::Value> {
        let turn_call = Some(TurnCall { message: MessageId::new(), turn });
        let invoked = InvokedIn { thread: from, turn_call };
        let told = self.0.invoke(&OperationName::fixed(name), &arguments, invoked).await?;
        Ok(serde_json::from_str(&told.text).unwrap())
    }

    /// Starts a sub-agent of `personality` from `from` by a call of `turn`: its thread.
    async fn start(
        &self,
        personality: &str,
        from: ThreadId,
        turn: TurnId,
    ) -> CommandResult<ThreadId> {
        let arguments = serde_json::json!({ "personality": personality, "brief": "Find it." });
        let told = self.invoke(START_SUBAGENT, arguments, from, turn).await?;
        Ok(serde_json::from_value(told["thread"].clone()).unwrap())
    }

    /// Gives the sub-agent `named` - by its name or its thread - `text` from `from`, by a call of
    /// `turn`.
    async fn ask(
        &self,
        named: &str,
        text: &str,
        from: ThreadId,
        turn: TurnId,
    ) -> CommandResult<()> {
        let arguments = serde_json::json!({ "subagent": named, "brief": text });
        self.invoke(ASK_SUBAGENT, arguments, from, turn).await.map(|_| ())
    }

    /// Ends the sub-agent `named` from `from`.
    async fn end(&self, named: &str, from: ThreadId) -> CommandResult<()> {
        let arguments = serde_json::json!({ "subagent": named });
        self.invoke(END_SUBAGENT, arguments, from, TurnId::new()).await.map(|_| ())
    }
}

/// The text `key` of sub-agents, in the default variant.
fn told(key: &str) -> String {
    let prompts = prompts_with(NAMESPACE, PROMPTS);
    tool_text(&prompts, NAMESPACE, SUBAGENTS_KIND, key, ()).unwrap()
}

/// Whether `refused` is an argument `command` cannot use, saying `wanted`.
fn invalid(refused: &CommandResult<impl Debug>, wanted: &str) -> bool {
    matches!(refused, Err(CommandError::InvalidArguments { reason, .. }) if reason.contains(wanted))
}

/// Whether `refused` failed, saying `told`.
fn failed(refused: &CommandResult<impl Debug>, told: &str) -> bool {
    matches!(refused, Err(CommandError::Failed { reason, .. }) if reason == told)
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
    configured_world(leading, Some(limits), |_| Ok(())).await
}

/// Issue 558: an agent starts a sub-agent of a personality of the session's by its model's call of
/// the session's operation (issue 690) - a new agent, named by an adjective and the personality,
/// in a thread of its own hung at the message carrying the call -, is given back to read what it
/// answered, and asks it again in the turn that read it (issue 598), and is given that back too,
/// each result telling it that nothing more is needed until the answer (issue 616); the turn that
/// reads the second answer leaves it without a word, which lets it go: the session follower closes
/// its thread with it - let go, the agent deleted -, and nothing is left to ask or to end. A
/// personality the session does not list, and a thread without one of the work's, are none.
#[tokio::test]
async fn an_agent_starts_a_sub_agent_asks_it_again_as_it_reads_its_answer_and_lets_it_go() {
    let world = world(leading_a_researcher()).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let alice = world.alice;
    let internal = PersonalityKind::Internal;
    personality(&world, "researcher", alice, internal, vec![model("researching")]).await;
    let components = vec![model("leading"), operations()];
    let leading = personality(&world, "leading", alice, internal, components).await;
    let lead_id = world.agent("lead", world.alice, &leading).await;
    let session = world.session_of(&[], &[lead_id], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let lead = ActorId::Agent(lead_id);
    let line = ThreadId::line(main.id());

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
    let (thread, origin, calling) = opened_by(&entries, lead);
    let calls: Vec<&str> = calling.tool_calls.iter().map(|c| c.function_name.as_str()).collect();
    assert_eq!((origin.thread, calls), (line, vec![START]), "the message carrying the call");
    let briefs: Vec<(ActorId, Option<&str>)> = entries
        .iter()
        .filter_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message, .. }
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
    let messages = state.unwrap().unwrap().record.transcript.messages(line);
    let start = result_of(&messages, START);
    assert_eq!(start["started"], told("started"), "the result says what to do meanwhile");
    assert_eq!(start["subagent"], name, "and names it");
    let ask = result_of(&messages, ASK);
    assert_eq!(ask["thread"], start["thread"], "asked the one started");
    assert_eq!(ask["asked"], told("asked"), "the result says what to do meanwhile");

    let giver = Giver::of(&main, lead, world.alice).await;
    let refused = giver.ask(&thread.to_string(), "Still there?", line, TurnId::new()).await;
    assert!(invalid(&refused, "names no sub-agent of yours"), "none to ask: {refused:?}");
    let refused = giver.end(&name, line).await;
    assert!(invalid(&refused, "names no sub-agent of yours"), "nor to end: {refused:?}");
    let refused = giver.start("nobody", line, TurnId::new()).await;
    assert!(invalid(&refused, "'nobody' is none of the personalities"), "{refused:?}");
    let listed = PERSONALITIES.join(", ");
    assert!(invalid(&refused, &listed), "a model told every personality: {refused:?}");
    let elsewhere = ThreadId::new().to_string();
    let refused = giver.ask(&elsewhere, "Hello?", line, TurnId::new()).await;
    assert!(invalid(&refused, "names no sub-agent of yours"), "{refused:?}");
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
    let start = calling(START, serde_json::json!({ "personality": "remote", "brief": "Find it." }));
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
    let components = vec![ComponentDescriptor::new("model", "leading"), operations()];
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
            ActorEvent::GivenToRead { recipient, message, .. }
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
/// its owner, founded into the thread and delegated to in the system's name -, without the right to
/// change the session or the channel; and it alone asks or ends it, not another of the same owner.
#[tokio::test]
async fn an_agent_of_one_who_does_not_own_the_session_starts_a_sub_agent() {
    // A lead that does not answer: the sub-agents' work is its giver's alone.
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
    let line = ThreadId::line(main.id());

    let giver = Giver::of(&main, lead, world.bob).await;
    let (started, asked) = world.asked(giver.start("researcher", line, TurnId::new())).await;
    let asked = asked.lines();
    let thread = started.expect("started").to_string();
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

    let theirs = Giver::of(&main, ActorId::Agent(other), world.bob).await;
    let refused = theirs.ask(&thread, "Mine now?", line, TurnId::new()).await;
    assert!(invalid(&refused, "names no sub-agent"), "not another's to ask: {refused:?}");
    let refused = theirs.end(&thread, line).await;
    assert!(invalid(&refused, "names no sub-agent"), "nor to end: {refused:?}");
    let (ended, asked) = world.asked(giver.end(&thread, line)).await;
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
    // A lead that does not answer: the sub-agents' work is its giver's alone.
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
    let line = ThreadId::line(main.id());

    let giver = Giver::of(&main, ActorId::Agent(lead), carol).await;
    let (started, asked) = world.asked(giver.start("researcher", line, TurnId::new())).await;
    let asked = asked.lines();
    started.expect("started");
    let opening = "carol as carols-lead: OpenThreadChannel(alice's) yes".to_string();
    assert!(asked.contains(&opening), "{asked:?}");

    let hers = World::as_user(carol);
    let origin = ThreadOrigin { thread: line, message: MessageId::new() };
    let (refused, asked) =
        world.asked(session.open_thread(&hers, main.id(), ThreadSpec::new(origin))).await;
    refused.expect_err("carol does not read the channel");
    assert_eq!(asked.lines(), ["carol: GetSession(alice's) no"], "nor reaches its session");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 558: the personality of a sub-agent is found as the kernel finds one by name from the
/// giver's channel - the innermost its owner may read, one of the channel's over a global one; one
/// they may not read is none.
#[tokio::test]
async fn a_personality_is_found_from_the_channel_innermost_first() {
    // A lead that does not answer: the sub-agents' work is its giver's alone.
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
    let line = ThreadId::line(main.id());

    let giver = Giver::of(&main, lead, world.alice).await;
    let refused = giver.start("secret", line, TurnId::new()).await;
    assert!(invalid(&refused, "no personality 'secret'"), "not hers: {refused:?}");
    let thread = giver.start("researcher", line, TurnId::new()).await.expect("started");
    let sub_agent = main.delegation(thread).await.and_then(|held| held.recipient.as_agent_id());
    let agents = world.entity_store::<Agent>();
    let stored = agents.get(&World::system(), sub_agent.expect("started")).await.unwrap();
    assert_eq!(stored.personality_id, inner.id, "the channel's researcher, not the global one");

    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issues 591, 593: an external personality that names no roles is limited to what is public -
/// started as a sub-agent in an internal channel, it is refused as its thread takes it in - told as
/// a failure, since its giver does not ask it before -; starting a sub-agent is one procedure,
/// undone as that step fails after its agent was made: no agent of it is left.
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
    let giver = Giver::of(&main, ActorId::Agent(lead), alice).await;
    let agents = || async {
        let listed = world.entity_store::<Agent>().list(&World::system(), &Query::all()).await;
        listed.unwrap().items.len()
    };
    let before = agents().await;

    let refused = giver.start("remote", ThreadId::line(main.id()), TurnId::new()).await;
    let not_cleared = matches!(
        &refused,
        Err(CommandError::Failed { reason, .. }) if reason.contains("not cleared")
    );
    assert!(not_cleared, "refused as it is taken in: {refused:?}");
    assert_eq!(agents().await, before, "the agent it made is deleted again");
    world.kernel.stop_session(&World::as_user(alice), session.id()).await.unwrap();
}

/// Issue 690: the session's component brings the three operations, anyone's - a person's commands,
/// an agent's model's through `session_operations`; one without a personality to start is no
/// component.
#[tokio::test]
async fn the_sessions_component_brings_the_operations_on_sub_agents() {
    let world = world(Vec::new()).await;
    let commands = async |params: serde_json::Value| {
        built::<dyn CommandProvider>(&world.kernel, descriptor("subagents", SUBAGENTS_KIND, params))
            .await
    };
    let provider = commands(serde_json::json!({ "personalities": ["researcher"] })).await.unwrap();
    let operations = provider.commands();
    let names: Vec<String> = operations.iter().map(|c| c.description().tool_name()).collect();
    assert_eq!(names, [START, ASK, END], "called by a model as its tools were");
    for operation in &operations {
        let description = operation.description();
        assert_eq!(description.invokers, Invokers::Anyone, "{}", description.name);
        assert!(!description.heard, "a giver's work: {}", description.name);
        assert!(description.instructions.is_some(), "told a model: {}", description.name);
    }
    assert!(commands(serde_json::json!({ "personalities": [] })).await.is_err(), "one to start");
}

/// Issue 616: an agent ends a sub-agent by its model's call in the turn that read its answer, and
/// is told so with the thread it ended - repeated here by its model -; the thread is closed.
#[tokio::test]
async fn an_agent_ends_a_sub_agent_by_its_models_call_and_is_told_so() {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start =
        calling(START, serde_json::json!({ "personality": "researcher", "brief": "Find it." }));
    let end: Answer =
        Box::new(|messages| calling(END, serde_json::json!({ "subagent": started(messages) })));
    let repeat: Answer = Box::new(|messages| {
        let ended = result_of(messages, END);
        let same = ended["thread"] == result_of(messages, START)["thread"];
        said(if same { ended["ended"].as_str().unwrap_or_default() } else { "another thread" })
    });
    let world = world(vec![fixed(start), fixed(said("started")), end, repeat]).await;
    let (session, main, _) = commanded_lead(&world, "researching").await;

    main.user_actor(world.alice)
        .expect("alice takes part")
        .send_message(None, Some("@lead find it".to_string()), None, Vec::new())
        .await
        .expect("said");
    main.thread_said_in(&told("ended")).await;
    let closed = |e: &Envelope| matches!(&e.event, ActorEvent::ThreadClosed { .. });
    assert!(main.history_entries().await.iter().any(closed), "its thread closed");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// How the calls of `ask_subagent` among `messages` ended, in the order called: "ok", or the status
/// they failed with and what the model was told.
fn asked(messages: &[Message]) -> Vec<String> {
    let results = messages.iter().flat_map(|message| &message.tool_results);
    let called = results.filter(|result| result.tool_name == ASK);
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

/// Whether `ended`, how a call of `ask_subagent` ended (`asked`), is its refusal in the turn that
/// gave the sub-agent a brief.
fn refused_as_briefed(ended: &str) -> bool {
    ended.starts_with("failed: ") && ended.ends_with(&told("briefed_already"))
}

/// Issue 616: an agent that asks its sub-agent again in the turn that started it is refused - the
/// answer cannot come before the turn ends -, told so as a failure with what to do instead, and
/// nothing more is delegated: the turn of the model's call reaches the kernel (issue 690).
#[tokio::test]
async fn an_agent_asking_in_the_turn_that_started_its_sub_agent_is_refused_and_told_why() {
    let fixed = |answer: Message| -> Answer { Box::new(move |_| answer.clone()) };
    let start =
        calling(START, serde_json::json!({ "personality": "researcher", "brief": "Find it." }));
    let ask: Answer = Box::new(|messages| {
        let asking = serde_json::json!({ "subagent": started(messages), "brief": "Are you done?" });
        calling(ASK, asking)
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
        calling(START, start).tool_calls
    };
    let start = Message { tool_calls: starting(), ..said("") };
    // Another sub-agent started, then the first asked twice, in one step.
    let start_and_ask_twice: Answer = Box::new(move |messages| {
        let asking =
            |text: &str| serde_json::json!({ "subagent": started(messages), "brief": text });
        let calls = [
            starting(),
            calling(ASK, asking("And more?")).tool_calls,
            calling(ASK, asking("Anything else?")).tool_calls,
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
    let giver = Giver::of(&main, lead, world.alice).await;
    let line = ThreadId::line(main.id());
    let waiting = TurnId::new();
    let thread = giver.start("researcher", line, waiting).await.expect("started in the line");
    let thread = thread.to_string();
    // A thread of alice's the lead takes part in too.
    let hers = World::as_user(world.alice);
    let beside =
        ThreadSpec { founders: vec![lead], ..ThreadSpec::new(main.at_the_line(world.alice).await) };
    let elsewhere = main.open_thread_by_procedure(&hers, beside).await.expect("opened");

    let not_there = told("not_where_started");
    let asked = giver.ask(&thread, "And there?", elsewhere, TurnId::new()).await;
    assert!(failed(&asked, &not_there), "not elsewhere: {asked:?}");
    let asked = giver.ask(&thread, "Done?", line, waiting).await;
    assert!(
        failed(&asked, &told("briefed_already")),
        "the turn that started it, going on, still gives it one brief: {asked:?}"
    );
    let ended = giver.end(&thread, elsewhere).await;
    assert!(failed(&ended, &not_there), "nor ended elsewhere: {ended:?}");
    giver.end(&thread, line).await.expect("ended from where it was started");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 616: what a sub-agent is given before it answered waits behind its brief, and is answered
/// after it, on its own: both answers are given back, one after the other, each naming the call
/// that gave its brief (issue 690).
#[tokio::test]
async fn what_a_sub_agent_is_asked_before_it_answered_is_answered_after_it() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = commanded_lead(&world, "researching").await;
    let lead = ActorId::Agent(lead);
    let giver = Giver::of(&main, lead, world.alice).await;
    let line = ThreadId::line(main.id());
    // Each brief by a call of its own message, which what is given back of it names (issue 690).
    let (starting, asking) = (MessageId::new(), MessageId::new());
    let invoked = |message| InvokedIn {
        thread: line,
        turn_call: Some(TurnCall { message, turn: TurnId::new() }),
    };
    let start = serde_json::json!({ "personality": "researcher", "brief": "Find it." });
    let name = OperationName::fixed;
    let told = giver.0.invoke(&name(START_SUBAGENT), &start, invoked(starting)).await;
    let told: serde_json::Value = serde_json::from_str(&told.expect("started").text).unwrap();
    let ask = serde_json::json!({ "subagent": told["thread"], "brief": "And more?" });
    let asked = giver.0.invoke(&name(ASK_SUBAGENT), &ask, invoked(asking)).await;
    asked.expect("waits behind the brief");

    let given_back = |entries: &[Envelope]| -> Vec<(Option<String>, Option<GivenBack>)> {
        let given = entries.iter().filter_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message, back } if *recipient == lead => {
                Some((message.content.clone(), *back))
            }
            _ => None,
        });
        given.collect()
    };
    let entries = main.history_once(|entries| given_back(entries).len() == 2).await;
    let of = |calling_message| Some(GivenBack { calling_message, outcome: Outcome::Answered });
    let answers = [
        (Some("found it".to_string()), of(starting)),
        (Some("found more".to_string()), of(asking)),
    ];
    assert_eq!(given_back(&entries), answers, "each on its own, in order, naming its own call");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Whether `refused` is a refusal saying `wanted`.
fn denied(refused: &CommandResult<impl Debug>, wanted: &str) -> bool {
    matches!(
        refused,
        Err(CommandError::PermissionDenied { reason, .. }) if reason.contains(wanted)
    )
}

/// Issue 597: unless the operator allows more, a sub-agent starts none of its own - refused before
/// anything is made.
#[tokio::test]
async fn a_sub_agent_starts_none_of_its_own_by_default() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = silent_lead(&world).await;
    let line = ThreadId::line(main.id());

    let led = Giver::of(&main, lead, world.alice).await;
    let thread = led.start("researcher", line, TurnId::new()).await.expect("started");
    let sub_agent = main.delegation(thread).await.expect("delegated").recipient;
    let theirs = Giver::of(&main, sub_agent, world.alice).await;
    let refused = theirs.start("researcher", thread, TurnId::new()).await;
    assert!(denied(&refused, "no deeper than 1"), "{refused:?}");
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
    let line = ThreadId::line(main.id());

    let led = Giver::of(&main, lead, world.alice).await;
    let first = led.start("researcher", line, TurnId::new()).await.expect("started");
    let first_agent = main.delegation(first).await.expect("delegated").recipient;
    let firsts = Giver::of(&main, first_agent, world.alice).await;
    let second = firsts.start("researcher", first, TurnId::new()).await.expect("two deep");
    let second_agent = main.delegation(second).await.expect("delegated").recipient;
    let seconds = Giver::of(&main, second_agent, world.alice).await;
    let before = (agents().await, deleted().await);

    let refused = seconds.start("researcher", second, TurnId::new()).await;
    assert!(denied(&refused, "no deeper than 2"), "{refused:?}");
    let refused = led.start("researcher", line, TurnId::new()).await;
    assert!(invalid(&refused, "as many sub-agents are open as allowed, 2"), "{refused:?}");
    assert_eq!((agents().await, deleted().await), before, "no agent made, nor deleted again");

    firsts.end(&second.to_string(), first).await.expect("ended");
    led.start("researcher", line, TurnId::new()).await.expect("room for another");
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
    let components = vec![model("leading"), operations()];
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

    let led = Giver::of(&main, lead, world.alice).await;
    led.start("researcher", ThreadId::line(main.id()), TurnId::new())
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
    let line = ThreadId::line(main.id());
    let giver = Giver::of(&main, ActorId::Agent(lead), world.alice).await;

    for wider in ["unlimited", "other"] {
        let refused = giver.start(wider, line, TurnId::new()).await;
        assert!(invalid(&refused, "cleared wider"), "{wider}: {refused:?}");
    }
    giver.start("staff", line, TurnId::new()).await.expect("limited as the lead");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// A session of alice's, shared with bob, with a lead of hers, whose model calls the operations on
/// sub-agents, and a "researcher" of hers, whose model is `researching`: the session, its main
/// channel and the lead.
async fn commanded_lead(
    world: &World,
    researching: &str,
) -> (Arc<SessionLoop>, Arc<ChannelLoop>, AgentId) {
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    personality(world, "researcher", world.alice, internal, vec![model(researching)]).await;
    let components = vec![model("leading"), operations()];
    let leading = personality(world, "leading", world.alice, internal, components).await;
    let lead = world.agent("lead", world.alice, &leading).await;
    let session = world.shared_session(&[lead], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    (session, main, lead)
}

/// The command `line` `user` issues in the line of `main`: what it answered them - none where it
/// answers by the call it recorded -, or its error.
async fn issued(main: &ChannelLoop, user: UserId, line: &str) -> CommandResult<Option<String>> {
    let actor = main.user_actor(user).unwrap();
    match actor.execute_command(None, line).await {
        Ok(reply) => Ok(reply.output),
        Err(error) => Err(error.downcast::<CommandError>().unwrap()),
    }
}

/// What the results of the calls `sender` made in `main` tell, in order, once there are `n`: how
/// each ended and what it said - where a person's command answers by its call alone (issue 690).
async fn results_of(
    main: &ChannelLoop,
    sender: ActorId,
    n: usize,
) -> Vec<(ToolResultStatus, String)> {
    let results = |entries: &[Envelope]| -> Vec<(ToolResultStatus, String)> {
        let theirs = entries.iter().filter(|e| e.context.sender_id == sender);
        let said = theirs.filter_map(|e| e.event.said());
        said.flat_map(|m| &m.tool_results).map(|r| (r.status, r.content.clone())).collect()
    };
    results(&main.history_once(|entries| results(entries).len() >= n).await)
}

/// Issue 690: a person starts a sub-agent by `/subagent`, the short form of `start subagent` -
/// her call recorded as her message, which the agents do not hear, the thread hanging at it, in
/// the line she issued it in, answering her by that call alone -; what it answers is given back to
/// her there, naming her call, by its name she asks it again, and given that back too, naming
/// that call, and by its thread she ends it. Nothing lets a person's go meanwhile: she ends no
/// turn.
#[tokio::test]
async fn a_person_starts_asks_and_ends_a_sub_agent() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = commanded_lead(&world, "researching").await;
    let alice = ActorId::User(world.alice);
    let line = ThreadId::line(main.id());

    let told =
        issued(&main, world.alice, &format!("{SUBAGENT_SHORT_FORM} researcher Find it.")).await;
    assert_eq!(told.expect("started"), None, "answered by her call alone");
    // What is given back saying `text`, and what it tells of its brief.
    let back_of = |entries: &[Envelope], text: &str| {
        entries.iter().find_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message, back }
                if *recipient == alice && message.content.as_deref() == Some(text) =>
            {
                Some(*back)
            }
            _ => None,
        })
    };
    let given_back =
        |text: &'static str| move |entries: &[Envelope]| back_of(entries, text).is_some();
    // Her call's result recorded as the start returned: perhaps after the answer came.
    let answered = |entries: &[Envelope]| {
        entries.iter().any(|e| {
            matches!(
                &e.event,
                ActorEvent::CompleteMessageGenerated(message)
                    if message.sender_id == alice
                        && message.tool_results.iter().any(|r| r.tool_name == START)
            )
        })
    };
    let entries =
        main.history_once(|entries| given_back("found it")(entries) && answered(entries)).await;
    let (thread, origin, calling) = opened_by(&entries, alice);
    assert_eq!(origin.thread, line, "where she issued it");
    // Issue 690: recorded as the command began, before the thread it opened.
    let at = |found: &dyn Fn(&Envelope) -> bool| entries.iter().position(found).unwrap();
    let call_at = at(&|e| e.event.said().is_some_and(|m| m.id == origin.message));
    let opened_at = at(&|e| matches!(e.event, ActorEvent::ThreadOpened { .. }));
    assert!(call_at < opened_at, "her call before the thread: {entries:?}");
    assert!(calling.tool_results.is_empty(), "the call alone, its result apart");
    assert_eq!(calling.tool_calls[0].presentation, PRESENTATION, "presented as a sub-agent's");
    let [call] = calling.tool_calls.as_slice() else { panic!("her call: {calling:?}") };
    assert_eq!(
        (calling.sender_id, call.invoker, call.function_name.as_str(), call.heard),
        (alice, Invoker::Person(world.alice), START, false),
        "hers, which the agents do not hear"
    );
    let arguments = serde_json::json!({ "personality": "researcher", "brief": "Find it." });
    assert_eq!(call.arguments, arguments, "as her line gave them");
    let sub_agent = main.delegation(thread).await.expect("delegated").recipient;
    let name = main.participants().into_iter().find(|p| p.id == sub_agent).expect("its name").name;
    let result = entries.iter().find_map(|e| match &e.event {
        ActorEvent::CompleteMessageGenerated(message) if message.sender_id == alice => {
            message.tool_results.iter().find(|r| r.tool_name == START)
        }
        _ => None,
    });
    let told: serde_json::Value =
        serde_json::from_str(&result.expect("its result").content).unwrap();
    assert_eq!(
        (&told["subagent"], &told["thread"], &told["started"]),
        (
            &serde_json::json!(name),
            &serde_json::json!(thread),
            &serde_json::json!(self::told("started"))
        ),
        "its result as a model is told it"
    );
    let answered = GivenBack { calling_message: origin.message, outcome: Outcome::Answered };
    assert_eq!(back_of(&entries, "found it"), Some(Some(answered)), "given back, naming her call");
    let state = world.store.state_store().get::<AgentChannelState>((lead, main.id())).await;
    let transcript = state.unwrap().map(|state| state.record.transcript);
    let heard = transcript.map(|t| t.messages(line)).unwrap_or_default();
    assert!(heard.iter().all(|m| m.id != origin.message), "the lead heard not her call: {heard:?}");

    // By its name, as a participant is named: in another case, too.
    let shouted = name.as_str().to_uppercase();
    issued(&main, world.alice, &format!("{ASK_SUBAGENT} {shouted} And more?"))
        .await
        .expect("asked");
    let entries = main.history_once(given_back("found more")).await;
    let asking = entries.iter().find_map(|e| match &e.event {
        ActorEvent::CompleteMessageGenerated(message)
            if message.sender_id == alice
                && message.tool_calls.iter().any(|call| call.function_name == ASK) =>
        {
            Some(message.id)
        }
        _ => None,
    });
    let asked = GivenBack { calling_message: asking.expect("her ask"), outcome: Outcome::Answered };
    assert_eq!(back_of(&entries, "found more"), Some(Some(asked)), "naming her ask");
    issued(&main, world.alice, &format!("{END_SUBAGENT} {thread}"))
        .await
        .expect("ended by its thread");
    let closed = |e: &Envelope| matches!(&e.event, ActorEvent::ThreadClosed { .. });
    assert!(main.history_entries().await.iter().any(closed), "its thread closed");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 690: a person's sub-agent is hers - made in her name, its thread opened in hers, neither
/// the session nor the channel changed -, which another person in the channel can neither ask nor
/// end; her ask is recorded as her call, as her start is.
#[tokio::test]
async fn a_persons_sub_agent_is_hers_alone() {
    let world = world(Vec::new()).await;
    let (session, main, _) = commanded_lead(&world, "silent").await;
    let alice = ActorId::User(world.alice);

    let line = format!("{SUBAGENT_SHORT_FORM} researcher Find it.");
    let (started, asked) = world.asked(issued(&main, world.alice, &line)).await;
    let asked = asked.lines();
    started.expect("started");
    for line in [
        "alice: GetSession(alice's) yes",
        "alice: CreateAgent(alice's) yes",
        "alice: OpenThreadChannel(alice's) yes",
    ] {
        assert!(asked.contains(&line.to_string()), "{line}: {asked:?}");
    }
    assert!(
        !asked.iter().any(|line| line.contains(": Update")),
        "neither the session nor the channel is changed in her name: {asked:?}"
    );
    let called = |name: &'static str| {
        move |entries: &[Envelope]| {
            entries.iter().any(|e| {
                matches!(
                    &e.event,
                    ActorEvent::CompleteMessageGenerated(message)
                        if message.sender_id == alice
                            && message.tool_calls.iter().any(|call| call.function_name == name)
                )
            })
        }
    };
    let entries = main.history_once(called(START)).await;
    let (thread, _, _) = opened_by(&entries, alice);
    let thread = thread.to_string();

    // Refused as his calls' results alone, which tell him why (issue 690).
    let ask = format!("{ASK_SUBAGENT} {thread} Mine now?");
    let refused = issued(&main, world.bob, &ask).await;
    assert!(matches!(refused, Ok(None)), "answered by his call alone: {refused:?}");
    issued(&main, world.bob, &format!("{END_SUBAGENT} {thread}")).await.expect("answered");
    let bob = ActorId::User(world.bob);
    for (status, said) in results_of(&main, bob, 2).await {
        assert_eq!(status, ToolResultStatus::InvalidArguments, "not his to ask nor end: {said}");
        assert!(said.contains("names no sub-agent"), "{said}");
    }

    issued(&main, world.alice, &format!("{ASK_SUBAGENT} {thread} And more?")).await.expect("hers");
    main.history_once(called(ASK)).await;
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 690: a person's start dropped before its result - the request cancelled - leaves her
/// call answered as interrupted; the start itself, one procedure carried out in a task of the
/// executor's, runs on once it may, so that no sub-agent is left half started: the sub-agent is
/// started all the same, its thread hung at her call.
#[tokio::test]
async fn a_persons_start_dropped_before_its_result_is_answered_as_interrupted() {
    let world = world(Vec::new()).await;
    let (session, main, _) = commanded_lead(&world, "silent").await;
    let alice = ActorId::User(world.alice);
    let line = ThreadId::line(main.id());
    // The line held, so that the start waits in the executor's task.
    let key = Key::Thread(session.id(), main.id(), line);
    let held = Held::key(session.procedures(), key, true).await;
    let actor = main.user_actor(world.alice).unwrap();
    let starting = format!("{SUBAGENT_SHORT_FORM} researcher Find it.");
    let mut running = Box::pin(actor.execute_command(None, &starting));
    let ended = |status: Option<ToolResultStatus>| {
        move |entries: &[Envelope]| {
            entries.iter().filter_map(|e| e.event.said()).any(|message| {
                message.sender_id == alice
                    && match status {
                        None => message.tool_calls.iter().any(|call| call.function_name == START),
                        Some(status) => message.tool_results.iter().any(|r| r.status == status),
                    }
            })
        }
    };
    // Her call recorded, the start waiting for the line: dropped then.
    let recorded = async || ended(None)(&main.history_entries().await).then_some(());
    tokio::select! {
        biased;
        _ = &mut running => panic!("started while the line was held"),
        () = eventually(Duration::from_secs(5), "her call is recorded", recorded) => {}
    }
    drop(running);
    main.history_once(ended(Some(ToolResultStatus::Interrupted))).await;

    held.release().await;
    let opened = |entries: &[Envelope]| {
        let opened = entries.iter().find_map(|e| match &e.event {
            ActorEvent::ThreadOpened { thread, .. } if e.context.sender_id == alice => {
                Some(*thread)
            }
            _ => None,
        });
        opened.is_some()
    };
    let entries = main.history_once(opened).await;
    let (thread, _, _) = opened_by(&entries, alice);
    let delegated = main.delegation(thread).await;
    assert!(delegated.is_some_and(|held| held.giver == alice), "started all the same");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 690: a person's start in a thread whose circle is closed to her - a sub-agent's - is
/// refused before anything happens, as any command of hers there: said in its thread, as a message
/// is, where the channel would not take what she says.
#[tokio::test]
async fn a_persons_start_where_she_may_not_speak_is_refused_before_anything_happens() {
    let world = world(Vec::new()).await;
    let (session, main, lead) = silent_lead(&world).await;
    let giver = Giver::of(&main, lead, world.alice).await;
    let line = ThreadId::line(main.id());
    let closed = giver.start("researcher", line, TurnId::new()).await.expect("the lead's");

    let refused = her_start_refused(&world, &main, closed).await;
    let refused = refused.downcast_ref::<ChannelError>();
    assert!(matches!(refused, Some(ChannelError::ClosedCircle { .. })), "{refused:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 690: a person's start in a thread the channel does not have is refused before anything
/// happens, as any command of theirs there.
#[tokio::test]
async fn a_persons_start_in_a_thread_not_open_is_refused_before_anything_happens() {
    let world = world(Vec::new()).await;
    let (session, main, _lead) = silent_lead(&world).await;

    let refused = her_start_refused(&world, &main, ThreadId::new()).await;
    let refused = refused.downcast_ref::<ChannelError>();
    assert!(matches!(refused, Some(ChannelError::ThreadNotOpen { .. })), "{refused:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// What Alice's start of a sub-agent in `thread` of `main` fails with, asserting that nothing of
/// hers happened: no sub-agent, no thread and no call of hers (issue 690).
async fn her_start_refused(world: &World, main: &ChannelLoop, thread: ThreadId) -> anyhow::Error {
    let agents = || async {
        let listed = world.entity_store::<Agent>().list(&World::system(), &Query::all()).await;
        listed.unwrap().items.len()
    };
    let before = agents().await;
    let actor = main.user_actor(world.alice).unwrap();
    let line_of_hers = format!("{SUBAGENT_SHORT_FORM} researcher Find it.");
    let refused = actor.execute_command(Some(thread), &line_of_hers).await.unwrap_err();
    assert_eq!(agents().await, before, "no sub-agent");
    let alice = ActorId::User(world.alice);
    let hers = main.history_entries().await.into_iter().filter(|e| e.context.sender_id == alice);
    let acted = hers.filter(|e| {
        matches!(e.event, ActorEvent::ThreadOpened { .. } | ActorEvent::CompleteMessageGenerated(_))
    });
    assert_eq!(acted.count(), 0, "no thread, no call of hers");
    refused
}

/// Issue 619: a sub-agent is given its brief framed as one, and of the turn it answers it in, the
/// person that started it is given back the answer alone, not the remark it made before calling a
/// tool.
#[tokio::test]
async fn a_sub_agent_gives_back_its_answer_without_its_remarks() {
    let world = world(Vec::new()).await;
    let model = |kind: &str| ComponentDescriptor::new("model", kind);
    let internal = PersonalityKind::Internal;
    personality(&world, "remarker", world.alice, internal, vec![model("remarking")]).await;
    let session = world.shared_session(&[], &[]).await;
    let main = Arc::clone(&session.channels()[0]);
    let alice = ActorId::User(world.alice);

    let line = format!("{SUBAGENT_SHORT_FORM} remarker Find it.");
    issued(&main, world.alice, &line).await.expect("started");
    let given_back = |entries: &[Envelope]| -> Vec<Option<String>> {
        let given = entries.iter().filter_map(|e| match &e.event {
            ActorEvent::GivenToRead { recipient, message, .. } if *recipient == alice => {
                Some(message.content.clone())
            }
            _ => None,
        });
        given.collect()
    };
    let entries = main.history_once(|entries| !given_back(entries).is_empty()).await;
    assert_eq!(given_back(&entries), [Some("found it".to_string())], "the answer alone");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issues 596, 690: arguments that name no personality the session lists, or give no brief, are
/// answered as invalid, saying what is wanted - a line gives the personality as its first word, so
/// not one whose name holds a space -; a start the kernel refuses opens no thread.
#[tokio::test]
async fn a_sub_agent_is_started_by_command_on_a_listed_personality_alone() {
    let world = world(Vec::new()).await;
    let (session, main, _) = commanded_lead(&world, "researching").await;

    // A line that gives no brief gives no arguments to run the command with: refused as such.
    let line = format!("{SUBAGENT_SHORT_FORM} researcher");
    let refused = issued(&main, world.alice, &line).await;
    assert!(invalid(&refused, "it takes <personality> <brief>"), "{line}: {refused:?}");
    // Issue 690: each other call its command ran recorded as it began, and answered as it failed,
    // by its result alone.
    let wanted = [
        "'nobody' is none of the personalities to start a sub-agent of",
        // Listed, but a line gives its first word alone.
        "'research' is none of the personalities",
        // Listed, but a personality nobody has, which the kernel does not find.
        "no personality 'assistant'",
    ];
    for args in ["nobody Find it.", "research assistant Find it.", "assistant Find it."] {
        let line = format!("{SUBAGENT_SHORT_FORM} {args}");
        let told = issued(&main, world.alice, &line).await;
        assert!(matches!(told, Ok(None)), "{line}: by its call alone: {told:?}");
    }
    let alice = ActorId::User(world.alice);
    for ((status, said), wanted) in results_of(&main, alice, 3).await.into_iter().zip(wanted) {
        assert_eq!(status, ToolResultStatus::InvalidArguments, "{said}");
        assert!(said.contains(wanted), "{wanted}: {said}");
        assert!(!said.contains("research assistant"), "what a line gives alone: {said}");
    }
    let entries = main.history_entries().await;
    let opened = entries.iter().any(|e| matches!(&e.event, ActorEvent::ThreadOpened { .. }));
    assert!(!opened, "no thread opened: {entries:?}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 596: what is refused a person's start - here a depth the operator allows none at - is
/// answered as a refusal, as a model is told it, not as a failure: by her call's result alone
/// (issue 690).
#[tokio::test]
async fn a_start_by_command_refused_is_answered_as_a_refusal() {
    let world = limited_world(Vec::new(), 5, 0).await;
    let (session, main, _) = commanded_lead(&world, "researching").await;

    let line = format!("{SUBAGENT_SHORT_FORM} researcher Find it.");
    let told = issued(&main, world.alice, &line).await;
    assert!(matches!(told, Ok(None)), "by her call alone: {told:?}");
    let results = results_of(&main, ActorId::User(world.alice), 1).await;
    let [(status, said)] = results.as_slice() else { panic!("her call's result: {results:?}") };
    assert_eq!(*status, ToolResultStatus::Forbidden, "a refusal, not a failure: {said}");
    assert!(said.contains("no deeper than 0"), "{said}");
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}
