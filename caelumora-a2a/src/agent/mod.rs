//! An external agent reached over the Agent2Agent protocol, A2A v1.0
//! (issue 179): its agent card says where and how to reach it; what is
//! said is sent as a message over JSON-RPC, and what comes back - a task,
//! its status, its artifacts, or a message of its own - is translated to
//! `ExternalEvent`s. Streams over server-sent events where the card offers
//! streaming; where it does not, asks for the task until it ends or asks
//! back.
//! Only A2A 1.x over JSON-RPC: a card that offers nothing else is refused
//! when the agent is asked, not when the component is built.
//!
//! The protocol's types are in `wire`; between them and the facet
//! translates `translation`; `client` reaches the agent and hands back
//! what it answered, as wire types. What is left here is the component:
//! which method the agent is asked with, and what of its answers is
//! translated how (issue 210).

mod client;
mod translation;
mod wire;

use self::client::{A2aClient, Responses};
use self::translation::{wire_message, Translation, ACCEPTED_OUTPUT_MODES};
use self::wire::{
    method, SendConfiguration, SendMessageParams, StreamResponse, TaskParams, WireTask,
    TASK_NOT_CANCELABLE,
};
use async_trait::async_trait;
use caelumora_agents::external::{
    ExternalAgent, ExternalAgentResult, ExternalStream, OutboundMessage,
};
use caelumora_api::component::{ComponentError, Params};
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_api::model::ModelProfileProvider;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{
    message_times_by_default, ModelProfile, SenderFormat, SenderStyle,
};
use caelumora_domain::external_agent::{ConversationId, TaskId};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptVariant};
use caelumora_domain::remote::RemoteEndpoint;
use caelumora_domain::secret::Secrets;
use futures::stream::once;
use futures::StreamExt;
use serde::de::IgnoredAny;
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;

pub const A2A_AGENT_KIND: &str = "a2a_agent";

/// How long a task that works is left before it is asked again, at first
/// and at the most: twice as long each time (issue 186).
const POLL_FIRST: Duration = Duration::from_secs(1);
const POLL_LONGEST: Duration = Duration::from_secs(30);

/// How long one request may take unless the endpoint says otherwise.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the agent card is kept once read unless the endpoint says
/// otherwise.
const DEFAULT_REFRESH: Duration = Duration::from_secs(300);

/// The parameters of an `a2a_agent`, written by hand.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct A2aAgentParams {
    /// The agent: its base URL, below which its card is published - or the
    /// card's own URL, ending in `.json`. Its timeout is how long one
    /// request may take to be answered - a streamed one until its stream
    /// begins; not how long a task may run. Its `refresh_secs`, how long
    /// the card is kept once read.
    endpoint: RemoteEndpoint,
    /// How the agent's answers are classified (issue 133); the channel's
    /// unless named.
    #[serde(default)]
    classification: Option<Classification>,
    /// How the agent is told who said what (issue 135): A2A has no sender
    /// of a message, so it is marked in the content - `prefix` unless
    /// named, by `handle` unless named.
    #[serde(default = "SenderFormat::configured_default")]
    sender_format: SenderFormat,
    #[serde(default)]
    sender_style: SenderStyle,
    /// Whether the marker says when a message was written too, in the
    /// session's time zone (issue 424) - unless told otherwise.
    #[serde(default = "message_times_by_default")]
    message_times: bool,
    /// The variant of the texts the remote agent is given (issue 57); the
    /// default unless configured.
    #[serde(default)]
    prompt_texts: Option<PromptVariant>,
}

impl Params for A2aAgentParams {
    fn endpoints(&self) -> Vec<&RemoteEndpoint> {
        vec![&self.endpoint]
    }
}

impl A2aAgentParams {
    fn timeout(&self) -> Duration {
        self.endpoint.timeout_or(DEFAULT_TIMEOUT)
    }

