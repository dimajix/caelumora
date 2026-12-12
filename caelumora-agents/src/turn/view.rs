//! What a step of a turn - a tool's call, an activity, a command - reads of its turn (issue 667):
//! where the turn's work stands (`Situation`), what it staged, its plan, the calls of its step and
//! the results of its calls so far, what the agent knew and was given, what its model is given
//! along, and what it acts by in the turn's name.
//!
//! A [`Turn`] changes nothing of the turn: what a step changes of it - what it stages for a
//! system service, what it gives the agent to read, what it puts aside for the answer, and how it
//! replaces the start of the turn's branch, for a compaction - comes with its output, as its
//! `TurnChanges`, which the agent takes over as the step succeeds - a call's where the model is
//! given its result (`TurnUnderWay::take_changes`). What a step does in the world - a file written,
//! an attachment copied - is its own, done through the writers the view hands out, and not undone
//! (issue 20). What the view answers it reads from a copy of the turn made as the step started
//! (`TurnSnapshot`), which holds none of the agent's state beyond - no transcript -: the step runs
//! without the agent's state lent to it, but for the branch of the transcript an activity works on,
//! lent to its operation alone (`Turn::branch`, issue 645).

use super::event_for;
use super::snapshot::TurnSnapshot;
use crate::situation::Situation;
use anyhow::Result;
use caelumora_api::actor::Answering;
use caelumora_api::error::AttachmentResult;
use caelumora_api::reader::ViewResult;
use caelumora_api::runtime::{ActorRuntime, WorkRuntime};
use caelumora_api::transport::EventSender;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{AgentId, Branch};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::context::{ContextItem, KnowledgeSource};
use caelumora_domain::course::{Course, ToolStep};
use caelumora_domain::digest::Digest;
use caelumora_domain::message::{Message, MessageId, MessageRole};
use caelumora_domain::store::Stored;
use caelumora_domain::tool::{ToolCallResult, ToolCallState, ToolContent};
use caelumora_domain::turn::{StagedChange, TurnState};
use caelumora_domain::work::{TurnId, Work};
use std::sync::Arc;

/// The view of a turn under way that a step of it - a tool's call, an activity, a command - is
/// given: what it reads of the turn, as it stood when the step started, and what it acts by in the
/// turn's name - never a change of the turn. Cheap to clone: it holds its copy of the turn shared.
#[derive(Debug, Clone)]
pub struct Turn<'a> {
    snapshot: Arc<TurnSnapshot>,
    /// The turn's work as the kernel serves it (`ActorRuntime::work`, issue 644), bound as the view
    /// is made: in whose name the view acts.
    work_runtime: Arc<dyn WorkRuntime>,
    runtime: &'a dyn ActorRuntime,
    /// The branch of the agent's transcript the turn runs on, where the step that is given the view
    /// works on it (`on_branch`, issue 645): compacting the agent's context.
    branch: Option<&'a Branch<'a>>,
}

impl<'a> Turn<'a> {
    /// The view of the turn `snapshot` copied, acting through `runtime` in the name of its work.
    pub(crate) fn new(snapshot: Arc<TurnSnapshot>, runtime: &'a dyn ActorRuntime) -> Self {
        let work_runtime = runtime.work(&snapshot.turn.work);
        Self { snapshot, work_runtime, runtime, branch: None }
    }

    /// This view, given `branch`, the branch of the agent's transcript the turn runs on, for a
    /// step that works on it (issue 645) - an activity's operation, or a call that declares it
    /// rewrites the transcript (`TRANSCRIPT`); the snapshot holds none.
    pub(crate) fn on_branch(self, branch: &'a Branch<'a>) -> Self {
        Self { branch: Some(branch), ..self }
    }

