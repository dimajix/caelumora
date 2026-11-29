//! The facet through which an external agent is reached (issue 179): an
//! agent that runs elsewhere and takes part in a channel through an
//! `ExternalAgentActor`. The facet says nothing of the protocol, and the
//! actor knows only the facet: a protocol is a component kind in a crate of
//! its own - A2A is `a2a_agent` in `caelumora-a2a` (issue 326).
//!
//! The remote agent is given what was said in the channel and answers as it
//! sees fit. What it is given becomes a *task* of the remote agent, within a
//! *conversation* it keeps with the channel; both are opaque handles of the
//! remote side (`ConversationId`, `TaskId`), which the actor stores.

use async_trait::async_trait;
use caelumora_api::component::LibraryComponents;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::external_agent::{ConversationId, TaskId};
use caelumora_domain::secret::{SecretError, Secrets};
use futures::stream::BoxStream;
use std::fmt::Debug;
use std::sync::Arc;

/// What one participant said, as the remote agent is given it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The name the channel knows the speaker by - for a protocol that can
    /// carry a sender itself; A2A cannot (issue 135), so `text` names them.
    pub sender: String,
    /// What they said, as the remote agent is given it: marked with the
    /// sender as the component's profile says - or, what was given to the agent
    /// to read, worded as given (issue 539).
    pub text: String,
}

/// One request to the remote agent: what was said since it was last asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundMessage {
    /// The prompt parts of the agent's personality the remote agent was not
    /// given yet, such as who is in the channel (issue 204): the frame of
    /// what was said, given before it.
    pub prompts: Vec<String>,
    pub said: Vec<Said>,
    /// The task that asked for input and is answered by this message, if
    /// any; otherwise the message begins a task of its own.
    pub answers: Option<TaskId>,
}

/// What comes back from the remote agent, in the order it comes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExternalEvent {
    /// The conversation the request belongs to - the one it was sent in, or
    /// the one the remote agent opened for it.
    Conversation(ConversationId),
    /// The remote agent took the request on as this task.
    Started(TaskId),
    /// A piece of an answer still being written, to be appended to the
    /// pieces before it.
    Partial(String),
    /// A whole message or artifact of the answer.
    Message(String),
    /// The remote agent asks something back; the task stays open until it is
    /// answered (`OutboundMessage::answers`). Ends the stream.
    InputRequired(String),
    /// The task is done. Ends the stream.
    Completed,
    /// The task was cancelled, by us or by the remote agent. Ends the stream.
    Canceled,
    /// The remote agent failed the task or refused it, for the reason given.
    /// Ends the stream.
    Failed(String),
}

impl ExternalEvent {
    /// Whether nothing comes after this event on its stream.
    pub fn ends_stream(&self) -> bool {
        matches!(
            self,
            ExternalEvent::InputRequired(_)
                | ExternalEvent::Completed
                | ExternalEvent::Canceled
                | ExternalEvent::Failed(_)
        )
    }
}

/// A failure talking to the remote agent - not the remote agent failing a
/// task, which is `ExternalEvent::Failed`. Every variant names the endpoint,
/// with any credentials stripped from it (`caelumora_domain::remote::redact_endpoint`), so
/// that the message is actionable on its own; it is shown to users when a
/// response fails (issue 02).
#[derive(Debug, thiserror::Error)]
pub enum ExternalAgentError {
    /// The remote agent could not be reached or the connection broke.
    #[error("cannot reach the external agent at {endpoint}: {reason}")]
    Connection { endpoint: String, reason: String },
    /// The remote agent answered the request with an error of its protocol.
    #[error("the external agent at {endpoint} rejected the request: {message}")]
    Rejected { endpoint: String, message: String },
    /// The response could not be understood.
    #[error("invalid response from the external agent at {endpoint}: {reason}")]
    InvalidResponse { endpoint: String, reason: String },
    /// The remote agent does not know the task asked about (issue 591): it never had it, or it
    /// forgot it - the one failure after which an open task is not followed again.
    #[error("the external agent at {endpoint} does not know the task")]
    UnknownTask { endpoint: String },
    /// The credential for the remote agent could not be had. Why is for the
    /// log: it names the secret's key.
    #[error("no usable credential for the external agent at {endpoint}")]
    Credential {
        endpoint: String,
        #[source]
        source: SecretError,
    },
}

