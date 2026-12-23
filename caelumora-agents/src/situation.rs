//! The situation of a piece of work of an agent, to read (issues 204, 399): where it stands and
//! what it sees from there - who works, for whom and bound by what, what it has seen so far, the
//! tools it was offered, and its session to navigate. A piece of work is a turn of an agent run
//! here or an external agent's exchange with its remote agent - both a `Work` in the domain; a
//! [`Situation`] is what both kinds have. What only a turn has - staged changes, tool calls, the
//! plan, what it says and does in its channel - is `TurnUnderWay`'s, which reads through its
//! situation (`TurnUnderWay::situation`) and passes none of it on.
//!
//! A situation holds none of the agent's state in its channel (issue 667): a tool's call reads
//! where its work stands, never the agent's transcript. What reads that state is given it beside
//! the situation: the `ContextProvider` the state, an activity the branch it works on, in the view
//! of its turn (`Turn::branch`).
//!
//! Components that only read - a `PromptProvider`, a `ToolProvider` asked what it offers - are
//! given a `Situation` rather than a `TurnUnderWay`, so that they serve both kinds of agent.

use caelumora_api::reader::{ChannelReader, SessionReader, ViewResult};
use caelumora_api::runtime::{ActorRuntime, WorkRuntime};
use caelumora_domain::actor::{ActorId, RequestReason};
use caelumora_domain::agent::{AgentChannelState, AgentId};
use caelumora_domain::channel::{ChannelId, ThreadId};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, ModelProfile};
use caelumora_domain::operation::OperationDescription;
use caelumora_domain::prompt_catalogue::PromptTexts;
use caelumora_domain::secret::Secrets;
use caelumora_domain::session::SessionId;
use caelumora_domain::tool::ToolSet;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::time_zone::TimeZone;
use caelumora_domain::work::Work;
use std::sync::Arc;

/// The situation of the work under way of an agent in its channel, to
/// read.
#[derive(Debug, Clone, Copy)]
pub struct Situation<'a> {
    agent_id: AgentId,
    work: &'a Work,
    /// The thread whose branch of the agent's transcript the work reads and extends (issue 602).
    branch_thread_id: ThreadId,
    /// The tool sets the work began with (`AgentChannelRecord::tool_sets`).
    tool_sets: &'a [ToolSet],
    /// The work as the kernel serves it (`ActorRuntime::work`, issue 644): what it reads and what
    /// it asks the kernel to decide.
    work_runtime: &'a dyn WorkRuntime,
    /// The runtime of the agent's actor: the texts its work words for its model.
    runtime: &'a dyn ActorRuntime,
}

impl<'a> Situation<'a> {
    /// `work` of the agent of `runtime`, served as `work_runtime`, on the branch of
    /// `branch_thread_id`, offered `tool_sets`.
    pub(crate) fn new(
        work: &'a Work,
        work_runtime: &'a dyn WorkRuntime,
        branch_thread_id: ThreadId,
        tool_sets: &'a [ToolSet],
        runtime: &'a dyn ActorRuntime,
    ) -> Self {
        let agent_id = runtime.agent().id;
        Self { agent_id, work, work_runtime, branch_thread_id, tool_sets, runtime }
    }

    /// `work` of the agent of `runtime`, served as `work_runtime`, on the branch of
    /// `branch_thread_id`, offered the tool sets the agent's `state` in its channel keeps for it.
    pub fn in_state(
        work: &'a Work,
        work_runtime: &'a dyn WorkRuntime,
        branch_thread_id: ThreadId,
        state: &'a AgentChannelState,
        runtime: &'a dyn ActorRuntime,
    ) -> Self {
        let tool_sets = state.record.tool_sets(work);
        Self::new(work, work_runtime, branch_thread_id, tool_sets, runtime)
    }