    /// The branch of the agent's transcript the turn runs on (issue 645), where the step was given
    /// it (`on_branch`): what compacting the agent's context works on. `None` for a step that is
    /// not - a model's call reads no transcript.
    pub fn branch(&self) -> Option<&Branch<'a>> {
        self.branch
    }

    /// This view, its copy of the turn having seen what is classified as each of `seen`
    /// (`TurnSnapshot::see`): what a model call produces from what it is given along is classified
    /// so, before the turn itself sees it with the answer (issue 282).
    pub(crate) fn seeing<'c>(mut self, seen: impl IntoIterator<Item = &'c Classification>) -> Self {
        Arc::make_mut(&mut self.snapshot).see(seen);
        self
    }

    /// Where the turn's work stands (issues 204, 399): who works, for whom, bound by what.
    pub fn situation(&self) -> Situation<'_> {
        let snapshot = &*self.snapshot;
        let work = &snapshot.turn.work;
        let tool_sets = &snapshot.tool_sets;
        Situation::new(work, &*self.work_runtime, snapshot.thread, tool_sets, self.runtime)
    }

    /// The turn's work as the kernel serves it (`ActorRuntime::work`, issue 644): what the agent's
    /// tool executor asks the kernel to decide of a call in the turn's name, never a tool.
    pub(crate) fn work_runtime(&self) -> &dyn WorkRuntime {
        &*self.work_runtime
    }

    /// The agent's name, as the channel knows it.
    pub fn agent_name(&self) -> &str {
        &self.snapshot.agent_name
    }

    /// Which turn this is (issue 235).
    pub fn turn_id(&self) -> TurnId {
        self.turn().work.turn_id
    }

    /// The turn's working state, as the step started.
    fn turn(&self) -> &TurnState {
        &self.snapshot.turn
    }

    /// What the turn has staged as `C` so far, in the order staged - what the calls of its step
    /// that succeeded staged included (issue 518): what its own view of the service is built from.
    ///
    /// # Errors
    /// If what was kept is no `C`.
    pub fn staged<C: StagedChange>(&self) -> serde_json::Result<Vec<C>> {
        self.turn().staged.of()
    }

    /// How many steps the plan has once the current step is collected, `None` where the turn has
    /// none and none is proposed (issue 412): what `create_plan` checks the size of a plan by.
    pub fn planned_steps(&self) -> Option<usize> {
        self.turn().course().and_then(Course::planned_steps)
    }

    /// The results of the calls the turn has made so far, in the order made (issue 616): those of
    /// its earlier steps as its transcript holds them - none a compaction replaced -, then those of
    /// the current step that ended.
    pub fn tool_results(&self) -> Vec<ToolCallResult> {
        let earlier = self.snapshot.earlier_results.iter();
        let current = self.turn().tool_step().map(|step| step.calls());
        let current = current.unwrap_or_default().iter().filter_map(ToolCallState::result);
        earlier.chain(current).cloned().collect()
    }

    /// The message of the turn whose tool calls run now (issue 557): the one carrying the calls of
    /// its step (`ToolStep::message`) - what a call that opens a thread hangs it at. `None` outside
    /// a step of calls.
    pub fn calling_message(&self) -> Option<MessageId> {
        self.turn().tool_step().map(ToolStep::message)
    }

    /// The digest of `place` within the entity of kind `T` with `id` as the agent last knew it
    /// (`Known::last_known`, issue 538). `None` if it never knew its content.
    pub fn last_known<T: Stored>(&self, id: T::Id, place: &str) -> Option<Digest> {
        self.snapshot.known.last_known::<T>(Some(self.turn()), id, place)
    }

    /// Whether `message`, giving the knowledge `source`, is given to the agent already
    /// (`Known::given_already`, issue 541): what it gives again is not given twice.
    pub fn given_already(&self, message: &Message, source: &KnowledgeSource) -> bool {
        self.snapshot.known.given_already(Some(self.turn()), message, source)
    }

    /// The attachment the agent's transcript numbers `reference` (issue 282): the message that
    /// carries it, and its id. `None` if it numbers none so.
    pub fn attachment_named(&self, reference: &str) -> Option<(MessageId, ContentId)> {
        self.snapshot.attachments.named(reference)
    }

    /// The writer `T` a plugin or the kernel binds to the turn's work (`WorkRuntime::writer`,
    /// issue 516): what of the plugin's service a tool acts by - the skills' `SkillWriter`, say -,
    /// in the work's context. Asked for where it is used and not kept, as `Situation::reader` is.
    /// `None` if none is bound, if it is not offered here, or where the work reaches no session or
    /// may not read it.
    pub async fn writer<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.work_runtime.writer().await
    }

    /// The attachment `id` of message `message` in the agent's channel, copied in the turn's name
    /// for what the agent says there (`WorkRuntime::copy_attachment`, issues 282, 549).
    ///
    /// # Errors
    /// As `WorkRuntime::copy_attachment`.
    pub async fn copy_attachment(
        &self,
        message: MessageId,
        id: ContentId,
    ) -> ViewResult<ContentRef> {
        self.work_runtime.copy_attachment(message, id).await
    }

    /// Whether `files`, what a tool gives, classified `classification`, would be kept in the
    /// turn's name (`WorkRuntime::can_keep_content`, issue 553).
    pub fn can_keep_content(&self, classification: &Classification, files: &[ToolContent]) -> bool {
        self.work_runtime.can_keep_content(classification, files)
    }

    /// The messages the turn's model is given for `items`: a message as it is, a prompt part as a
    /// message of the agent in its role.
    pub fn messages_of(&self, items: Vec<ContextItem>) -> Vec<Message> {
        let agent = self.situation().agent_id();
        messages_of(items, &self.turn().work, agent, self.agent_name())
    }

    /// Puts their content on the attachments of `messages` the turn's model is given along
    /// (`ActorRuntime::load_attachments`, issue 282), and answers how each is classified: what is
    /// produced from them is classified at least so.
    ///
    /// # Errors
    /// As `ActorRuntime::load_attachments`: one cannot be read - a model told of an image it is
    /// not given makes one up.
    pub async fn load_attachments(
        &self,
        messages: &mut [Message],
    ) -> AttachmentResult<Vec<Classification>> {
        let profile = self.turn().work.context.frame.profile;
        self.runtime.load_attachments(messages, &profile).await
    }

    /// Whether what the turn says is internal: a step of the plan under way, not its final answer
    /// (`Course::internal`).
    pub(crate) fn internal(&self) -> bool {
        self.turn().course().is_some_and(Course::internal)
    }

    /// Whether the turn was given or read private knowledge of the agent - its private notes
    /// (issue 51) or its memory (issue 62) - so far: what the model produces from then on may
    /// reveal it (issue 61).
    pub(crate) fn saw_private_knowledge(&self) -> bool {
        self.turn().work.context.frame.knowledge.iter().any(|k| k.private)
    }

    /// Shows `partial`, a message of the turn's model still streaming in: sent at once in the
    /// turn's context, never kept - nothing of the state follows from it.
    ///
    /// # Errors
    /// If it cannot be sent.
    pub(crate) async fn show(&self, partial: Message, output: &dyn EventSender) -> Result<()> {
        Answering::continuing(&self.turn().work).send(event_for(partial, true), output).await
    }
}

