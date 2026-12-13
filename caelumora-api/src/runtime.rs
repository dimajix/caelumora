//! `ActorRuntime`: the interface the kernel gives the actor of an agent, on the agent side (issue
//! 516) - who it is, its channel and its state, and each of its pieces of work bound as a
//! `WorkRuntime`, through which it reads and asks the kernel to decide (issue 644) -, which the
//! kernel serves (`AgentRuntime`, `AgentWork`).

use crate::component::ComponentContainer;
use crate::component::ComponentResult;
use crate::error::AttachmentResult;
use crate::reader::{ChannelReader, SessionReader, ViewResult};
use crate::staging::CommitResult;
use anyhow::Result;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentChannelState, Personality};
use caelumora_domain::approval::{ApprovalDecision, ApprovalRuleId};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{ChannelId, ThreadId, ThreadOrigin};
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::context::ModelProfile;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::prompt_catalogue::PromptCatalogue;
use caelumora_domain::question::{QuestionError, Questions};
use caelumora_domain::secret::Secrets;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use caelumora_domain::tool::{ToolCall, ToolContent};
use caelumora_domain::turn::StagedChanges;
use caelumora_domain::type_map::{ErasedArc, TypeKey};
use caelumora_domain::value::time_zone::TimeZone;
use caelumora_domain::work::Work;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::Arc;

/// What the kernel's policy of calls decides of a tool call as it is admitted
/// (`WorkRuntime::admit_tool_call`, issues 516, 645): from whether the access policy lets it be
/// called, what the rules of the places and its tool's own flag decide of it, whether its invoker
/// agreed to it, and whether anyone could decide it.
#[derive(Debug, Clone, PartialEq)]
pub enum CallPermit {
    /// The policy does not let it be called (`CallTool`).
    Forbidden,
    /// A rule of a place denies it - whoever invoked it.
    Denied(ApprovalRuleId),
    /// A person who answers for the agent invoked it, where the channel's approver lets one
    /// approver's answer decide (issue 645): their invocation is their agreement, also where its
    /// tool or a rule of a place would ask - it runs without asking anyone, with the record of who
    /// approved it.
    Agreed(ApprovalDecision),
    /// A person is asked to decide it: `explicit` where a rule of a place asks (issue 13), for a
    /// decision of their own; otherwise because its tool requires approval, or a person invoked it
    /// who does not answer for the agent, and would have it act with its owner's rights unasked,
    /// or one whose answer alone does not decide it (issue 645).
    Ask { explicit: bool },
    /// It would be asked, but nobody could decide it: its channel has no approver (issue 610) - so
    /// it is denied at once, rather than holding its agent's thread for ever (issue 645).
    Unapprovable,
    /// Nothing stands against it, and nobody is asked: it runs.
    Unasked,
}

/// What the actor of an agent runs with, on the agent side (issue 516): the one interface its kind
/// is given by the kernel (`AgentKinds::register`). Who the agent is and its channel as they are
/// now, its state, the attachments of its messages, and each piece of its work, bound once
/// (`work`, issue 644) - through which the work reads its session and asks the kernel to decide.
/// It hands out no controller, no store and no policy.
#[async_trait]
pub trait ActorRuntime: Send + Sync + Debug {
    /// The agent as an actor.
    fn actor_id(&self) -> ActorId;

    /// The channel the agent takes part in.
    fn channel_id(&self) -> ChannelId;

    /// The threads of its channel the agent takes part in (issues 557, 602): what of the channel it
    /// is delivered, and whose branches of its transcript it keeps.
    fn threads(&self) -> BTreeSet<ThreadId>;

    /// Where the thread `thread` of its channel hangs (issue 602): the message of another thread
    /// it was opened at; `None` for its line, or a thread its channel does not hold open.
    fn origin_of(&self, thread: ThreadId) -> Option<ThreadOrigin>;

    /// The agent as it is now, as its session holds it (issue 120).
    fn agent(&self) -> Arc<Agent>;

    /// The agent's personality as it is now, as the instance holds it (issue 406): how it is
    /// introduced, who sees its reasoning, what it hears during a turn.
    fn personality(&self) -> Arc<Personality>;

    /// The session of the agent's channel.
    fn session_id(&self) -> SessionId;

    /// The classification of the agent's channel as it is now, which what the agent says there is
    /// bound by (issues 141, 212).
    fn channel_classification(&self) -> Classification;

