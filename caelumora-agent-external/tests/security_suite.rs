//! The part of the security suite of an agent that runs elsewhere: what it does in someone's name,
//! in the world of the kernel's suite.
//!
//! The calls it makes and the answers it brings in are tested with its plugins of the agent side
//! (`AgentBodyPlugin`, `ExternalAgentPlugin`). As the kernel's part: users with different
//! permissions doing different things, through the whole kernel - the stores checking with the
//! ownership policy, the `SessionRegister`, running channels and the views - as a frontend would.
//! What the system starts from is put into the store as the system, as a setup would; everything a
//! user does goes through the public API, in that user's name.
//!
//! The policy records every question it is asked (`Recorder`); a test asserts the questions and
//! names the scenario or action it checks as the kernel's part does.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use async_trait::async_trait;
use caelumora_agent_body::plugin::AgentBodyPlugin;
use caelumora_agent_external::external::{
    ExternalAgent, ExternalAgentResult, ExternalEvent, ExternalStream, OutboundMessage,
};
use caelumora_agent_external::plugin::ExternalAgentPlugin;
use caelumora_api::component::{ComponentFacets, ComponentKind, Params};
use caelumora_api::model::ModelProfileProvider;
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope};
use caelumora_domain::agent::{AgentChannelState, Personality, PersonalityKind};
use caelumora_domain::component::testing::make_components;
use caelumora_domain::component::ComponentDescriptor;
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::context::ModelProfile;
use caelumora_domain::external_agent::{ConversationId, TaskId};
use caelumora_domain::remote::{RemoteAuthConfig, RemoteEndpoint};
use caelumora_domain::secret::{SecretError, Secrets};
use caelumora_domain::testing::eventually;
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::value::secret_ref::SecretRef;
use caelumora_kernel::session::SessionLoop;
use caelumora_kernel::testing::{World, STAFF};
use futures::stream;
use futures::StreamExt;
use serde::Deserialize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::time;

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
/// `test/TOKEN`, of the vault granted to everyone. Its kind declares no remote side
/// (`ComponentKind::extracts`), so that its credential is asked as it is read alone.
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

impl Params for RemoteReachingParams {}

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
    World::with(
        Vec::new(),
        vec![Arc::new(AgentBodyPlugin), Arc::new(ExternalAgentPlugin)],
        |registry| {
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
                    .extracts(|params: &RemoteReachingParams| vec![&params.endpoint])
                    .provides::<dyn ExternalAgent>()
                    .provides::<dyn ModelProfileProvider>(),
                move |descriptor, _| {
                    Ok(reaching(RemoteReachingParams::read(&descriptor.params)?.endpoint))
                },
            )?;
            Ok(())
        },
    )
    .await
}

/// An external personality whose agent is reached as `remote_at_work`.
async fn remote_personality(world: &World) -> Personality {
    let mut remote = Personality {
        kind: PersonalityKind::External,
        // Cleared as its owner, for the channels of the world: an external
        // personality that names no roles is limited to what is public.
        roles: Some(vec![*STAFF]),
        components: make_components(&[("remote", "remote_at_work")]),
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
    eventually(Duration::from_secs(5), "the remote agent is called", async || {
        (calls.lock().unwrap().len() >= count).then_some(())
    })
    .await;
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
    eventually(Duration::from_secs(5), "the task is stored", async || {
        (!world
            .store
            .state_store()
            .get::<AgentChannelState>((hermes, main.id()))
            .await
            .unwrap()
            .unwrap_or_default()
            .remote
            .open_tasks
            .is_empty())
        .then_some(())
    })
    .await;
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
/// someone opens the session: the system's name reaches nothing the agent does.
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