/// The messages the model of `work`, of the agent `agent` called `agent_name`, is given for
/// `items`: a message as it is, a prompt part as a message of the agent in its role, classified as
/// the work.
pub(super) fn messages_of(
    items: Vec<ContextItem>,
    work: &Work,
    agent: AgentId,
    agent_name: &str,
) -> Vec<Message> {
    items
        .into_iter()
        .map(|item| match item {
            ContextItem::Conversation { message } => message,
            ContextItem::Prompt { role, text, .. } => {
                message_of_agent(role, text, work.classification.clone(), agent, agent_name)
            }
        })
        .collect()
}

/// `text` as a message of the agent `agent` called `agent_name` in `role`, classified
/// `classification`: how a prompt part is given to the model.
pub(super) fn message_of_agent(
    role: MessageRole,
    text: String,
    classification: Classification,
    agent: AgentId,
    agent_name: &str,
) -> Message {
    Message {
        role,
        content: Some(text),
        sender_id: ActorId::Agent(agent),
        sender_name: agent_name.to_string(),
        ..Message::new(classification)
    }
}

#[cfg(test)]
mod tests {
    use crate::telling::Telling;
    use crate::turn::testing::message;
    use crate::turn::{Turn, TurnUnderWay};
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::{Message, MessageId, MessageRole};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_domain::tool::{ToolCallResult, ToolCallState};
    use caelumora_domain::work::TurnId;
    use std::sync::Arc;

