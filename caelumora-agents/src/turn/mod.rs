//! The turn of an agent: what one cognitive cycle of an `AgentActor` works
//! with (see `docs/AGENT-TURN.md`).
//!
//! A [`TurnUnderWay`] is what an agent's actor works on a turn through: on the agent's state in its
//! channel, and while a turn runs on that turn's working state, the `turn` of the agent's part of
//! its thread (`AgentThreadState::turn`, issues 85, 602) - the context and prompt parts the model
//! is given and where they came from, pending tool calls and the plan, the changes not yet taken
//! over; what it says goes into the transcript and the history at once (issue 260) -, and stages
//! what it changes of a system service - the agent's notes, its memory -, which the kernel commits
//! when it completes (issues 518, 607). No component is handed it (issue 667): a step of the turn,
//! a tool's call, an activity or a command, reads the turn's view (`Turn`) and brings what it
//! changes as data (`TurnChanges`), which the actor takes over. A turn is begun on the agent's
//! state (`AgentChannelState::begin_turn`); a `TurnUnderWay` is had only while one is under way
//! (`TurnUnderWay::of`), and ending it uses it up.
//!
//! This file holds the type and what the actor works with; the rest of a
//! turn's logic is in a file per subject:
//!
//! - `ending` - taking the turn over (`commit`) and giving it up (`give_up`,
//!   issue 145), and what is left of it then;
//! - `context` - what the model is given: the transcript, the prompt parts
//!   and the tools (issues 47, 49, 136, 137);
//! - `course` - how the turn's course goes on as a step ends: the plain loop,
//!   the plan in play and its progress (issue 668);
//! - `view` - what a step of the turn - a tool's call, an activity, a command -
//!   reads of the turn, which changes nothing of it (`Turn`, issue 667);
//! - `changes` - what such a step brings of what it changes (`TurnChanges`);
//!
//! the bookkeeping of a step's tool calls is in `tool_calls` (issue 83).
//! The `AgentActor` keeps what is input and output: the model call, the
//! tool executor, sending. What only the actor calls is `pub(crate)`; what
//! is `pub` besides, the tests of other crates read through.
//!
//! Between turns the actor works on its `AgentChannelState` itself:
//! perceiving, catching up and storing need no turn.

mod changes;
mod context;
mod course;
mod ending;
mod tool_calls;
mod view;

pub use changes::TurnChanges;
pub(crate) use context::ModelRequest;
pub(crate) use ending::{CommittedTurn, StagedCommit};
pub use view::Turn;

use crate::activity::{ActivityError, ActivityOutput};
use crate::command::AgentCommandOutput;
use crate::situation::Situation;
use crate::telling::Telling;
use anyhow::{Context, Result};
use caelumora_api::actor::Answering;
use caelumora_api::command::{CommandError, CommandResult};
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::EventSender;
use caelumora_domain::actor::{ActorEvent, ActorId};
use caelumora_domain::agent::{AgentChannelState, AgentId, Branch, BranchReplacement};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandOutput;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::KnowledgeRef;
use caelumora_domain::course::{AfterStep, Ending, Loop, LoopStep};
use caelumora_domain::message::Message;
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::turn::TurnState;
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
pub struct TurnUnderWay<'a> {
    agent_id: AgentId,
    agent_name: String,
    agent_channel_state: &'a mut AgentChannelState,
    /// The thread it runs in: whose part of `agent_channel_state` holds it, and whose branch of the
    /// transcript it reads and extends (`Situation::branch_thread_id`, issue 602).
    thread: ThreadId,
    /// The runtime of the agent's actor, in whose name the turn acts: what
    /// it asks of its channel and what it navigates (issue 163), and the
    /// system services bound to its work, which the turn reads and stages
    /// changes of (issue 518). Its own: the components see what the turn's
    /// view hands out, never the runtime (issue 128).
    runtime: Arc<dyn ActorRuntime>,
}

