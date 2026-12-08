//! The turn of an agent: what one cognitive cycle of an `AgentActor` works
//! with (see `docs/AGENT-TURN.md`).
//!
//! A [`Turn`] is the handle an agent's actor and its components work through: on the agent's state
//! in its channel, and while a turn runs on that turn's working state, the `turn` of the agent's
//! part of its thread (`AgentThreadState::turn`, issues 85, 602) - the context and prompt parts the
//! model is given and where they came from, pending tool calls and the plan, the changes not yet
//! taken over; what it says goes into the transcript and the history at once (issue 260) -, and
//! stages what it changes of a system service - the agent's notes, its memory -, which the kernel
//! commits when it completes (issues 518, 607). What those states hold is the business of the
//! components of the services and the wrappers they use (the notes' `TurnNotes`, the memory's
//! `TurnMemory`). A turn is begun on the
//! agent's state (`AgentChannelState::begin_turn`); a `Turn` is had only while one is under way
//! (`Turn::of`), and ending it uses it up.
//!
//! This file holds the handle and what components work with; the rest of a
//! turn's logic is in a file per subject:
//!
//! - `ending` - taking the turn over (`commit`) and giving it up (`give_up`,
//!   issue 145), and what is left of it then;
//! - `context` - what the model is given: the transcript, the prompt parts
//!   and the tools (issues 47, 49, 136, 137);
//! - `course` - how the turn's course goes on as a step ends: the plain loop,
//!   the plan in play and its progress (issue 668);
//!
//! the bookkeeping of a step's tool calls is in `tool_calls` (issue 83).
//! The `AgentActor` keeps what is input and output: the model call, the
//! tool executor, sending. What only the actor calls is `pub(crate)`; the
//! rest is the API components work with.
//!
//! Between turns the actor works on its `AgentChannelState` itself:
//! perceiving, catching up and storing need no turn.

mod context;
mod course;
mod ending;
mod tool_calls;

pub(crate) use ending::CommittedTurn;

use crate::situation::Situation;
use anyhow::Result;
use caelumora_api::actor::Answering;
use caelumora_api::reader::ViewResult;
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::EventSender;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::{AgentChannelState, AgentId};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::context::KnowledgeRef;
use caelumora_domain::course::{AfterStep, Ending, Loop, LoopStep};
use caelumora_domain::digest::Digest;
use caelumora_domain::message::{CallMeasures, Message, MessageId};
use caelumora_domain::prompt_catalogue::PromptError;
use caelumora_domain::tool::{ToolCallResult, ToolCallState, ToolContent, ToolDescription};
use caelumora_domain::turn::{StagedChange, TurnState};
use caelumora_domain::work::TurnId;
#[cfg(test)]
use caelumora_domain::work::Work;
use std::sync::{Arc, LazyLock};
use tool_calls::ToolCalls;

/// What a turn reads as when none runs.
static NO_TURN: LazyLock<TurnState> = LazyLock::new(TurnState::default);

/// How many times a turn, or a step of its plan, may ask its model; then it
/// is given up (issues 411, 412).
pub(crate) const MAX_MODEL_CALLS: u32 = 25;

#[derive(Debug)]
pub struct Turn<'a> {
    agent_id: AgentId,
    agent_name: String,
    agent_channel_state: &'a mut AgentChannelState,
    /// The thread it runs in: whose part of `agent_channel_state` holds it, and whose branch of the
    /// transcript it reads and extends (`Situation::branch_thread_id`, issue 602).
    thread: ThreadId,
    /// The runtime of the agent's actor, in whose name the turn acts: what
    /// it asks of its channel and what it navigates (issue 163), and the
    /// system services bound to its work, which the turn reads and stages
    /// changes of (issue 518). Its own: the components the turn is given to
    /// see the turn's methods, never the runtime (issue 128).
    runtime: Arc<dyn ActorRuntime>,
}