    /// Issue 557: the message whose calls run now is the one carrying the calls of the turn's
    /// step, not that of an earlier step; none outside a step of calls.
    #[tokio::test]
    async fn the_calling_message_is_the_one_carrying_the_calls_of_the_step() {
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::new(), &mut state);
        let ready = || ToolCallState::approved(make_tool_call("start_subagent"));
        assert_eq!(turn.view().calling_message(), None, "outside a step of calls");

        let (first, second) = (MessageId::new(), MessageId::new());
        turn.register_calls(first, vec![ready()]).expect("it answers");
        assert_eq!(turn.view().calling_message(), Some(first));
        turn.register_calls(second, vec![ready()]).expect("it answers");
        assert_eq!(turn.view().calling_message(), Some(second), "each step's own");
    }

    /// Issues 541, 667: the view answers what is given as the agent's state does - from a copy
    /// made as the step started, which what is given later does not reach.
    #[tokio::test]
    async fn the_view_reads_what_is_given_as_it_stood_when_its_step_started() {
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
        use caelumora_domain::store::EntityKind;

        let mut state = AgentChannelState::default();
        let agent = AgentId::new();
        let mut turn = TurnUnderWay::begun(agent, &mut state);
        let source = KnowledgeSource::Actor {
            actor: ActorId::Agent(agent),
            kind: EntityKind::new("notes"),
            place: Some("shared".to_string()),
            digest: None,
        };
        let knowledge = KnowledgeRef {
            channel: turn.situation().channel_id(),
            session: turn.situation().session_id(),
            source: source.clone(),
            classification: None,
            private: false,
        };
        let note = message("the note");
        let before = Arc::new(turn.snapshot());
        assert!(turn.give(note.clone(), Some(knowledge)), "given");
        assert!(turn.view().given_already(&note, &source), "a step that starts now reads it");
        let before = Turn::new(before, &*turn.runtime);
        assert!(!before.given_already(&note, &source), "one that started before does not");
        let thread = ThreadId::default();
        assert!(state.given_already(thread, &note, &source), "as the state answers");
    }

    /// Issue 616: the results of a turn's calls so far are those of its earlier steps and those of
    /// its current step that ended, in the order made - none of a turn before.
    #[tokio::test]
    async fn a_turn_has_the_results_of_its_calls_so_far() {
        use caelumora_domain::tool::ToolResultStatus;

        let call = make_tool_call("a_tool");
        let result = |content: &str| {
            let classification = Classification::CHANNEL_DEFAULT;
            ToolCallResult::of(&call, ToolResultStatus::Ok, content.to_string(), classification)
        };
        let step = |content: &str| Message {
            role: MessageRole::Tool,
            tool_results: vec![result(content)],
            ..message("")
        };
        let mut state = AgentChannelState::default();
        let before = Message { turn_id: Some(TurnId::new()), ..step("a turn before") };
        state.said(ThreadId::default(), before);
        let mut turn = TurnUnderWay::begun(AgentId::new(), &mut state);
        turn.say(step("first step"), &mut Telling::default());
        let ended = ToolCallState::answered(call.clone(), result("current step"));
        turn.register_calls(MessageId::new(), vec![ended, ToolCallState::approved(call.clone())])
            .expect("it answers");

        let contents: Vec<_> = turn.view().tool_results().into_iter().map(|r| r.content).collect();
        assert_eq!(contents, ["first step", "current step"], "the turn's own, ended");
    }
}