    /// The time zone of the agent's session as it is now - UTC where it names none -, which its
    /// model is given the times of messages in (issue 424).
    fn session_time_zone(&self) -> TimeZone;

    /// The agent's state in its channel, as stored (issue 206); the default, nothing begun, if none
    /// is stored.
    ///
    /// # Errors
    /// If it cannot be read.
    async fn load_channel_state(&self) -> StoreResult<AgentChannelState>;

    /// Stores the agent's `state` in its channel, and then lets go of what its history holds
    /// before its window (`AgentChannelState::keep_window`, issue 379).
    ///
    /// # Errors
    /// If it cannot be stored; nothing is let go then.
    async fn store_channel_state(&self, state: &mut AgentChannelState) -> StoreResult<()>;

    /// Where its participant takes part in its channel now, as the history records it (issue 659):
    /// each thread with the identity of its membership there - the position of the
    /// `ParticipantJoined` that began it -, which what the agent stored of the thread belongs to
    /// or not (`AgentThreadState::membership`).
    ///
    /// # Errors
    /// If the history cannot be read.
    async fn memberships(&self) -> StoreResult<BTreeMap<ThreadId, Position>>;

    /// The message `id` as the agent's transcript in its channel holds it, on whichever branch,
    /// with every change of it recorded since (issue 380); `None` if it holds it nowhere.
    ///
    /// # Errors
    /// If the transcript cannot be read.
    async fn transcript_message(&self, id: MessageId) -> StoreResult<Option<Message>>;

    /// Puts their content on the attachments of `messages` - of the agent's transcript - that the
    /// model of `profile` is given along (issue 282), and answers how each is classified, as its
    /// message says. Only an attachment of the agent's channel is read (issue 549).
    ///
    /// # Errors
    /// `AttachmentError`: `NotFound` for one that is not of the agent's channel; if one cannot be
    /// read, or is not what its message says.
    async fn load_attachments(
        &self,
        messages: &mut [Message],
        profile: &ModelProfile,
    ) -> AttachmentResult<Vec<Classification>>;

    /// The texts given to models (issue 57): what the agent's work words for its model itself.
    fn prompts(&self) -> &Arc<PromptCatalogue>;

    /// The components of `config` that provide `facets` (issue 337), with those of `defaults` as
    /// the defaults of the singles they provide: built by the component kinds of the process, in
    /// the agent's name as the kernel holds it now (issue 321).
    ///
    /// # Errors
    /// `ComponentError` if they cannot be planned or built.
    async fn build_components(
        &self,
        config: &ComponentConfig,
        defaults: &ComponentConfig,
        facets: &[TypeKey],
    ) -> ComponentResult<ComponentContainer>;

    /// The piece of work `work` of the agent, bound once (issue 644): what the agent asks of the
    /// kernel in that work's name - for its initiator, from its channel at its classification.
    fn work(&self, work: &Work) -> Arc<dyn WorkRuntime>;

    /// Work in the agent's own name - its own initiator -, at the classification of its channel as
    /// it is now: what it asks with no piece of work in hand, such as whether what an external
    /// agent brings may enter its channel at all, or to follow a task stored without its work.
    fn own_work(&self) -> Arc<dyn WorkRuntime>;
}

/// A piece of work of an agent as the kernel serves it (issue 644): bound once to the initiator
/// the work names - for the record, never for rights - and to its classification, the place it
/// reads from (`ActorRuntime::work`). The kernel builds the context of each call at that call, from
/// what it holds of the agent (issue 516); what is bound is no context.
#[async_trait]
pub trait WorkRuntime: Send + Sync + Debug {
    /// The agent's session as the work reads it from its channel (issue 163), if it may read it
    /// (`GetSession`): the root of what the work reads elsewhere. `None` while the channel is not
    /// attached to its session, or once either is gone.
    ///
    /// # Errors
    /// The agent may not read it, or reading it failed.
    async fn session(&self) -> ViewResult<Option<Box<dyn SessionReader>>>;

    /// The agent's own channel as the work reads it from there (`session`,
    /// `SessionReader::channel`, issue 399): its participants, its history. `None` where the work
    /// reaches no session.
    ///
    /// # Errors
    /// What following the views to it reports.
    async fn channel(&self) -> ViewResult<Option<Box<dyn ChannelReader>>>;

    /// The reader of the type `key` names that a plugin or the kernel binds to the work
    /// (`KernelBuilder::extend_readers`), its type forgotten: what `reader` asks.
    async fn reader_of(&self, key: TypeKey) -> Option<ErasedArc>;