pub type ExternalAgentResult<T> = Result<T, ExternalAgentError>;

/// What comes back from the remote agent for one request, until an event
/// that ends it (`ExternalEvent::ends_stream`). Dropping it abandons the
/// request, not the task: a task that goes on is cancelled with
/// `ExternalAgent::cancel`.
pub type ExternalStream = BoxStream<'static, ExternalAgentResult<ExternalEvent>>;

/// An agent that runs elsewhere, as an external personality reaches it (issue 179). Every call
/// carries the secrets that may be read in the name it is made in, bound by the kernel
/// (`ActorRuntime::secrets`, issue 516), so that credentials are resolved for whoever acts -
/// shared, as what follows a task after the call resolves them too.
#[async_trait]
pub trait ExternalAgent: Send + Sync + Debug {
    /// Hands `message` to the remote agent within `conversation` - `None` lets it open one, which
    /// the stream then names (`ExternalEvent::Conversation`) - and streams what comes back. A
    /// message that answers a task the remote agent does not know fails with
    /// `ExternalAgentError::UnknownTask` (issue 591).
    async fn send(
        &self,
        secrets: Arc<dyn Secrets>,
        conversation: Option<&ConversationId>,
        message: OutboundMessage,
    ) -> ExternalAgentResult<ExternalStream>;

    /// Re-attaches to `task`, left open by an earlier request - after a restart, or once following
    /// it broke off - and streams what comes back from where it stands now. A task that ended
    /// meanwhile yields its end at once. A task the remote agent does not know fails with
    /// `ExternalAgentError::UnknownTask`, as the call or in its stream: the one failure after which
    /// the task is given up rather than followed again (issue 591).
    async fn resume(
        &self,
        secrets: Arc<dyn Secrets>,
        task: &TaskId,
    ) -> ExternalAgentResult<ExternalStream>;

    /// Asks the remote agent to cancel `task`. A task that cannot be
    /// cancelled any more - it has ended - is no error.
    async fn cancel(&self, secrets: Arc<dyn Secrets>, task: &TaskId) -> ExternalAgentResult<()>;

    /// How what the remote agent brings in itself is classified, if the
    /// component is configured with a classification; otherwise as the
    /// channel. Its answers are classified as what their work has seen -
    /// this and all it was given (`Work::label`, issue 212).
    fn classification(&self) -> Option<Classification>;
}

/// Registers `ExternalAgent` with `registry`, as a facet of which an external personality has
/// exactly one. It has no default: a remote agent is always named, and a personality that names
/// none fails to build where its agent asks for it. The kinds that provide it are registered by the
/// libraries of their protocols.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.single::<dyn ExternalAgent>(None)
}