impl<'a> TurnUnderWay<'a> {
    /// The turn under way in `thread` of `agent_channel_state` of the agent of `runtime`, as a
    /// step of its actor works with it; `None` between turns there. A turn is begun on the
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
        self.view().situation()
    }

    /// The agent's state in its channel as it stands, the turn's working state in it: what the
    /// turn's context is assembled from (`ContextProvider`).
    pub(crate) fn agent_channel_state(&self) -> &AgentChannelState {
        self.agent_channel_state
    }

    /// Which turn this is (issue 235).
    pub fn turn_id(&self) -> TurnId {
        self.current().work.turn_id
    }

    /// The agent's name, as the channel knows it.
    pub fn agent_name(&self) -> &str {
        &self.agent_name
    }

    /// The view of the turn a step of it is given - a tool's call, an activity, a command (issue
    /// 667): what it reads of the turn, and what it acts by in the turn's name.
    pub fn view(&self) -> Turn<'_> {
        Turn::new(
            &self.agent_name,
            self.thread,
            self.agent_channel_state,
            self.current(),
            &*self.runtime,
        )
    }

    /// A copy of the turn's working state as it is once it has seen what is classified `seen`
    /// (`Work::see`): for the view of a step that produces from what it is given along before the
    /// turn sees it - a model call (`view_of`, issue 667).
    pub(crate) fn having_seen(&self, seen: &[Classification]) -> TurnState {
        let mut turn = self.current().clone();
        for classification in seen {
            turn.work.see(classification);
        }
        turn
    }

    /// The view of `turn`, a copy of this turn's working state (`having_seen`), in its place.
    pub(crate) fn view_of<'s>(&'s self, turn: &'s TurnState) -> Turn<'s> {
        Turn::new(&self.agent_name, self.thread, self.agent_channel_state, turn, &*self.runtime)
    }

    /// Records that the turn has seen what is classified as each of `seen`: what it writes from
    /// now on is classified at least so (`Work::see`, issue 282).
    pub(crate) fn see<'c>(&mut self, seen: impl IntoIterator<Item = &'c Classification>) {
        for classification in seen {
            self.current_mut().work.see(classification);
        }
    }

    /// The working state of the turn under way. A `TurnUnderWay` is only had while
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

    /// Gives the agent `message` to read in this turn (issue 22) - a skill loaded for it - as the
    /// knowledge `knowledge`, if it is knowledge (issue 389): into its transcript, as what it was
    /// given, not what it said, and the knowledge recorded (`AgentChannelState::given`); its
    /// channel is told after the step, for its history (issue 417). Not published. Written at
    /// once, as what a turn says is (issue 260): what a step gives is given as its output is
    /// taken over (`take_changes`, issue 667).
    /// `false`, and nothing given but the knowledge recorded, if the same knowledge is given
    /// already (`AgentChannelState::given_already`, issue 541).
    pub(crate) fn give(&mut self, message: Message, knowledge: Option<KnowledgeRef>) -> bool {
        let thread = self.thread;
        self.agent_channel_state.given(thread, message, knowledge)
    }

    /// The branch of the agent's transcript the turn runs on, as its work reads it (issue 667):
    /// what an activity and a command work on.
    pub fn branch(&self) -> Branch<'_> {
        let work = &self.current().work;
        self.agent_channel_state.branch(self.thread, work, self.agent_id, self.runtime.prompts())
    }

    /// Replaces the agent's context in this turn as `replacement` says (issue 16): its transcript
    /// begins anew with its messages - a summary, the skills given again, each with the knowledge
    /// it is, if it is one - and the entries from where it keeps from on as they stand; the old
    /// branch stays, the turn's prompt parts are carried over, the calls that wrote the
    /// replacement are counted (`AgentChannelState::compact`), and a plan whose instructions were
    /// replaced is named again (`name_plan_again`, issue 284).
    ///
    /// # Errors
    /// If the plan cannot be worded to be named again, or the replacement does not apply to the
    /// transcript (`AgentChannelState::compact`): nothing is compacted then.
    pub(crate) fn compact(&mut self, replacement: BranchReplacement) -> Result<()> {
        let replaced = replacement.messages.len();
        let wording = self.plan_wording().context("its plan could not be worded")?;
        self.agent_channel_state
            .compact(
                self.thread,
                ActorId::Agent(self.agent_id),
                replacement,
                self.runtime.prompts(),
            )
            .context("nothing of its context could be replaced")?;
        let replacement_end = replaced
            .checked_sub(1)
            .and_then(|last| self.agent_channel_state.transcript.entries(self.thread).nth(last))
            .map(|node| node.digest);
        self.name_plan_again(replacement_end, wording);
        Ok(())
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
    /// their bookkeeping off `TurnUnderWay`. Short-lived on purpose - running a call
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

    /// Takes over what a step of the turn that succeeded - a tool's call, a command - changes of
    /// it (issue 667): what it staged after what the turn staged (`stage`), what it gives to read
    /// (`give`) - after the step, as all that comes during one -, and the attachments it puts
    /// aside for the turn's answer, which carries them (`say`, issue 282).
    pub(crate) fn take_changes(&mut self, changes: TurnChanges) {
        let TurnChanges { staged, given, put_aside } = changes;
        let turn = self.current_mut();
        turn.staged.append(staged);
        turn.attachments.extend(put_aside);
        for (message, knowledge) in given {
            self.give(message, knowledge);
        }
    }

    /// Takes over what a call of the turn that ended with `result` changes of it (issue 667): what
    /// it read, kept on its result where its model is given it, recorded with the turn (issue
    /// 538), and what it brought besides taken over (`take_changes`) - which is nothing where it
    /// did not succeed (`ToolExecutor::execute`).
    pub(crate) fn take_call(&mut self, result: &ToolCallResult, changes: TurnChanges) {
        for read in &result.knowledge {
            self.record_knowledge(read.clone());
        }
        self.take_changes(changes);
    }

    /// Takes over what the activity `activity`, carried out in the turn, brought (issue 667): what
    /// replaces the start of the turn's branch (`compact`), written once it is done, as a whole.
    /// Returns what came of it, in words for the channel.
    ///
    /// # Errors
    /// `ActivityError::Failed`, told to the users as the activity would tell its own failure, if
    /// what replaces the start of the branch cannot be written; nothing is taken over then.
    pub(crate) fn take_activity_output(
        &mut self,
        activity: &str,
        done: ActivityOutput,
    ) -> Result<String, ActivityError> {
        let ActivityOutput { told, replacement } = done;
        if let Some(replacement) = replacement {
            self.compact(replacement).map_err(|e| {
                ActivityError::Failed(format!("{}, {activity}: {e:#}", self.agent_name))
            })?;
        }
        Ok(told)
    }

    /// Takes over what the command `command`, carried out in the turn, brought (issue 667), all of
    /// it or nothing: what replaces the start of the turn's branch first (`compact`), which alone
    /// can fail and then changes nothing, then what it changes of the turn (`take_changes`), given
    /// after the replacement. Returns what it answers.
    ///
    /// # Errors
    /// `CommandError::Failed` if what replaces the start of the branch cannot be written; nothing
    /// is taken over then.
    pub(crate) fn take_command_output(
        &mut self,
        command: &str,
        done: AgentCommandOutput,
    ) -> CommandResult<CommandOutput> {
        let AgentCommandOutput { said, changes, replacement } = done;
        if let Some(replacement) = replacement {
            self.compact(replacement).map_err(|e| CommandError::Failed {
                command: command.to_string(),
                reason: format!("{e:#}"),
            })?;
        }
        self.take_changes(changes);
        Ok(said)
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

    /// Tells `event` to the channel as the agent publishes it, in the turn's context
    /// (`Answering`), once what it follows from is stored (`Telling`, issue 667): messages as they
    /// are, which the channel gives the others as they may see them (issues 54, 133). Only the
    /// actor sends what is told: what the turn says reaches the channel through
    /// it alone, never through a component.
    pub(crate) fn tell(&self, event: ActorEvent, telling: &mut Telling) {
        telling.tell(&self.answering(), event);
    }

    /// Says `message`: keeps it in the turn and tells it (`tell`), the one way a turn's complete
    /// message reaches the channel (issue 258) - the model's, a step's tool message, the one
    /// answering the calls the turn abandoned. Kept before it is sent, so that a failed send loses
    /// nothing of the turn. The turn's answer (`Message::is_answer`) carries what the turn put
    /// aside (`put_aside`), with words or without: what it attaches is heard all the same.
    pub(crate) fn say(&mut self, mut message: Message, telling: &mut Telling) {
        if message.is_answer() {
            message.attachments.append(&mut self.current_mut().attachments);
        }
        let said = self.push_message(message);
        self.tell(event_for(said, false), telling);
    }

    /// Closes a tool step collected with its tool message `message` (`ToolCalls::collect`): says
    /// the message, then writes `after_step`, what came to the turn while the step's calls ran
    /// (`AgentChannelState::write_after_step`, issues 389, 482).
    pub(crate) fn close_step(
        &mut self,
        message: Message,
        after_step: Vec<AfterStep>,
        telling: &mut Telling,
    ) {
        self.say(message, telling);
        let thread = self.thread;
        self.agent_channel_state.write_after_step(thread, after_step);
    }

    /// Shows `partial`, a message still streaming in: published at once, not kept - nothing of the
    /// state follows from it.
    ///
    /// # Errors
    /// If it cannot be sent.
    pub(crate) async fn show(&self, partial: Message, output: &dyn EventSender) -> Result<()> {
        self.answering().send(event_for(partial, true), output).await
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

/// What tests of this crate and of others do with a turn that only the turn reaches, under names of
/// their own - its API is not widened by them.
#[cfg(any(test, feature = "test-support"))]
impl TurnUnderWay<'_> {
    /// Records that the turn has seen what is classified `classification`: what it writes from
    /// now on is classified at least so (`Work::see`).
    pub fn record_seen(&mut self, classification: &Classification) {
        self.see([classification]);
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
    use crate::telling::Telling;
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
        let mut turn = TurnUnderWay::of(&mut state, elsewhere, runtime).expect("a turn was begun");
        assert_eq!(turn.situation().branch_thread_id(), elsewhere);
        turn.push_message(Message { sender_id: ActorId::Agent(agent), ..message("said") });
        drop(turn);
        assert_eq!(state.transcript.messages(elsewhere).len(), 1, "on its branch");
        assert!(state.transcript.messages(ThreadId::default()).is_empty(), "on no other");
        assert!(TurnUnderWay::of(
            &mut state,
            ThreadId::default(),
            testing::detached_actor_runtime(agent)
        )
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
        let mut turn = TurnUnderWay::begun(AgentId::default(), &mut state);
        for _ in 1..MAX_MODEL_CALLS {
            assert!(turn.may_call_model());
            turn.count_model_call();
        }

        // Stored and loaded again, as after a restart.
        let stored = serde_json::to_value(&state).unwrap();
        let mut state: AgentChannelState = serde_json::from_value(stored).unwrap();
        let mut turn = TurnUnderWay::under_way(AgentId::default(), &mut state);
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

        let mut state = AgentChannelState::default();
        state.begin_turn(
            ThreadId::default(),
            Work::new(Default::default(), None, Default::default(), Default::default()),
        );
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut state);
        let aside = make_content_ref("a.png", b"a");
        let mut changes = TurnChanges::default();
        changes.put_aside(aside.clone());
        turn.take_changes(changes);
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
        turn.say(said(MessageRole::Assistant, true), &mut Telling::default());
        turn.say(
            Message { tool_calls: vec![call], ..said(MessageRole::Assistant, false) },
            &mut Telling::default(),
        );
        turn.say(said(MessageRole::Tool, false), &mut Telling::default());
        turn.say(
            Message { content: None, ..said(MessageRole::Assistant, false) },
            &mut Telling::default(),
        );
        turn.say(said(MessageRole::Assistant, false), &mut Telling::default());
        let carried: Vec<usize> = state
            .transcript
            .messages(ThreadId::default())
            .iter()
            .map(|message| message.attachments.len())
            .collect();
        assert_eq!(carried, [0, 0, 0, 1, 0], "the answer alone, once, with words or without - not a step of a plan, nor one that calls tools");
    }

    /// Issue 667: what a command brings is taken over whole or not at all - a replacement that
    /// does not apply fails it, and nothing it gives stays -; taken over, what it gives follows
    /// the replacement.
    #[test]
    fn what_a_command_brings_is_taken_over_whole_or_not_at_all() {
        use caelumora_domain::digest;
        let mut state = AgentChannelState::default();
        let mut turn = TurnUnderWay::begun(AgentId::new(), &mut state);
        turn.push_message(message("said"));
        let brought = |keep_from| {
            let replacement = BranchReplacement {
                messages: vec![(message("summary"), None)],
                further_calls: Vec::new(),
                keep_from,
            };
            let done = AgentCommandOutput::from(CommandOutput::private("done"));
            done.give(message("given"), None).replace(replacement)
        };
        let texts = |state: &AgentChannelState| -> Vec<String> {
            let said = state.transcript.messages(ThreadId::default());
            said.into_iter().filter_map(|m| m.content).collect()
        };

        let elsewhere = Some(digest::content(b"elsewhere"));
        let failed = turn.take_command_output("test", brought(elsewhere));
        assert!(matches!(failed, Err(CommandError::Failed { .. })), "{failed:?}");
        assert_eq!(texts(turn.agent_channel_state()), ["said"], "nothing of it taken over");

        turn.take_command_output("test", brought(None)).expect("taken over");
        assert_eq!(texts(turn.agent_channel_state()), ["summary", "given"]);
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
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut state);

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
        let mut told = Telling::default();
        turn.tell(ActorEvent::CompleteMessageGenerated(thinking.clone()), &mut told);
        let finished = ActorEvent::TurnFinished {
            turn_id: TurnId::new(),
            messages: vec![thinking],
            deferred: false,
        };
        turn.tell(finished, &mut told);
        told.send(&output).await.unwrap();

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
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut state);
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
        let mut turn = TurnUnderWay::under_way(AgentId::new(), &mut state);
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