    fn refresh(&self) -> Duration {
        self.endpoint.refresh_or(DEFAULT_REFRESH)
    }
}

/// An agent reached over A2A, as the `ExternalAgent` of an external
/// personality: which method it is asked with, and what its answers tell.
#[derive(Debug)]
pub struct A2aAgent {
    client: Arc<A2aClient>,
    classification: Option<Classification>,
    profile: ModelProfile,
}

impl A2aAgent {
    /// The component `id` with `params`. Its card is read when the agent
    /// is first asked, in the name of whoever asks (issue 126): an agent
    /// that cannot be reached yet does not keep its personality from being
    /// built, nor delays it.
    fn new(id: String, params: A2aAgentParams) -> Result<Self, ComponentError> {
        let (timeout, refresh) = (params.timeout(), params.refresh());
        let client = A2aClient::new(id, params.endpoint, timeout, refresh)?;
        let profile = ModelProfile {
            sender_format: params.sender_format,
            sender_style: params.sender_style,
            message_times: params.message_times,
            prompt_texts: params.prompt_texts,
            ..ModelProfile::default()
        };
        Ok(Self { client: Arc::new(client), classification: params.classification, profile })
    }

    /// The events of `task` on an agent without streaming, asked for with
    /// `GetTask` - after `first`, where it stands already - until it ends or
    /// asks back (issue 186): while it works, only that it was started is
    /// told, and it is asked again a little later each time. Its own
    /// translation: every answer repeats what the task produced so far.
    fn polled(
        &self,
        secrets: Arc<dyn Secrets>,
        mut first: Option<WireTask>,
        task: TaskId,
    ) -> ExternalStream {
        let client = Arc::clone(&self.client);
        Box::pin(async_stream::stream! {
            let mut translation = Translation::default();
            let mut wait = POLL_FIRST;
            let mut told = false;
            loop {
                let found = match first.take() {
                    Some(found) => found,
                    None => match client
                        .call::<WireTask>(
                            &*secrets,
                            method::GET_TASK,
                            TaskParams { id: task.0.clone() },
                        )
                        .await
                    {
                        Ok(Ok(found)) => found,
                        Ok(Err(error)) => {
                            yield Err(client.rejected(error));
                            return;
                        }
                        Err(e) => {
                            yield Err(e);
                            return;
                        }
                    },
                };
                if !found.status.state.works() {
                    for event in translation
                        .events(StreamResponse { task: Some(found), ..StreamResponse::default() })
                    {
                        yield Ok(event);
                    }
                    return;
                }
                if !told {
                    told = true;
                    for event in translation.started(&found) {
                        yield Ok(event);
                    }
                }
                sleep(wait).await;
                wait = (wait * 2).min(POLL_LONGEST);
            }
        })
    }
}

/// The events of `responses`, through one translation: what the agent
/// streamed, or the one answer it gave. Ends with them, or after an error.
fn translated(mut responses: Responses) -> ExternalStream {
    Box::pin(async_stream::stream! {
        let mut translation = Translation::default();
        while let Some(response) = responses.next().await {
            match response {
                Ok(response) => {
                    for event in translation.events(response) {
                        yield Ok(event);
                    }
                }
                Err(e) => {
                    yield Err(e);
                    return;
                }
            }
        }
    })
}