/// Stand-ins for a remote agent, for the tests of what uses the facet, of this crate and of
/// others (issue 591).
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use super::*;
    use caelumora_api::component::{ComponentFacets, ComponentKind};
    use caelumora_api::model::ModelProfileProvider;
    use caelumora_domain::context::ModelProfile;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_kernel::component::ComponentRegistry;
    #[cfg(test)]
    use caelumora_security::secret::USE;
    #[cfg(test)]
    use caelumora_security::{AccessPolicy, ActionType, SecurityContext, Verb};
    use futures::stream;
    use futures::StreamExt;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use tokio::sync::Semaphore;

    /// The secret a scripted remote agent reads with every call, so that in whose name it was
    /// called is asked of the policy (using its vault), as a credential is.
    const CALLED_AS: &str = "test/CALLED_AS";

    /// The access policy a test of a scripted remote agent runs with: it allows everything, and
    /// keeps the context of every use of a secret - of `CALLED_AS`, in whose name the remote agent
    /// was called (issue 516).
    #[cfg(test)]
    #[derive(Debug, Default)]
    pub(crate) struct CallsRead(Mutex<Vec<SecurityContext>>);

    #[cfg(test)]
    #[async_trait]
    impl AccessPolicy for CallsRead {
        async fn check(&self, context: &SecurityContext, action: ActionType<'_>) -> bool {
            let using = matches!(
                action,
                ActionType::Entity { kind, verb: Verb::Custom(verb), .. }
                    if kind == SecretRef::KIND && *verb == USE
            );
            if using {
                self.0
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .push(context.clone());
            }
            true
        }
    }

    /// A remote agent that answers each request with the next of its
    /// scripted event lists, and records what it was given. A script that
    /// ends without an event that ends the stream leaves the task working:
    /// nothing more comes - what a cancel has to interrupt. So does a
    /// request with no script left.
    #[derive(Debug, Default)]
    pub struct ScriptedExternalAgent {
        answers: Mutex<VecDeque<Vec<ExternalAgentResult<ExternalEvent>>>>,
        resumed: Mutex<VecDeque<Vec<ExternalAgentResult<ExternalEvent>>>>,
        /// What the next calls of `resume` fail with, before any is answered with a stream.
        resume_failures: Mutex<VecDeque<ExternalAgentError>>,
        /// Every request, with the conversation it was sent in.
        pub sent: Mutex<Vec<(Option<ConversationId>, OutboundMessage)>>,
        /// Every task it was asked to cancel.
        pub(crate) cancelled: Mutex<Vec<TaskId>>,
        /// Every call, in order.
        calls: Mutex<Vec<&'static str>>,
        /// In whose name it was called, if its runtime runs under it (`called_as`).
        #[cfg(test)]
        pub(crate) read: Arc<CallsRead>,
        /// How many requests to come cannot reach it.
        unreachable: Mutex<usize>,
        /// How it classifies what it brings in itself.
        declared: Option<Classification>,
        /// How it is given what was said.
        profile: ModelProfile,
        /// What each stream it answers with - of a request, or of a task followed - waits for,
        /// one permit each, if anything: a slow remote agent.
        gate: Option<Arc<Semaphore>>,
    }

    impl ScriptedExternalAgent {
        /// A remote agent answering its requests with `answers`, in order.
        pub fn answering(answers: Vec<Vec<ExternalAgentResult<ExternalEvent>>>) -> Self {
            Self { answers: Mutex::new(answers.into()), ..Self::default() }
        }

        /// Answers `resume` with `events`, once per call, in order.
        pub fn resuming(self, events: Vec<Vec<ExternalAgentResult<ExternalEvent>>>) -> Self {
            Self { resumed: Mutex::new(events.into()), ..self }
        }

        /// Begins each stream it answers with - of a request, or of a task followed - only once
        /// `gate` gives it a permit.
        pub fn gated(self, gate: Arc<Semaphore>) -> Self {
            Self { gate: Some(gate), ..self }
        }

        /// Records `call`, made with `secrets`, reading `CALLED_AS` of them: whether there is such
        /// a secret does not matter, in whose name it is asked does.
        #[expect(clippy::unwrap_used, reason = "test code: `CALLED_AS` is a reference to a secret")]
        async fn called(&self, call: &'static str, secrets: &dyn Secrets) {
            let _ = secrets
                .resolve(&SecretRef::new(CALLED_AS).unwrap(), "https://remote.example")
                .await;
            self.calls.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(call);
        }

        /// `stream`, begun once its gate gives it a permit, if it has one (`gated`).
        fn opened(&self, stream: ExternalStream) -> ExternalStream {
            let Some(gate) = self.gate.clone() else { return stream };
            let opened = stream::once(async move {
                if let Ok(permit) = gate.acquire_owned().await {
                    permit.forget();
                }
            });
            Box::pin(opened.filter_map(|()| async { None }).chain(stream))
        }

        /// The next stream of `script`: its events, and then open - but a stream with an error
        /// among them ends after them, as a remote agent's stream ends that breaks.
        fn next(
            script: &Mutex<VecDeque<Vec<ExternalAgentResult<ExternalEvent>>>>,
        ) -> ExternalStream {
            let next = script.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pop_front();
            let events = next.unwrap_or_default();
            if events.iter().any(Result::is_err) {
                return Box::pin(stream::iter(events));
            }
            Box::pin(stream::iter(events).chain(stream::pending()))
        }
    }

    /// What the tests of this crate make of a scripted remote agent besides: how it fails to be
    /// reached or followed, what it declares, how it is given what was said, and in whose name it
    /// was called.
    #[cfg(test)]
    impl ScriptedExternalAgent {
        /// Fails the next calls of `resume` with `failures`, one per call, in order, before it
        /// answers any with a stream.
        pub(crate) fn failing_to_resume(self, failures: Vec<ExternalAgentError>) -> Self {
            Self { resume_failures: Mutex::new(failures.into()), ..self }
        }

        /// Declares what it brings in itself classified `classification`.
        pub(crate) fn declaring(self, classification: Classification) -> Self {
            Self { declared: Some(classification), ..self }
        }

        /// Is given what was said as `profile` says.
        pub(crate) fn marking(self, profile: ModelProfile) -> Self {
            Self { profile, ..self }
        }

        /// Cannot be reached by the next `requests`: they fail before
        /// anything is sent, and are not recorded.
        pub(crate) fn unreachable_for(self, requests: usize) -> Self {
            Self { unreachable: Mutex::new(requests), ..self }
        }

        /// In whose name it was called, for every call: the call and the context its secrets were
        /// bound to - as `read` saw it, the policy of its runtime.
        pub(crate) fn called_as(&self) -> Vec<(&'static str, SecurityContext)> {
            let calls = self.calls.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let read = self.read.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            assert_eq!(calls.len(), read.len(), "one read of its secrets per call, under `read`");
            calls.iter().copied().zip(read.iter().cloned()).collect()
        }
    }

    #[async_trait]
    impl ExternalAgent for ScriptedExternalAgent {
        async fn send(
            &self,
            secrets: Arc<dyn Secrets>,
            conversation: Option<&ConversationId>,
            message: OutboundMessage,
        ) -> ExternalAgentResult<ExternalStream> {
            self.called("send", &*secrets).await;
            let mut unreachable =
                self.unreachable.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if *unreachable > 0 {
                *unreachable -= 1;
                return Err(ExternalAgentError::Connection {
                    endpoint: "https://agent.example".to_string(),
                    reason: "refused".to_string(),
                });
            }
            drop(unreachable);
            self.sent
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((conversation.cloned(), message));
            Ok(self.opened(Self::next(&self.answers)))
        }

        async fn resume(
            &self,
            secrets: Arc<dyn Secrets>,
            _: &TaskId,
        ) -> ExternalAgentResult<ExternalStream> {
            self.called("resume", &*secrets).await;
            let mut failures =
                self.resume_failures.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match failures.pop_front() {
                Some(failure) => Err(failure),
                None => Ok(self.opened(Self::next(&self.resumed))),
            }
        }

        async fn cancel(
            &self,
            secrets: Arc<dyn Secrets>,
            task: &TaskId,
        ) -> ExternalAgentResult<()> {
            self.called("cancel", &*secrets).await;
            self.cancelled
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(task.clone());
            Ok(())
        }

        fn classification(&self) -> Option<Classification> {
            self.declared.clone()
        }
    }

    impl ModelProfileProvider for ScriptedExternalAgent {
        fn profile(&self) -> ModelProfile {
            self.profile
        }
    }

    /// `remote`, as the components of the kind `kind` - the remote agent an external personality's
    /// agents are -, registered with `registry`.
    ///
    /// # Errors
    /// `RegisteredTwice` if what it registers is registered already.
    pub fn register_remote(
        registry: &mut ComponentRegistry,
        kind: &str,
        remote: Arc<ScriptedExternalAgent>,
    ) -> Result<(), RegisteredTwice> {
        registry.register(
            ComponentKind::new(kind)
                .provides::<dyn ExternalAgent>()
                .provides::<dyn ModelProfileProvider>(),
            move |_, _| {
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn ExternalAgent>(Arc::<ScriptedExternalAgent>::clone(&remote));
                facets.insert::<dyn ModelProfileProvider>(Arc::<ScriptedExternalAgent>::clone(
                    &remote,
                ));
                Ok(facets)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::testing::ScriptedExternalAgent;
    use super::*;
    use caelumora_domain::value::secret_ref::SecretRef;
    use caelumora_security::secret::SecretManager;
    use caelumora_security::{AllowAllPolicy, SecurityContext};
    use futures::StreamExt;
    use std::time::Duration;
    use tokio::time;

    fn hello() -> OutboundMessage {
        OutboundMessage {
            prompts: Vec::new(),
            said: vec![Said { sender: "alice".to_string(), text: "hello".to_string() }],
            answers: None,
        }
    }

    #[test]
    fn only_the_end_of_a_task_or_a_question_ends_a_stream() {
        assert!(!ExternalEvent::Started(TaskId("t".to_string())).ends_stream());
        assert!(!ExternalEvent::Partial("he".to_string()).ends_stream());
        assert!(!ExternalEvent::Message("hello".to_string()).ends_stream());
        assert!(ExternalEvent::InputRequired("who?".to_string()).ends_stream());
        assert!(ExternalEvent::Completed.ends_stream());
        assert!(ExternalEvent::Canceled.ends_stream());
        assert!(ExternalEvent::Failed("no".to_string()).ends_stream());
    }

    #[test]
    fn a_failed_credential_does_not_name_its_secret() {
        let error = ExternalAgentError::Credential {
            endpoint: "https://agent.example".to_string(),
            source: SecretError::NotFound(SecretRef::new("local/HERMES_TOKEN").unwrap()),
        };
        assert!(!error.to_string().contains("HERMES_TOKEN"), "{error}");
        assert!(error.to_string().contains("https://agent.example"), "{error}");
    }

    #[tokio::test]
    async fn the_scripted_agent_answers_in_order_and_records_what_it_was_given() {
        let task = TaskId("t-1".to_string());
        let agent = ScriptedExternalAgent::answering(vec![vec![
            Ok(ExternalEvent::Conversation(ConversationId("c-1".to_string()))),
            Ok(ExternalEvent::Started(task.clone())),
            Ok(ExternalEvent::Message("hi".to_string())),
            Ok(ExternalEvent::Completed),
        ]])
        .resuming(vec![vec![Ok(ExternalEvent::Completed)]]);
        let secrets = || -> Arc<dyn Secrets> {
            let manager = SecretManager::without_vaults(Arc::new(AllowAllPolicy::new()));
            Arc::new(Arc::new(manager).for_context(SecurityContext::default()))
        };

        let events: Vec<_> =
            agent.send(secrets(), None, hello()).await.unwrap().take(4).collect().await;
        assert_eq!(events.len(), 4);
        assert!(matches!(events.last(), Some(Ok(ExternalEvent::Completed))));
        assert_eq!(agent.sent.lock().unwrap().as_slice(), &[(None, hello())]);

        let resumed: Vec<_> = agent.resume(secrets(), &task).await.unwrap().take(1).collect().await;
        assert!(
            matches!(resumed.as_slice(), [Ok(ExternalEvent::Completed)]),
            "resuming has a script of its own"
        );

        agent.cancel(secrets(), &task).await.unwrap();
        assert_eq!(agent.cancelled.lock().unwrap().as_slice(), &[task]);

        let mut nothing_left = agent.send(secrets(), None, hello()).await.unwrap();
        let waited = time::timeout(Duration::from_millis(20), nothing_left.next()).await;
        assert!(waited.is_err(), "with no script left, the answer never comes");
    }
}