    /// The writer of the type `key` names, bound as `reader_of` binds a reader
    /// (`KernelBuilder::extend_writers`): what `writer` asks.
    async fn writer_of(&self, key: TypeKey) -> Option<ErasedArc>;

    /// Hands what a turn of the work, ended with message `after`, staged as `kind` in `staged` to
    /// the writer bound to commit that kind (issue 518), in the work's name: all of it, or none.
    ///
    /// # Errors
    /// `NotOffered` if no writer commits `kind` there, `Unreachable` if the work's session cannot
    /// be reached, `Unreadable` if the changes are not what the writer commits, or what it reports.
    async fn commit_staged(
        &self,
        staged: &StagedChanges,
        kind: &str,
        after: MessageId,
    ) -> CommitResult<()>;

    /// Keeps `files`, what a tool gave its model for a call of the work, classified
    /// `classification` as the call's result (issue 512).
    ///
    /// # Errors
    /// `AttachmentError` if it may not or cannot be kept.
    async fn create_content(
        &self,
        classification: Classification,
        files: Vec<ToolContent>,
    ) -> AttachmentResult<Vec<ContentRef>>;

    /// Whether `create_content` would keep `files`, what a tool gives for a call of the work,
    /// classified `classification` (issue 553): for what a tool keeps only where it can. A yes
    /// holds but for a storage that fails.
    fn can_keep_content(&self, classification: &Classification, files: &[ToolContent]) -> bool;

    /// The attachment `id` of message `message` in the agent's channel, as the work reads it there,
    /// copied for a message the agent will say there (issues 282, 549): named, not handed over, so
    /// that the copy has the content and the label its channel holds for it, not those the agent
    /// side would state.
    ///
    /// # Errors
    /// What following the views to the attachment reports (`channel`,
    /// `ChannelReader::attachment`); `Failed` while the channel is not attached to its session, or
    /// once either is gone; `Attachment` if it may not or cannot be copied.
    async fn copy_attachment(&self, message: MessageId, id: ContentId) -> ViewResult<ContentRef>;

    /// How `call`, made by the agent in the work of the operation `declared` - as its tool
    /// declares it, whose own flag (`requires_approval`) says whether it asks -, is admitted
    /// (issue 516), as the kernel's policy of calls decides it (issue 645): whether the access
    /// policy lets it be called, what the strongest rule of the system, the session and the
    /// channel decides of it now (issue 13), whether its invoker (`ToolCall::invoker`) agreed to it
    /// by invoking it, and whether anyone could decide it where a person is to.
    async fn admit_tool_call(&self, call: &ToolCall, declared: &OperationDescription)
        -> CallPermit;

    /// The rule of a place that denies `call` now, if one does (issue 13): asked again as an
    /// admitted call is run, since one may have been set while it waited.
    fn rule_denying(&self, call: &ToolCall) -> Option<ApprovalRuleId>;

    /// `questions` put to the users of the agent's channel, their addressees resolved as the
    /// work's context names them (issue 165); `None` while the channel is not running, when there
    /// is nobody to ask.
    ///
    /// # Errors
    /// An addressee the channel does not know.
    fn address_questions(&self, questions: Questions) -> Option<Result<Questions, QuestionError>>;

    /// Whether what is classified `classification` may flow, in the work's name, into what is
    /// classified `into` (issue 516).
    fn may_publish(&self, classification: &Classification, into: &Classification) -> bool;

    /// The secrets that may be read in the work's name (issue 516), each read asked of the policy
    /// then: what a component that talks to a remote system is handed for its credentials.
    fn secrets(&self) -> Arc<dyn Secrets>;
}

impl dyn WorkRuntime + '_ {
    /// The reader `T` a plugin or the kernel binds to the work (issue 516): what of the plugin's
    /// service the work reads by, acting in the work's context as the session is read (`session`).
    /// `None` if none is bound, if it is not offered there, if the agent may not read its session,
    /// or while the channel is not attached to it.
    pub async fn reader<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let made = self.reader_of(TypeKey::of::<T>()).await?;
        made.get::<T>().cloned()
    }

    /// The writer `T` a plugin or the kernel binds to the work: what of the plugin's service the
    /// work acts by, made as `reader` makes a reader.
    pub async fn writer<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let made = self.writer_of(TypeKey::of::<T>()).await?;
        made.get::<T>().cloned()
    }
}