impl<'a> Turn<'a> {
    /// The turn under way in `thread` of `agent_channel_state` of the agent of `runtime`, as a
    /// step of its run loop works with it; `None` between turns there. A turn is begun on the
    /// state (`AgentChannelState::begin_turn`), and ended through its handle (`commit`,
    /// `give_up`). It acts through the actor's `runtime`, by the agent's name as it is when it is
    /// had.
    pub fn of(
        agent_channel_state: &'a mut AgentChannelState,
        thread: ThreadId,
        runtime: Arc<dyn ActorRuntime>,
    ) -> Option<Self> {
        agent_channel_state.turn(thread)?;
        let agent = runtime.agent();
        let (agent_id, agent_name) = (agent.id, agent.name.to_string());
        Some(Self { agent_id, agent_name, agent_channel_state, thread, runtime })
    }

    /// The situation of the turn, to read (issues 204, 399): what the turn
    /// reads through - who works, where, in whose name, bound by what - and
    /// what components that only read are given, as an external agent's
    /// work gives it too.
    pub fn situation(&self) -> Situation<'_> {
        let work = &self.current().work;
        let tool_sets = self.agent_channel_state.tool_sets(work);
        Situation::new(work, self.thread, tool_sets, &*self.runtime)
    }

    /// The agent's state in its channel as it stands, the turn's working state in it: what the
    /// turn's context is assembled from (`ContextProvider`), and what an activity reads.
    pub fn agent_channel_state(&self) -> &AgentChannelState {
        self.agent_channel_state
    }

    /// The writer `T` a plugin or the kernel binds to the turn's work (`ActorRuntime::writer`,
    /// issue 516): what of the plugin's service a tool acts by - the skills' `SkillWriter`, say -,
    /// in the work's context. Asked for where it is used and not kept, as `Situation::reader` is.
    /// `None` if none is bound, if it is not offered here, or where the work reaches no session or
    /// may not read it.
    pub async fn writer<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let situation = self.situation();
        self.runtime.writer(situation.initiator(), situation.classification()).await
    }

    /// The attachment `id` of message `message` in the agent's channel, copied in the turn's name
    /// for what the agent says there (`ActorRuntime::copy_attachment`, issues 282, 549).
    ///
    /// # Errors
    /// As `ActorRuntime::copy_attachment`.
    pub async fn copy_attachment(
        &self,
        message: MessageId,
        id: ContentId,
    ) -> ViewResult<ContentRef> {
        let (initiator, within) = (self.situation().initiator(), self.situation().classification());
        self.runtime.copy_attachment(initiator, within, message, id).await
    }

    /// Whether `files`, what a tool gives, classified `classification`, would be kept in the
    /// turn's name (`ActorRuntime::can_keep_content`, issue 553).
    pub fn can_keep_content(&self, classification: &Classification, files: &[ToolContent]) -> bool {
        self.runtime.can_keep_content(self.situation().initiator(), classification, files)
    }

    /// Which turn this is (issue 235).
    pub fn turn_id(&self) -> TurnId {
        self.current().work.turn_id
    }

    /// The agent's name, as the channel knows it.
    pub fn agent_name(&self) -> &str {
        &self.agent_name
    }

    /// The message of the turn whose tool calls run now (issue 557): the last it said with calls -
    /// what a call that opens a thread hangs it at. `None` outside a step of calls.
    pub fn calling_message(&self) -> Option<MessageId> {
        self.current().tool_step()?;
        let turn_id = self.turn_id();
        let messages = self.agent_channel_state.transcript.messages(self.thread);
        let calling = messages
            .iter()
            .rev()
            .find(|message| message.turn_id == Some(turn_id) && !message.tool_calls.is_empty())?;
        Some(calling.id)
    }

    /// The results of the calls the turn has made so far, in the order made (issue 616): those of
    /// its earlier steps as its transcript holds them - none a compaction replaced -, then those of
    /// the current step that ended.
    pub fn tool_results(&self) -> Vec<ToolCallResult> {
        let turn_id = Some(self.turn_id());
        let messages = self.agent_channel_state.transcript.messages(self.thread);
        let earlier = messages.into_iter().filter(|message| message.turn_id == turn_id);
        let current = self.current().tool_step().map(|step| step.calls.as_slice());
        let current = current.unwrap_or_default().iter().filter_map(ToolCallState::result);
        earlier.flat_map(|message| message.tool_results).chain(current.cloned()).collect()
    }

    /// The working state of the turn under way. A `Turn` is only had while
    /// one is (`of`); the empty one it falls back to cannot be reached.
    fn current(&self) -> &TurnState {
        self.agent_channel_state.turn(self.thread).unwrap_or(&NO_TURN)
    }

    /// The working state of the turn under way, to change. That there is
    /// one is checked in tests; in a release build it would start from an
    /// empty turn rather than fail.
    fn current_mut(&mut self) -> &mut TurnState {
        let thread = self.thread;
        let turn = &mut self.agent_channel_state.thread_mut(thread).turn;
        debug_assert!(turn.is_some(), "a turn's working state changed while no turn runs");
        turn.get_or_insert_with(TurnState::default)
    }

    /// Records that the turn has seen what is classified `classification`:
    /// what it writes from now on is classified at least so (`label`).
    pub fn see(&mut self, classification: &Classification) {
        self.current_mut().work.see(classification);
    }

    /// Stages `change` for its system service - an entry of the agent's memory -, which the
    /// kernel commits when the turn completes (`commit`, issue 518).
    ///
    /// # Errors
    /// If it cannot be kept with the turn.
    pub fn stage<C: StagedChange>(&mut self, change: &C) -> serde_json::Result<()> {
        self.current_mut().staged.push(change)
    }

    /// What the turn has staged as `C` so far, in the order staged: what its own view of the
    /// service is built from.
    ///
    /// # Errors
    /// If what was kept is no `C`.
    pub fn staged<C: StagedChange>(&self) -> serde_json::Result<Vec<C>> {
        self.current().staged.of()
    }

    /// The agent's tools as they were when the turn began: what its model
    /// is offered, and what its calls are labelled and put up for approval
    /// by (issue 137) - the tools of the sets it was offered
    /// (`Situation::tool_sets`), one offer for the whole turn, a resumed one
    /// included.
    pub(crate) fn tools(&self) -> impl Iterator<Item = &ToolDescription> {
        self.situation().tool_sets().iter().flat_map(|set| &set.tools)
    }

    /// Gives the agent `message` to read in this turn (issue 22) - a skill loaded for it - as the
    /// knowledge `knowledge`, if it is knowledge (issue 389): into its transcript, as what it was
    /// given, not what it said, and the knowledge recorded (`AgentChannelState::given`); its
    /// channel is told after the step, for its history (issue 417). Not published. Written at
    /// once, as what a turn says is (issue 260), so a component gives only once nothing can fail
    /// any more. `false`, and nothing given but the knowledge recorded, if the same knowledge
    /// stands given already (issue 541).
    pub fn give(&mut self, message: Message, knowledge: Option<KnowledgeRef>) -> bool {
        let thread = self.thread;
        self.agent_channel_state.given(thread, message, knowledge)
    }

    /// Replaces the agent's context in this turn (issue 16): its transcript begins anew with
    /// `replacement` - a summary, the skills given again, each with the knowledge it is, if it is
    /// one - and the entries from `keep_from` on as they stand; the old branch stays, the turn's
    /// prompt parts are carried over, the calls that wrote the replacement are counted - those its
    /// messages carry the measures of, and `further_calls` (`AgentChannelState::compact`) -, and a
    /// plan whose instructions were replaced is named again (`name_plan_again`, issue 284). Written
    /// at once, so a component compacts only once nothing can fail any more. Returns the heads of
    /// the transcript before and after, `None` if nothing was compacted.
    ///
    /// # Errors
    /// `PromptError` if the plan cannot be worded to be named again;
    /// nothing is compacted then.
    pub fn compact(
        &mut self,
        replacement: Vec<(Message, Option<KnowledgeRef>)>,
        further_calls: &[CallMeasures],
        keep_from: Option<Digest>,
    ) -> Result<Option<(Digest, Digest)>, PromptError> {
        let replaced = replacement.len();
        let wording = self.plan_wording()?;
        let Some(heads) = self.agent_channel_state.compact(
            self.thread,
            ActorId::Agent(self.agent_id),
            replacement,
            further_calls,
            keep_from,
            self.runtime.prompts(),
        ) else {
            return Ok(None);
        };
        let replacement_end = replaced
            .checked_sub(1)
            .and_then(|last| self.agent_channel_state.transcript.entries(self.thread).nth(last))
            .map(|node| node.digest);
        self.name_plan_again(replacement_end, wording);
        Ok(Some(heads))
    }

    /// Records `message` as said by the turn: into the agent's transcript
    /// at once (`AgentChannelState::said`, issue 260). Returns it as it is
    /// sent: with what it was produced from (issue 417).
    pub(crate) fn push_message(&mut self, message: Message) -> Message {
        let thread = self.thread;
        self.agent_channel_state.said(thread, message)
    }

    /// Whether the turn may still call its model: not once the loop that runs (`Course::active`)
    /// made `MAX_MODEL_CALLS` (issue 157) - the turn's, or that of the step of its plan under way,
    /// each its own (issue 412). The count is stored with the turn: a resumed turn goes on from
    /// where it was.
    pub(crate) fn may_call_model(&self) -> bool {
        self.active().is_none_or(|active| active.model_calls < MAX_MODEL_CALLS)
    }

    /// Counts a call of the model, made once `may_call_model` allowed it. The
    /// activities may be tried again before the next one.
    pub(crate) fn count_model_call(&mut self) {
        if let Some(active) = self.active_mut() {
            active.model_calls += 1;
            active.activities_tried.clear();
        }
    }

    /// Whether the turn tried the activity of the component `component`
    /// since its last model call (issue 464): it tries each once before a
    /// call.
    pub(crate) fn tried_activity(&self, component: &str) -> bool {
        self.active().is_some_and(|active| active.activities_tried.iter().any(|t| t == component))
    }

    /// Records that the turn tried the activity of the component `component` before its next
    /// model call (`tried_activity`).
    pub(crate) fn try_activity(&mut self, component: &str) {
        if let Some(active) = self.active_mut() {
            active.activities_tried.push(component.to_string());
        }
    }

    /// Has the turn ask its model next, after any activity due: where it resumes.
    pub(crate) fn call_model_next(&mut self) {
        if let Some(active) = self.active_mut() {
            active.step = LoopStep::CallModel;
        }
    }

    /// Has the turn carry out an activity due before its next model call (issue 284): its loop
    /// stands at the activity, where it resumes.
    pub(crate) fn take_up_activity(&mut self) {
        if let Some(active) = self.active_mut() {
            active.step = LoopStep::Activity;
        }
    }

    /// The loop of the turn's course that runs now, if it answers.
    fn active(&self) -> Option<&Loop> {
        Some(self.current().course()?.active())
    }

    /// The loop of the turn's course that runs now, if it answers, to change.
    fn active_mut(&mut self) -> Option<&mut Loop> {
        Some(self.current_mut().course_mut()?.active_mut())
    }

    /// The tool calls of the current step (issue 83): a view that keeps
    /// their bookkeeping off `Turn`. Short-lived on purpose - running a call
    /// needs the whole turn in between.
    pub(crate) fn tool_calls(&mut self) -> ToolCalls<'_> {
        let texts = self.situation().texts();
        let thread = self.thread;
        let turn = &mut self.agent_channel_state.thread_mut(thread).turn;
        debug_assert!(turn.is_some(), "a turn's working state changed while no turn runs");
        let turn = turn.get_or_insert_with(TurnState::default);
        ToolCalls::new(turn, &self.agent_name, texts)
    }

    /// Whether the turn was given or read private knowledge of the agent -
    /// its private notes (issue 51) or its memory (issue 62) - so far: what the model produces from
    /// then on may reveal it (issue 61).
    pub(crate) fn saw_private_knowledge(&self) -> bool {
        self.current().work.context.frame.knowledge.iter().any(|k| k.private)
    }

    /// Records that the turn read `reference` (issue 17): it is recorded with every message the
    /// turn produces from now on. A tool gives what it read with its output
    /// (`ToolOutput::knowledge`), which the `ToolExecutor` records (issue 538).
    pub(crate) fn record_knowledge(&mut self, reference: KnowledgeRef) {
        self.current_mut().work.record_knowledge(reference);
    }

    /// Decides that the turn ends as `ending` says: taken over next (`Reflecting`, `Cancelling`).
    pub(crate) fn end_as(&mut self, ending: Ending) {
        self.current_mut().end_as(ending);
    }

    /// How the turn ends, once that is decided.
    pub(crate) fn ending(&self) -> Option<Ending> {
        self.current().ending()
    }

    /// The context the turn publishes in: the one it began with.
    pub(crate) fn answering(&self) -> Answering {
        Answering::continuing(&self.current().work)
    }

    /// Sends `event` to the channel as the agent publishes it, in the
    /// turn's context (`Answering::send`): messages without what only the
    /// agent's owner sees (issues 54, 133). The agent keeps the full
    /// messages in its context; an event with nothing left to show is not
    /// sent. Only the actor holds `output`: what the turn says reaches the
    /// channel through it alone, never through a component the turn is
    /// handed to.
    pub(crate) async fn send_event(
        &self,
        event: ActorEvent,
        output: &dyn EventSender,
    ) -> Result<()> {
        self.answering().send(event, output).await
    }

    /// Puts `attachment` aside for the turn's answer (issue 282), which
    /// carries it (`say`).
    pub fn put_aside(&mut self, attachment: ContentRef) {
        self.current_mut().attachments.push(attachment);
    }

    /// Says `message`: keeps it in the turn and publishes it, the one way
    /// a turn's complete message reaches the channel (issue 258) - the
    /// model's, a step's tool message, the one answering the calls the turn
    /// abandoned. Kept before it is sent, so that a failed send loses
    /// nothing of the turn. The turn's answer (`Message::is_answer`)
    /// carries what the turn put aside (`put_aside`), with words or
    /// without: what it attaches is heard all the same.
    pub(crate) async fn say(
        &mut self,
        mut message: Message,
        output: &dyn EventSender,
    ) -> Result<()> {
        if message.is_answer() {
            message.attachments.append(&mut self.current_mut().attachments);
        }
        let said = self.push_message(message);
        self.send_event(event_for(said, false), output).await
    }

    /// Closes a tool step collected with its tool message `message` (`ToolCalls::collect`): says
    /// the message, then writes `after_step`, what came to the turn while the step's calls ran
    /// (`AgentChannelState::write_after_step`, issues 389, 482).
    ///
    /// # Errors
    /// As `say`; what came during the step is written all the same.
    pub(crate) async fn close_step(
        &mut self,
        message: Message,
        after_step: Vec<AfterStep>,
        output: &dyn EventSender,
    ) -> Result<()> {
        let said = self.say(message, output).await;
        let thread = self.thread;
        self.agent_channel_state.write_after_step(thread, after_step);
        said
    }

    /// Shows `partial`, a message still streaming in: published, not kept.
    pub(crate) async fn show(&self, partial: Message, output: &dyn EventSender) -> Result<()> {
        self.send_event(event_for(partial, true), output).await
    }
}