    /// The same work, offered `tool_sets` instead: as it is once they are offered - what a turn's
    /// context is assembled for before it is (issue 667).
    pub(crate) fn offered<'b>(&self, tool_sets: &'b [ToolSet]) -> Situation<'b>
    where
        'a: 'b,
    {
        Situation { tool_sets, ..*self }
    }

    /// The agent whose work this is.
    pub fn agent_id(&self) -> AgentId {
        self.agent_id
    }

    /// The agent's channel: where the envelope the work answers was routed.
    pub fn channel_id(&self) -> ChannelId {
        self.work.event_context.channel_id
    }

    /// The session of the agent's channel, as `channel_id`.
    pub fn session_id(&self) -> SessionId {
        self.work.event_context.session_id
    }

    /// The thread of its channel the work happens in (issue 557): where the envelope it answers
    /// happened, and what the work says is said (`Answering::continuing`).
    pub fn thread_id(&self) -> ThreadId {
        self.work.event_context.thread_id
    }

    /// The thread whose branch of the agent's transcript the work reads and extends (issue 602):
    /// the thread of the envelope it answers.
    pub fn branch_thread_id(&self) -> ThreadId {
        self.branch_thread_id
    }

    /// Why the work was asked for (issue 439): the reason of the request
    /// to respond it answers, `None` if no request began it.
    pub fn asked(&self) -> Option<RequestReason> {
        self.work.asked
    }

    /// Who began the chain the work answers (`EventContext::initiator_id`, issue 432): what the
    /// kernel is told of the work once, as it is bound, for the record - never for rights, which
    /// the kernel builds itself (issues 516, 644).
    pub fn initiator(&self) -> ActorId {
        self.work.initiator()
    }

    /// The name of `actor` as the work's channel knows them: in whose name a person's call gives
    /// the agent something to read (issue 645). `None` where the work reaches no channel, or the
    /// channel knows no name of them.
    pub async fn participant_name(&self, actor: ActorId) -> Option<String> {
        let channel = self.channel().await.ok()??;
        let participant = channel.participant(actor).await.ok()?;
        participant.name().map(Name::to_string)
    }

    /// The classification of the agent's channel as it was when the work
    /// began: the most it may read, and the most it writes as.
    pub fn classification(&self) -> Classification {
        self.work.classification.clone()
    }

    /// The classification of what the work writes (issue 168): the join of
    /// everything it has seen so far, at most `classification`.
    pub fn label(&self) -> Classification {
        self.work.label()
    }

    /// Its label as it would be once it has seen what is classified `seen` (`Work::see`): what is
    /// produced from what it is given along is classified at least so (issue 667).
    pub fn label_having_seen(&self, seen: &[Classification]) -> Classification {
        self.work.label_having_seen(seen)
    }

    /// Its label as it would be once it has read what `knowledge` records
    /// (`Work::record_knowledge`): what is not classified counts as the channel.
    pub(crate) fn label_having_read(&self, knowledge: &[KnowledgeRef]) -> Classification {
        self.work.label_having_read(knowledge)
    }

    /// The agent's session as the work reads it from its channel (issue
    /// 163): the root of what it may read elsewhere - the other channels and
    /// their histories - at the
    /// classification the work began with (issue 67). `None` while it is not
    /// attached to its channel, or once the session is gone.
    ///
    /// # Errors
    /// As `WorkRuntime::session`: the agent may not read it, or reading
    /// it failed.
    pub async fn session(&self) -> ViewResult<Option<Box<dyn SessionReader>>> {
        self.work_runtime.session().await
    }

    /// The reader `T` a plugin or the kernel binds to the work (`WorkRuntime::reader`, issue 516):
    /// what of the plugin's service the work reads by - the skills' `SkillReader`, say -, in its
    /// context. Asked for where it is used and not kept: it acts in the context of the call. `None`
    /// if none is bound, if it is not offered here, or where the work reaches no session or may not
    /// read it. What acts is the turn's (`Turn::writer`).
    pub async fn reader<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.work_runtime.reader().await
    }

    /// Whether a turn of this work would be given the writer `T` bound to it (`Turn::writer`):
    /// what a tool provider asks before it offers what acts by it (issue 516), handed nothing.
    pub async fn has_writer<T: ?Sized + Send + Sync + 'static>(&self) -> bool {
        self.work_runtime.writer::<T>().await.is_some()
    }

    /// The agent's channel as the work reads it from there (`WorkRuntime::channel`, issue 399):
    /// its participants, its history, at the classification the work began with. `None` where the
    /// work reaches no session.
    ///
    /// # Errors
    /// What following the views to it reports.
    pub async fn channel(&self) -> ViewResult<Option<Box<dyn ChannelReader>>> {
        self.work_runtime.channel().await
    }

    /// How the agent's model is given its context (issue 135): what a
    /// prompt part tells of how what it is given is marked.
    pub fn profile(&self) -> ModelProfile {
        self.work.context.frame.profile
    }

    /// The texts the work words for its model itself (issue 57) - the
    /// results of tool calls, a plan's instructions -, in the variant its
    /// profile names: its model's, or the one a turn resumed was begun with.
    pub fn texts(&self) -> PromptTexts {
        self.profile().texts(self.runtime.prompts())
    }

    /// The time zone the work gives times in (issue 424): its session's as
    /// it began, recorded with its context.
    pub fn time_zone(&self) -> TimeZone {
        self.work.context.frame.time_zone
    }

    /// The tool sets the work was offered - its model, or the person whose call it carries out
    /// (issues 194, 645). None for work that offers no tools, e.g. an external agent's.
    pub fn tool_sets(&self) -> &'a [ToolSet] {
        self.tool_sets
    }

    /// The tools of the sets the work was offered (`tool_sets`): what its model or the person whose
    /// call it carries out is offered, and what its calls are labelled and put up for approval by
    /// (issue 137).
    pub(crate) fn tools(&self) -> impl Iterator<Item = &'a OperationDescription> + 'a {
        self.tool_sets.iter().flat_map(|set| &set.tools)
    }

    /// The secrets that may be read in the work's name (`WorkRuntime::secrets`, issue 516): what
    /// a component that talks to a remote system resolves its credentials by.
    pub fn secrets(&self) -> Arc<dyn Secrets> {
        self.work_runtime.secrets()
    }

    /// Whether what is classified `classification` may flow, in the work's name, into what is
    /// classified `into` (`WorkRuntime::may_publish`, issue 516): what the tool executor asks of a
    /// set of tools before it offers it (issue 180).
    pub(crate) fn may_publish(
        &self,
        classification: &Classification,
        into: &Classification,
    ) -> bool {
        self.work_runtime.may_publish(classification, into)
    }
}
