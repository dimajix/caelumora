//! `AgentWork`: the kernel's implementation of a piece of work of an agent as the agent side is
//! given it (`caelumora_api::runtime::WorkRuntime`, issue 644).

use super::call_policy::CallPolicy;
use super::{Kernel, ParticipantRuntime};
use crate::view::{SessionView, Viewer, Views};
use anyhow::anyhow;
use async_trait::async_trait;
use caelumora_api::component::Face;
use caelumora_api::error::AttachmentResult;
use caelumora_api::reader::{ChannelReader, SessionReader, ViewError, ViewResult};
use caelumora_api::runtime::{CallPermit, WorkRuntime};
use caelumora_api::staging::{CommitError, CommitResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::approval::{ApprovalDecision, ApprovalRuleId};
use caelumora_domain::confidentiality::{Classification, Place};
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::message::MessageId;
use caelumora_domain::operation::Invoker;
use caelumora_domain::question::{QuestionError, Questions};
use caelumora_domain::secret::Secrets;
use caelumora_domain::tool::{ToolCall, ToolContent};
use caelumora_domain::turn::StagedChanges;
use caelumora_domain::type_map::{ErasedArc, TypeKey};
use caelumora_security::SecurityContext;
use std::sync::Arc;
use tracing::warn;

/// A piece of work of an agent in its channel (issue 644): its participant's runtime, which builds
/// the context of each call (issue 516), bound to the initiator the work names and the
/// classification it reads from.
#[derive(Debug)]
pub(super) struct AgentWork {
    /// The kernel of the process, whose services it answers by - held, as the agent's runtime
    /// holds it.
    kernel: Arc<Kernel>,
    participant: ParticipantRuntime,
    /// Who began the chain the work answers: for the record, never for rights.
    initiator: ActorId,
    /// The classification it reads from: its channel's as the work began, or as it is now for the
    /// agent's own work (`ActorRuntime::own_work`).
    classification: Classification,
}

impl AgentWork {
    /// The work of the agent `participant` is the runtime of, for `initiator`, reading from its
    /// channel at `classification`.
    pub(super) fn new(
        participant: ParticipantRuntime,
        initiator: ActorId,
        classification: Classification,
    ) -> Self {
        let kernel = Arc::clone(participant.kernel());
        Self { kernel, participant, initiator, classification }
    }

    /// The context the agent acts in now, for the work's initiator
    /// (`ParticipantRuntime::acting_for`).
    fn acting(&self) -> SecurityContext {
        self.participant.acting_for(self.initiator)
    }

    /// The views the work reads through: in its context, from its place. `None` while the channel
    /// is still being built or once it or its session is gone.
    fn views(&self) -> Option<Views> {
        let session_loop = self.participant.channel_loop()?.session_loop()?;
        let channel = self.participant.channel_id;
        let classification = self.classification.clone();
        let from = Place { channel, classification, session: session_loop.privacy() };
        Some(session_loop.views(Viewer::from_place(self.acting(), from)))
    }

    /// The agent's session as the work reads it from its channel (`views`), asking `GetSession`:
    /// what the work reads elsewhere and what its extensions are made from. `None` while the
    /// channel is not attached to its session, or once either is gone.
    ///
    /// # Errors
    /// The agent may not read it, or reading it failed.
    async fn session_view(&self) -> ViewResult<Option<SessionView>> {
        let Some(views) = self.views() else { return Ok(None) };
        views.session(self.participant.session_id).await.map(Some)
    }

    /// The extension of the type `key` names, bound as `face`, that a plugin or the kernel binds to
    /// the work (`KernelBuilder::extend_readers`, `extend_writers`): the service, acting as
    /// `session` reads. Its session is reached as `session` reaches it - asking `GetSession` - and
    /// not handed out. `None` if none is bound as that face, if it is not offered there, if the
    /// agent may not read its session or reading it failed - either logged, since the work goes
    /// on without the service -, or while the channel is not attached to it.
    async fn extension_of(&self, face: Face, key: TypeKey) -> Option<ErasedArc> {
        let session = match self.session_view().await {
            Ok(session) => session?,
            Err(e) => {
                warn!(
                    actor = %self.participant.actor,
                    "The session of a work could not be read for its services: {e}"
                );
                return None;
            }
        };
        self.kernel.extensions().made(face, key, session).await
    }

    /// The policy of the agent's calls in its channel (issue 645): the access policy, and the
    /// rules of the system, its session and its channel as they stand now.
    fn call_policy(&self) -> CallPolicy {
        CallPolicy::new(
            Arc::clone(self.kernel.access_policy()),
            Arc::clone(self.kernel.approval_rules()),
            self.participant.session_controller().load(),
            self.participant.channel_controller().load(),
        )
    }

    /// The agreement of the person who invoked `call`, where one did and answers for the agent
    /// (`CallPolicy::agreement`): asked in their context as the channel admits what they send,
    /// named as the channel names them. `None` for a call no person invoked, and where the channel
    /// does not run, the agent cannot be read or the person no longer takes part: then nobody
    /// agreed.
    async fn agreement(&self, policy: &CallPolicy, call: &ToolCall) -> Option<ApprovalDecision> {
        let Invoker::Person(person) = call.invoker else { return None };
        let running = self.participant.channel_loop()?;
        let name = running.actor(person)?.name().to_string();
        let agent = self.participant.actor.as_agent_id()?;
        let attributes = match self.participant.agent_attributes(agent).await {
            Ok(attributes) => attributes,
            Err(e) => {
                warn!(%agent, "The agent of a call a person invoked could not be read: {e}");
                return None;
            }
        };
        policy.agreement(person, &running.context_of(person), name, &attributes).await
    }
}

#[async_trait]
impl WorkRuntime for AgentWork {
    async fn session(&self) -> ViewResult<Option<Box<dyn SessionReader>>> {
        let session = self.session_view().await?;
        Ok(session.map(|session| Box::new(session) as Box<dyn SessionReader>))
    }

    async fn channel(&self) -> ViewResult<Option<Box<dyn ChannelReader>>> {
        let Some(views) = self.views() else { return Ok(None) };
        let (session, channel) = (self.participant.session_id, self.participant.channel_id);
        Ok(Some(Box::new(views.channel(session, channel).await?)))
    }

    async fn reader_of(&self, key: TypeKey) -> Option<ErasedArc> {
        self.extension_of(Face::Reader, key).await
    }

    async fn writer_of(&self, key: TypeKey) -> Option<ErasedArc> {
        self.extension_of(Face::Writer, key).await
    }

    async fn commit_staged(
        &self,
        staged: &StagedChanges,
        kind: &str,
        after: MessageId,
    ) -> CommitResult<()> {
        let reached = self.session_view().await;
        let session = reached
            .map_err(CommitError::Unreachable)?
            .ok_or_else(|| CommitError::NotOffered(kind.to_string()))?;
        self.kernel.extensions().commit(session, staged, kind, after).await
    }

    async fn create_content(
        &self,
        classification: Classification,
        files: Vec<ToolContent>,
    ) -> AttachmentResult<Vec<ContentRef>> {
        let context = &self.acting();
        let channel = self.participant.channel();
        let attachments = self.kernel.attachment_manager();
        attachments.create_content(context, &channel, classification, files).await
    }

    fn can_keep_content(&self, classification: &Classification, files: &[ToolContent]) -> bool {
        let context = &self.acting();
        let channel = self.participant.channel();
        let attachments = self.kernel.attachment_manager();
        attachments.can_keep_content(context, &channel, classification, files)
    }

    async fn copy_attachment(&self, message: MessageId, id: ContentId) -> ViewResult<ContentRef> {
        let Some(view) = self.channel().await? else {
            // Not the model's to correct, as no channel to read is for the attachment tools.
            return Err(ViewError::Failed(anyhow!("the agent's channel is not attached")));
        };
        // Read as the channel holds it: the agent side names it, the kernel knows it.
        let attachment = view.attachment(message, id).await?;
        let context = &self.acting();
        let channel = self.participant.channel();
        Ok(self.kernel.attachment_manager().copy(context, &channel, &attachment).await?)
    }

    async fn admit_tool_call(&self, call: &ToolCall) -> CallPermit {
        let policy = self.call_policy();
        let agreement = self.agreement(&policy, call).await;
        policy.admit(&self.acting(), call, agreement).await
    }

    fn rule_denying(&self, call: &ToolCall) -> Option<ApprovalRuleId> {
        self.call_policy().rule_denying(call)
    }

    fn address_questions(&self, questions: Questions) -> Option<Result<Questions, QuestionError>> {
        let context = &self.acting();
        Some(self.participant.channel_loop()?.address_questions(questions, context))
    }

    fn may_publish(&self, classification: &Classification, into: &Classification) -> bool {
        let context = &self.acting();
        self.kernel.confidentiality().may_publish(context, classification, into)
    }

    fn secrets(&self) -> Arc<dyn Secrets> {
        let context = self.acting();
        Arc::new(self.kernel.secret_manager().for_context(context))
    }
}