/// The event that publishes `message`: internal messages (plan steps)
/// are intermediate, the others what the channel shows as the answer;
/// `partial` for a streamed chunk.
fn event_for(message: Message, partial: bool) -> ActorEvent {
    match (message.internal, partial) {
        (true, true) => ActorEvent::IntermediatePartialGenerated(message),
        (false, true) => ActorEvent::PartialMessageGenerated(message),
        (true, false) => ActorEvent::IntermediateMessageGenerated(message),
        (false, false) => ActorEvent::CompleteMessageGenerated(message),
    }
}

/// What the tests of the turn's files share.
#[cfg(test)]
mod testing {
    use crate::testing::catalogue;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::context::{ContextItem, ContextResolver};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{Message, MessageId};

    /// A message saying `content`.
    pub(super) fn message(content: &str) -> Message {
        Message { content: Some(content.to_string()), ..make_message(MessageId::new()) }
    }

    /// What its agent `agent` saw when it produced `said`, as it sent it -
    /// with what it was produced from (issue 417) -, resolved against
    /// `state`; `None` for a message it did not produce.
    pub(super) fn seen(
        state: &AgentChannelState,
        agent: AgentId,
        said: &Message,
    ) -> Option<Vec<ContextItem>> {
        let reference = state.context_of(said)?;
        Some(
            ContextResolver::of(state, ThreadId::default(), &catalogue())
                .resolve(&reference, said.turn_id?, ActorId::Agent(agent))
                .expect("worded")?
                .items,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::testing::message;
    use super::*;
    use crate::testing;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::confidentiality::Confidentiality;
    use caelumora_domain::context::{Placement, PromptAt, PromptPart};
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::{MessageId, MessageRole};
    use caelumora_domain::tool::testing::make_tool_call;
    use caelumora_kernel::transport::memory::InMemoryEventSender;
    use tokio::sync::mpsc;

    /// A turn runs on the branch it was begun on (issue 602), whatever thread its agent takes part
    /// in: its situation reads that branch, and what it says goes there.
    #[test]
    fn a_turn_reads_and_extends_the_branch_it_was_begun_on() {
        let (agent, elsewhere) = (AgentId::new(), ThreadId::new());
        let mut state = AgentChannelState::default();
        state.begin_turn(elsewhere, Work::default());
        let runtime = testing::detached_actor_runtime(agent);
        let mut turn = Turn::of(&mut state, elsewhere, runtime).expect("a turn was begun");
        assert_eq!(turn.situation().branch_thread_id(), elsewhere);
        turn.push_message(Message { sender_id: ActorId::Agent(agent), ..message("said") });
        drop(turn);
        assert_eq!(state.transcript.messages(elsewhere).len(), 1, "on its branch");
        assert!(state.transcript.messages(ThreadId::default()).is_empty(), "on no other");
        assert!(Turn::of(&mut state, ThreadId::default(), testing::detached_actor_runtime(agent))
            .is_none());
    }

    fn message_classified(classification: &Classification) -> Message {
        Message {
            content: None,
            classification: classification.clone(),
            ..make_message(MessageId::new())
        }
    }

    #[test]
    fn a_resumed_turn_keeps_its_count_of_model_calls() {
        let mut state = AgentChannelState::default();
        let mut turn = Turn::begun(AgentId::default(), &mut state);
        for _ in 1..MAX_MODEL_CALLS {
            assert!(turn.may_call_model());
            turn.count_model_call();
        }

        // Stored and loaded again, as after a restart.
        let stored = serde_json::to_value(&state).unwrap();
        let mut state: AgentChannelState = serde_json::from_value(stored).unwrap();
        let mut turn = Turn::under_way(AgentId::default(), &mut state);
        assert!(turn.may_call_model(), "the last one it may make");
        turn.count_model_call();
        assert!(!turn.may_call_model(), "the limit holds across the restart");
    }

    /// Issue 282: what a turn put aside goes with its next message of the model that others hear,
    /// not with a step of a plan, one without words or a tool message.
    #[tokio::test]
    async fn what_is_put_aside_goes_with_the_next_answer() {
        use caelumora_domain::content::testing::make_content_ref;
        use caelumora_domain::tool::ToolCall;
        use caelumora_kernel::testing::Discard;
        let mut state = AgentChannelState::default();
        state.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        let mut turn = Turn::under_way(AgentId::new(), &mut state);
        let aside = make_content_ref("a.png", b"a");
        turn.put_aside(aside.clone());
        let said = |role, internal| Message {
            role,
            internal,
            content: Some("said".to_string()),
            ..make_message(MessageId::new())
        };
        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("attach")
        };
        turn.say(said(MessageRole::Assistant, true), &Discard).await.unwrap();
        turn.say(
            Message { tool_calls: vec![call], ..said(MessageRole::Assistant, false) },
            &Discard,
        )
        .await
        .unwrap();
        turn.say(said(MessageRole::Tool, false), &Discard).await.unwrap();
        turn.say(Message { content: None, ..said(MessageRole::Assistant, false) }, &Discard)
            .await
            .unwrap();
        turn.say(said(MessageRole::Assistant, false), &Discard).await.unwrap();
        let carried: Vec<usize> = state
            .transcript
            .messages(ThreadId::default())
            .iter()
            .map(|message| message.attachments.len())
            .collect();
        assert_eq!(carried, [0, 0, 0, 1, 0], "the answer alone, once, with words or without - not a step of a plan, nor one that calls tools");
    }

    /// Issue 557: the message whose calls run now is the last the turn said with calls - not that
    /// of an earlier step -, none outside a step of calls.
    #[tokio::test]
    async fn the_calling_message_is_the_last_the_turn_said_with_calls() {
        use caelumora_domain::tool::{ToolCall, ToolCallState, ToolCallStatus};
        use caelumora_kernel::testing::Discard;
        let mut state = AgentChannelState::default();
        let mut turn = Turn::begun(AgentId::new(), &mut state);
        let call = |id: &str| ToolCall {
            id: Some(id.to_string()),
            arguments: serde_json::json!({}),
            ..make_tool_call("start_subagent")
        };
        let calling = |text: &str, id: &str| Message {
            role: MessageRole::Assistant,
            tool_calls: vec![call(id)],
            ..message(text)
        };
        let ready = |id: &str| ToolCallState {
            tool_call: call(id),
            status: ToolCallStatus::Ready { answers: None },
            approval: Vec::new(),
        };
        assert_eq!(turn.calling_message(), None, "outside a step of calls");
        turn.tool_calls().register(vec![ready("1")]);
        turn.say(calling("first step", "1"), &Discard).await.unwrap();
        let first = turn.calling_message();
        turn.tool_calls().register(vec![ready("2")]);
        turn.say(message("the first step's result"), &Discard).await.unwrap();
        turn.say(calling("second step", "2"), &Discard).await.unwrap();
        let second = turn.calling_message();

        let said = state.transcript.messages(ThreadId::default());
        let with_calls: Vec<_> =
            said.iter().filter(|m| !m.tool_calls.is_empty()).map(|m| Some(m.id)).collect();
        assert_eq!([first, second].as_slice(), with_calls.as_slice(), "each step's own");
    }

    /// Issue 616: the results of a turn's calls so far are those of its earlier steps and those of
    /// its current step that ended, in the order made - none of a turn before.
    #[tokio::test]
    async fn a_turn_has_the_results_of_its_calls_so_far() {
        use caelumora_domain::tool::ToolResultStatus;
        use caelumora_kernel::testing::Discard;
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
        let mut turn = Turn::begun(AgentId::new(), &mut state);
        turn.say(step("first step"), &Discard).await.unwrap();
        let ended = ToolCallState::answered(call.clone(), result("current step"));
        turn.tool_calls().register(vec![ended, ToolCallState::approved(call.clone())]);

        let contents: Vec<_> = turn.tool_results().into_iter().map(|r| r.content).collect();
        assert_eq!(contents, ["first step", "current step"], "the turn's own, ended");
    }

    /// Issue 417: what a turn says leaves the agent as it is, what only its
    /// owner sees included - the channel records it so and gives everybody
    /// else what they may see of it -, and the agent keeps it in full.
    #[tokio::test]
    async fn events_leave_the_agent_as_they_are_and_its_context_keeps_the_full_call() {
        use caelumora_domain::confidentiality::Visibility;
        use caelumora_domain::tool::{ToolCall, ToolVisibility};
        let (tx, mut rx) = mpsc::channel(4);
        let output = InMemoryEventSender::new(tx);
        let mut state = AgentChannelState::default();
        state.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        let mut turn = Turn::under_way(AgentId::new(), &mut state);

        let call = ToolCall {
            id: Some("1".to_string()),
            arguments: serde_json::json!({"text": "secret"}),
            visibility: ToolVisibility::HIDDEN,
            ..make_tool_call("write_private_note")
        };
        let thinking = Message {
            role: MessageRole::Assistant,
            reasoning: Some("weighing".to_string()),
            reasoning_visibility: Visibility::Owner,
            tool_calls: vec![call],
            content: None,
            ..make_message(MessageId::new())
        };
        turn.push_message(thinking.clone());
        turn.send_event(ActorEvent::CompleteMessageGenerated(thinking.clone()), &output)
            .await
            .unwrap();
        turn.send_event(
            ActorEvent::TurnFinished {
                turn_id: TurnId::new(),
                messages: vec![thinking],
                deferred: false,
            },
            &output,
        )
        .await
        .unwrap();

        match rx.recv().await.map(|e| e.event) {
            Some(ActorEvent::CompleteMessageGenerated(m)) => assert_eq!(
                (m.tool_calls.len(), m.reasoning.as_deref()),
                (1, Some("weighing")),
                "the hidden call and the owner's reasoning go along"
            ),
            other => panic!("expected the message, got {other:?}"),
        }
        match rx.recv().await.map(|e| e.event) {
            Some(ActorEvent::TurnFinished { messages, .. }) => {
                assert_eq!(messages.len(), 1, "and the turn's end carries it")
            }
            other => panic!("expected the turn's end, got {other:?}"),
        }
        assert_eq!(
            turn.agent_channel_state()
                .transcript
                .messages(ThreadId::default())
                .last()
                .map(|m| m.tool_calls.len()),
            Some(1),
            "the agent keeps it"
        );
    }

    #[test]
    fn a_turn_has_seen_its_transcript_its_prompt_parts_and_its_tool_results() {
        let internal = Classification::general(Confidentiality::Internal);
        let confidential = Classification::general(Confidentiality::Confidential);
        let said = |classification: &Classification, content: &str| Message {
            content: Some(content.to_string()),
            ..message_classified(classification)
        };
        let mut state = AgentChannelState::default();
        state.transcript.extend(ThreadId::default(), vec![said(&Classification::PUBLIC, "Hello.")]);
        state.begin_turn(
            ThreadId::default(),
            Work::new(EventContext::default(), None, confidential.clone(), Default::default()),
        );
        let mut turn = Turn::under_way(AgentId::new(), &mut state);
        assert_eq!(turn.situation().label(), Classification::PUBLIC, "a public transcript");

        turn.set_context(
            vec![PromptPart {
                text: "Be brief.".to_string(),
                placement: Placement::Frame {
                    at: PromptAt::Start,
                    role: MessageRole::System,
                    component: None,
                },
                classification: Some(Classification::PUBLIC),
            }],
            Vec::new(),
        );
        assert_eq!(turn.situation().label(), Classification::PUBLIC);
        state.perceive(ThreadId::default(), vec![said(&internal, "Our numbers are good.")]);
        let mut turn = Turn::under_way(AgentId::new(), &mut state);
        assert_eq!(turn.situation().label(), internal, "what others said during the turn");
        turn.set_context(
            vec![PromptPart {
                text: "Be brief.".to_string(),
                placement: Placement::Frame {
                    at: PromptAt::Start,
                    role: MessageRole::System,
                    component: None,
                },
                classification: None,
            }],
            Vec::new(),
        );
        assert_eq!(
            turn.situation().label(),
            confidential,
            "a part that does not say counts as the channel"
        );
        assert_eq!(
            turn.agent_channel_state()
                .turn(turn.situation().branch_thread_id())
                .unwrap()
                .work
                .context
                .frame
                .prompts[0]
                .classification,
            None,
            "and is recorded so"
        );
    }
}