#[async_trait]
impl ExternalAgent for A2aAgent {
    async fn send(
        &self,
        secrets: Arc<dyn Secrets>,
        conversation: Option<&ConversationId>,
        message: OutboundMessage,
    ) -> ExternalAgentResult<ExternalStream> {
        let streaming = self.client.streaming(&*secrets).await?;
        let params = SendMessageParams {
            message: wire_message(&message, conversation),
            configuration: SendConfiguration {
                accepted_output_modes: ACCEPTED_OUTPUT_MODES.map(str::to_string).to_vec(),
                // Without streaming answered at once with the task, which is
                // followed until it ends: its id is known however long it
                // runs (issue 186).
                return_immediately: !streaming,
            },
        };
        if streaming {
            return Ok(translated(
                self.client.stream(&*secrets, method::SEND_STREAMING_MESSAGE, params).await?,
            ));
        }
        let mut response: StreamResponse = self
            .client
            .call(&*secrets, method::SEND_MESSAGE, params)
            .await?
            .map_err(|error| self.client.rejected(error))?;
        match response.task.take_if(|task| task.status.state.works()) {
            Some(task) => {
                let id = TaskId(task.id.clone());
                Ok(self.polled(secrets, Some(task), id))
            }
            None => Ok(translated(Box::pin(once(async move { Ok(response) })))),
        }
    }

    async fn resume(
        &self,
        secrets: Arc<dyn Secrets>,
        task: &TaskId,
    ) -> ExternalAgentResult<ExternalStream> {
        if self.client.streaming(&*secrets).await? {
            Ok(translated(
                self.client
                    .stream(&*secrets, method::SUBSCRIBE_TO_TASK, TaskParams { id: task.0.clone() })
                    .await?,
            ))
        } else {
            Ok(self.polled(secrets, None, task.clone()))
        }
    }

    async fn cancel(&self, secrets: Arc<dyn Secrets>, task: &TaskId) -> ExternalAgentResult<()> {
        let answer = self
            .client
            .call::<IgnoredAny>(&*secrets, method::CANCEL_TASK, TaskParams { id: task.0.clone() })
            .await?;
        match answer {
            Err(error) if error.code == TASK_NOT_CANCELABLE => Ok(()),
            Err(error) => Err(self.client.rejected(error)),
            Ok(_) => Ok(()),
        }
    }

    fn classification(&self) -> Option<Classification> {
        self.classification.clone()
    }
}

/// How the remote agent is given what was said: of the profile, only how
/// senders are marked matters to it (issue 135) - A2A has no place for a
/// sender, so it is marked in the content, as for a model.
impl ModelProfileProvider for A2aAgent {
    fn profile(&self) -> ModelProfile {
        self.profile
    }
}

pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new(A2A_AGENT_KIND)
            .params::<A2aAgentParams>()
            .provides::<dyn ExternalAgent>()
            .provides::<dyn ModelProfileProvider>()
            .uses::<PromptCatalogue>(),
        |descriptor, context| {
            let params = A2aAgentParams::read(&descriptor.params)?;
            context.service::<PromptCatalogue>()?.require_variant(params.prompt_texts)?;
            let component = Arc::new(A2aAgent::new(descriptor.id.clone(), params)?);
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ExternalAgent>(Arc::<A2aAgent>::clone(&component));
            facets.insert::<dyn ModelProfileProvider>(component);
            Ok(facets)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::header::CONTENT_TYPE;
    use axum::http::HeaderMap;
    use axum::response::Response;
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use caelumora_agents::external::{ExternalAgentError, ExternalEvent, Said};
    use caelumora_domain::config::{BackendConfig, VaultConfig};
    use caelumora_domain::secret::{SecretError, SecretResult};
    use caelumora_domain::value::identifier::Identifier;
    use caelumora_domain::value::origin::Origin;
    use caelumora_security::secret::SecretBackend;
    use caelumora_security::secret::SecretManager;
    use caelumora_security::secret::Vault;
    use caelumora_security::AllowAllPolicy;
    use caelumora_security::SecurityContext;
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::future;
    use std::sync::Mutex;
    use std::time::Instant;
    use tokio::net::TcpListener;

    /// The one secret of the tests.
    #[derive(Debug)]
    struct Token;

    #[async_trait]
    impl SecretBackend for Token {
        async fn get_secret(&self, key: &str) -> SecretResult<Option<String>> {
            Ok((key == "HERMES_TOKEN").then(|| "secret-token".to_string()))
        }
    }

    /// What the stub answers and what it was asked.
    #[derive(Default)]
    struct Stub {
        card: Value,
        /// By method: a JSON answer - an array of them in turn, the last
        /// kept - or with `sse` the results streamed.
        answers: HashMap<String, (bool, Value)>,
        asked: Vec<(String, Value, Option<String>, Option<String>)>,
    }

    type Shared = Arc<Mutex<Stub>>;

    async fn card(State(stub): State<Shared>) -> Json<Value> {
        Json(stub.lock().unwrap().card.clone())
    }

    async fn rpc(
        State(stub): State<Shared>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> Response {
        use axum::response::IntoResponse;
        let method = body["method"].as_str().unwrap_or_default().to_string();
        let header =
            |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let answer = {
            let mut stub = stub.lock().unwrap();
            stub.asked.push((
                method.clone(),
                body["params"].clone(),
                header("a2a-version"),
                header("authorization"),
            ));
            stub.answers.get_mut(&method).map(|(sse, answer)| match answer {
                Value::Array(turns) if !*sse && turns.len() > 1 => (false, turns.remove(0)),
                Value::Array(turns) if !*sse => (false, turns[0].clone()),
                _ => (*sse, answer.clone()),
            })
        };
        match answer {
            // A server that takes the request and never answers.
            Some((true, Value::Null)) => future::pending().await,
            Some((true, Value::Array(results))) => {
                let body: String = results
                    .iter()
                    .map(|r| {
                        format!("data: {}\n\n", json!({ "jsonrpc": "2.0", "id": "1", "result": r }))
                    })
                    .collect();
                ([(CONTENT_TYPE, "text/event-stream")], body).into_response()
            }
            Some((_, answer)) => Json(answer).into_response(),
            None => Json(json!({
                "jsonrpc": "2.0",
                "id": "1",
                "error": { "code": -32601, "message": "no such method" },
            }))
            .into_response(),
        }
    }

    /// A stub agent whose card offers JSON-RPC of `version`, streaming or
    /// not, with `answers` by method; and the component that reaches it.
    async fn agent(
        version: &str,
        streaming: bool,
        answers: Vec<(&str, bool, Value)>,
    ) -> (A2aAgent, Shared) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let stub: Shared = Arc::new(Mutex::new(Stub {
            card: json!({
                "name": "stub",
                "supportedInterfaces": [{
                    "url": format!("http://{address}/a2a"),
                    "protocolBinding": "JSONRPC",
                    "protocolVersion": version,
                }],
                "capabilities": { "streaming": streaming },
            }),
            answers: answers.into_iter().map(|(m, sse, v)| (m.to_string(), (sse, v))).collect(),
            asked: Vec::new(),
        }));
        let app = Router::new()
            .route("/.well-known/agent-card.json", get(card))
            .route("/a2a", post(rpc))
            .with_state(Arc::clone(&stub));
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (component(&format!("http://{address}"), None), stub)
    }

    /// The component that reaches the agent at `url`, its card kept for
    /// `refresh_secs` - by default if `None`.
    fn component(url: &str, refresh_secs: Option<u64>) -> A2aAgent {
        let params: A2aAgentParams = serde_json::from_value(json!({
            "endpoint": {
                "url": url,
                "auth": { "type": "bearer", "secret": "test/HERMES_TOKEN" },
                "timeout_secs": 2,
                "refresh_secs": refresh_secs,
            },
        }))
        .unwrap();
        A2aAgent::new("hermes".to_string(), params).unwrap()
    }

    /// The secrets a call is made with: `HERMES_TOKEN` among them, readable by anyone.
    fn secrets() -> Arc<dyn Secrets> {
        let manager = Arc::new(SecretManager::of_test_vault(
            Arc::new(Token),
            Arc::new(AllowAllPolicy::new()),
        ));
        Arc::new(manager.for_context(SecurityContext::default()))
    }

    fn hello() -> OutboundMessage {
        OutboundMessage {
            prompts: Vec::new(),
            said: vec![Said { sender: "alice".to_string(), text: "alice: hello".to_string() }],
            answers: None,
        }
    }

    async fn all(stream: ExternalStream) -> Vec<ExternalEvent> {
        stream.map(|e| e.expect("no error")).collect().await
    }

    fn task(id: &str) -> TaskId {
        TaskId(id.to_string())
    }

    #[test]
    fn the_parameters_name_the_agent_and_how_to_reach_it() {
        let params: A2aAgentParams =
            serde_json::from_value(json!({ "endpoint": { "url": "https://hermes.example/" } }))
                .unwrap();
        assert_eq!(params.timeout(), Duration::from_secs(30));
        assert_eq!(params.refresh(), Duration::from_secs(300));
        assert_eq!(
            (params.sender_format, params.sender_style),
            (SenderFormat::Prefix, SenderStyle::Handle),
            "told who said what (issue 135)"
        );
        assert!(params.message_times, "and when (issue 424)");
        let params: A2aAgentParams = serde_json::from_value(json!({
            "endpoint": { "url": "http://agent.example" },
            "sender_format": "none",
            "sender_style": "name",
            "message_times": false,
        }))
        .unwrap();
        assert_eq!(
            (params.sender_format, params.sender_style, params.message_times),
            (SenderFormat::None, SenderStyle::Name, false)
        );
        assert!(
            serde_json::from_value::<A2aAgentParams>(
                json!({ "endpoint": { "url": "http://agent.example" }, "roles": [] })
            )
            .is_err(),
            "nothing unknown"
        );
        assert!(
            serde_json::from_value::<A2aAgentParams>(
                json!({ "endpoint": { "url": "http://agent.example", "timeout": 3 } })
            )
            .is_err(),
            "nothing unknown in the endpoint"
        );
    }

    #[tokio::test]
    async fn a_streamed_answer_is_told_as_it_comes_and_what_was_said_is_sent_with_version_and_token(
    ) {
        let (agent, stub) = agent(
            "1.0",
            true,
            vec![(
                "SendStreamingMessage",
                true,
                json!([
                    {
                        "task": {
                            "id": "t-1",
                            "contextId": "c-1",
                            "status": { "state": "TASK_STATE_SUBMITTED" },
                        },
                    },
                    {
                        "statusUpdate": {
                            "taskId": "t-1",
                            "contextId": "c-1",
                            "status": {
                                "state": "TASK_STATE_WORKING",
                                "message": { "parts": [{ "text": "thinking" }] },
                            },
                        },
                    },
                    {
                        "artifactUpdate": {
                            "taskId": "t-1",
                            "contextId": "c-1",
                            "artifact": { "artifactId": "a", "parts": [{ "text": "Hel" }] },
                        },
                    },
                    {
                        "artifactUpdate": {
                            "taskId": "t-1",
                            "contextId": "c-1",
                            "artifact": { "artifactId": "a", "parts": [{ "text": "lo." }] },
                            "append": true,
                            "lastChunk": true,
                        },
                    },
                    {
                        "statusUpdate": {
                            "taskId": "t-1",
                            "contextId": "c-1",
                            "status": { "state": "TASK_STATE_COMPLETED" },
                        },
                    },
                ]),
            )],
        )
        .await;

        let events = all(agent.send(secrets(), None, hello()).await.unwrap()).await;
        assert_eq!(
            events,
            vec![
                ExternalEvent::Conversation(ConversationId("c-1".to_string())),
                ExternalEvent::Started(task("t-1")),
                ExternalEvent::Partial("Hel".to_string()),
                ExternalEvent::Message("Hello.".to_string()),
                ExternalEvent::Completed,
            ],
            "the conversation once, no progress text, the artifact whole at its last chunk"
        );

        let asked = stub.lock().unwrap().asked.clone();
        let (method, params, version, authorization) = &asked[0];
        assert_eq!(method, "SendStreamingMessage");
        assert_eq!(version.as_deref(), Some("1.0"));
        assert_eq!(authorization.as_deref(), Some("Bearer secret-token"));
        assert_eq!(params["message"]["role"], "ROLE_USER");
        assert_eq!(params["message"]["parts"][0]["text"], "alice: hello");
        assert!(
            params["message"].get("contextId").is_none(),
            "the remote agent opens the conversation"
        );
    }

    #[tokio::test]
    async fn without_streaming_the_answer_is_waited_for_and_a_reply_continues_the_task() {
        let (agent, stub) = agent(
            "1.0",
            false,
            vec![(
                "SendMessage",
                false,
                json!({ "jsonrpc": "2.0", "id": "1", "result": {
            "task": {
                "id": "t-1",
                "contextId": "c-1",
                "status": {
                    "state": "TASK_STATE_INPUT_REQUIRED",
                    "message": { "role": "ROLE_AGENT", "parts": [{ "text": "Which city?" }] },
                },
            }
        } }),
            )],
        )
        .await;
        let conversation = ConversationId("c-1".to_string());
        let reply = OutboundMessage { answers: Some(task("t-1")), ..hello() };

        let events = all(agent.send(secrets(), Some(&conversation), reply).await.unwrap()).await;
        assert_eq!(
            events,
            vec![
                ExternalEvent::Conversation(conversation),
                ExternalEvent::Started(task("t-1")),
                ExternalEvent::InputRequired("Which city?".to_string())
            ]
        );
        let params = stub.lock().unwrap().asked[0].1.clone();
        assert_eq!(
            (params["message"]["contextId"].as_str(), params["message"]["taskId"].as_str()),
            (Some("c-1"), Some("t-1"))
        );
    }

    #[tokio::test]
    async fn a_streamed_request_its_server_never_answers_ends_after_the_timeout() {
        let (agent, _) =
            agent("1.0", true, vec![("SendStreamingMessage", true, Value::Null)]).await;
        let started = Instant::now();
        let error =
            agent.send(secrets(), None, hello()).await.err().expect("no answer").to_string();
        assert!(error.contains("no answer within 2 s"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// The methods the stub was asked, in turn.
    fn methods(stub: &Shared) -> Vec<String> {
        stub.lock().unwrap().asked.iter().map(|(method, ..)| method.clone()).collect()
    }

    #[tokio::test]
    async fn the_card_is_read_again_once_it_is_older_than_its_time_to_keep_it() {
        let (kept, stub) = agent("1.0", false, Vec::new()).await;
        let interface = stub.lock().unwrap().card["supportedInterfaces"][0]["url"]
            .as_str()
            .unwrap()
            .to_string();
        let refreshed = component(interface.trim_end_matches("/a2a"), Some(0));
        let _ = kept.send(secrets(), None, hello()).await;
        let _ = refreshed.send(secrets(), None, hello()).await;

        stub.lock().unwrap().card["capabilities"]["streaming"] = json!(true);
        let _ = kept.send(secrets(), None, hello()).await;
        let _ = refreshed.send(secrets(), None, hello()).await;
        assert_eq!(
            methods(&stub),
            ["SendMessage", "SendMessage", "SendMessage", "SendStreamingMessage"],
            "the change seen only where the card was kept for no time"
        );
    }

    #[tokio::test]
    async fn an_agent_not_reached_where_its_card_said_has_its_card_read_again() {
        let (agent, stub) = agent("1.0", false, Vec::new()).await;
        let interface = stub.lock().unwrap().card["supportedInterfaces"][0]["url"].clone();
        stub.lock().unwrap().card["supportedInterfaces"][0]["url"] =
            json!("http://127.0.0.1:1/a2a");
        let error =
            agent.send(secrets(), None, hello()).await.err().expect("nobody there").to_string();
        assert!(error.contains("cannot reach the external agent"), "{error}");

        stub.lock().unwrap().card["supportedInterfaces"][0]["url"] = interface;
        let _ = agent.send(secrets(), None, hello()).await;
        assert_eq!(methods(&stub), ["SendMessage"], "reached where the card says now");
    }

    #[tokio::test]
    async fn a_task_is_resumed_cancelled_and_a_task_past_cancelling_is_no_error() {
        let (agent, _) = agent(
            "1.0",
            true,
            vec![
                (
                    "SubscribeToTask",
                    true,
                    json!([{
                        "statusUpdate": {
                            "taskId": "t-1",
                            "status": {
                                "state": "TASK_STATE_COMPLETED",
                                "message": { "parts": [{ "text": "Done." }] },
                            },
                        },
                    }]),
                ),
                (
                    "CancelTask",
                    false,
                    json!({
                        "jsonrpc": "2.0",
                        "id": "1",
                        "error": { "code": TASK_NOT_CANCELABLE, "message": "it has ended" },
                    }),
                ),
            ],
        )
        .await;
        assert_eq!(
            all(agent.resume(secrets(), &task("t-1")).await.unwrap()).await,
            vec![ExternalEvent::Message("Done.".to_string()), ExternalEvent::Completed]
        );
        agent.cancel(secrets(), &task("t-1")).await.expect("past cancelling is no error");
    }

    #[tokio::test]
    async fn without_streaming_a_long_task_is_answered_at_once_and_followed_until_it_ends() {
        let task_in = |state: &str, artifacts: Value| {
            json!({
                "jsonrpc": "2.0",
                "id": "1",
                "result": {
                    "task": {
                        "id": "t-1",
                        "contextId": "c-1",
                        "status": { "state": state },
                        "artifacts": artifacts,
                    },
                },
            })
        };
        let ended = json!({
            "jsonrpc": "2.0",
            "id": "1",
            "result": {
                "id": "t-1",
                "contextId": "c-1",
                "status": { "state": "TASK_STATE_COMPLETED" },
                "artifacts": [{ "artifactId": "a", "parts": [{ "text": "Done." }] }],
            },
        });
        let (agent, stub) = agent(
            "1.0",
            false,
            vec![
                ("SendMessage", false, task_in("TASK_STATE_SUBMITTED", json!([]))),
                ("GetTask", false, ended),
            ],
        )
        .await;

        let events = all(agent.send(secrets(), None, hello()).await.unwrap()).await;
        assert_eq!(
            events,
            vec![
                ExternalEvent::Conversation(ConversationId("c-1".to_string())),
                ExternalEvent::Started(task("t-1")),
                ExternalEvent::Message("Done.".to_string()),
                ExternalEvent::Completed,
            ]
        );
        let asked = stub.lock().unwrap().asked.clone();
        assert_eq!(
            asked[0].1["configuration"]["returnImmediately"], true,
            "the request is not held open while the task runs"
        );
        assert_eq!(
            asked.iter().map(|(method, ..)| method.as_str()).collect::<Vec<_>>(),
            vec!["SendMessage", "GetTask"]
        );
    }

    #[tokio::test]
    async fn without_streaming_a_task_is_resumed_by_asking_until_it_ends() {
        let task_in = |state: &str| {
            json!({
                "jsonrpc": "2.0",
                "id": "1",
                "result": {
                    "id": "t-1",
                    "contextId": "c-1",
                    "status": { "state": state },
                    "artifacts": [{ "artifactId": "a", "parts": [{ "text": "Done." }] }],
                },
            })
        };
        let (agent, stub) = agent(
            "1.0",
            false,
            vec![(
                "GetTask",
                false,
                json!([
                    task_in("TASK_STATE_WORKING"),
                    task_in("TASK_STATE_WORKING"),
                    task_in("TASK_STATE_COMPLETED")
                ]),
            )],
        )
        .await;

        let events = all(agent.resume(secrets(), &task("t-1")).await.unwrap()).await;
        assert_eq!(
            events,
            vec![
                ExternalEvent::Conversation(ConversationId("c-1".to_string())),
                ExternalEvent::Started(task("t-1")),
                ExternalEvent::Message("Done.".to_string()),
                ExternalEvent::Completed,
            ],
            "started once while it works, what came of it once it ends"
        );
        assert_eq!(
            stub.lock().unwrap().asked.iter().filter(|(method, ..)| method == "GetTask").count(),
            3
        );
    }

    #[tokio::test]
    async fn an_agent_that_cannot_be_reached_or_speaks_no_a2a_1_is_refused_when_asked() {
        // Nobody listens there: built all the same.
        let gone = component("http://127.0.0.1:9", None);
        let unreachable =
            gone.send(secrets(), None, hello()).await.err().expect("nobody there").to_string();
        assert!(
            unreachable.contains("cannot reach the external agent at http://127.0.0.1:9"),
            "{unreachable}"
        );
        let secret = component("http://user:secret@127.0.0.1:9/a2a.json?key=secret", None);
        let unreachable =
            secret.send(secrets(), None, hello()).await.err().expect("nobody there").to_string();
        assert!(
            unreachable.contains("at http://127.0.0.1:9/a2a.json")
                && !unreachable.contains("secret"),
            "{unreachable}"
        );

        let (old, _) = agent("0.3", true, vec![]).await;
        let refused = old.send(secrets(), None, hello()).await.err().expect("not 1.x").to_string();
        assert!(
            refused.contains("no JSON-RPC interface of A2A 1.x, only JSONRPC 0.3"),
            "{refused}"
        );
    }

    /// Issue 310: the credential goes to the interface the card names, so its vault's origins are
    /// asked for that, not for the endpoint - a card that sends it elsewhere is refused it.
    #[tokio::test]
    async fn a_card_naming_an_interface_where_the_vault_does_not_send_its_credential_is_refused_it()
    {
        let (agent, stub) = agent("1.0", false, vec![]).await;
        let card_url = stub.lock().unwrap().card["supportedInterfaces"][0]["url"].clone();
        let endpoint = card_url.as_str().unwrap().trim_end_matches("/a2a").to_string();
        let elsewhere = card_url.as_str().unwrap().replace("127.0.0.1", "localhost");
        stub.lock().unwrap().card["supportedInterfaces"][0]["url"] = json!(elsewhere);
        let origins = Some(vec![Origin::new(&endpoint).unwrap()]);
        let backend = BackendConfig::new("test", Value::Null);
        let config = VaultConfig { origins, ..VaultConfig::new(backend) };
        let vaults = [(Identifier::new("test").unwrap(), Vault::new(Arc::new(Token), &config))];
        let manager =
            SecretManager::new(vaults.into_iter().collect(), Arc::new(AllowAllPolicy::new()));
        let secrets = Arc::new(manager.unwrap()).for_context(SecurityContext::default());

        let refused = agent.send(Arc::new(secrets), None, hello()).await.err().expect("refused");
        assert!(
            matches!(
                &refused,
                ExternalAgentError::Credential { source: SecretError::NotSentTo { .. }, .. }
            ),
            "{refused:?}"
        );
        assert!(stub.lock().unwrap().asked.is_empty(), "nothing sent there");
    }

    #[tokio::test]
    async fn a_refused_request_says_why() {
        let (agent, _) = agent(
            "1.0",
            false,
            vec![(
                "SendMessage",
                false,
                json!({
                    "jsonrpc": "2.0",
                    "id": "1",
                    "error": { "code": -32603, "message": "boom" },
                }),
            )],
        )
        .await;
        let refused =
            agent.send(secrets(), None, hello()).await.err().expect("refused").to_string();
        assert!(refused.contains("rejected the request: boom (-32603)"), "{refused}");
    }
}
