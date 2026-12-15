//! An agent in one channel as it is kept: its `AgentChannelState` - its record
//! (`AgentChannelRecord`), its part of each thread - and the changes by which a store records it
//! (`AgentChannelStateChange`).

use super::{AgentChannelRecord, AgentId, AgentThreadState, Batch};
use crate::channel::{ChannelId, ThreadId};
use crate::content::ContentId;
use crate::context::FrameRef;
use crate::external_agent::RemoteState;
use crate::history::Heard;
use crate::inquiry::Inquiry;
use crate::kept::KeptKind;
use crate::message::{MessageId, TokenUsage};
use crate::store::state::{Part, State, StateKind};
use crate::store::Journaled;
use crate::tool::ToolSet;
use crate::turn::TurnState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Not;

/// An agent in one channel, of either kind (issue 206): what it heard and said and was given - its
/// record (issue 653) -, its part of each thread it took part in (issue 602), and the part only its
/// kind keeps - the turns under way of an agent run here, what an external agent keeps of the
/// remote side. What an external agent cannot have - prompt parts, tool sets, a turn - stays empty.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentChannelState {
    /// The agent's part of each thread it took part in (issue 602): its turn there, where it stands
    /// in it, what its calls there used. Begun as the agent first does something there
    /// (`AgentChannel::thread_mut`).
    pub threads: BTreeMap<ThreadId, AgentThreadState>,
    /// Whether the agent sleeps in its channel (issue 602): where it stands outside a turn, its
    /// own as a whole, not of a thread - awake it waits idle. The actor owns the live value and
    /// writes it in when it stores; a turn under way stands at a step of its own
    /// (`TurnState::standing`).
    #[serde(default, skip_serializing_if = "Not::not")]
    pub asleep: bool,
    /// What it was asked and is yet to answer (`Batch`, issues 269, 645): held where a person's
    /// request ended a batch it took in, past which `heard` stands - stored with it, so that the
    /// next run answers it.
    #[serde(default, skip_serializing_if = "Batch::is_empty")]
    pub batch: Batch,
    /// What an external agent keeps of the remote side (issue 179), empty
    /// for an agent run here.
    #[serde(default, skip_serializing_if = "RemoteState::is_empty")]
    pub remote: RemoteState,
    /// The last of its channel's messages the agent took in - heard, said
    /// or was given (issue 417): where it stands in its channel's history,
    /// which it catches up with from there on, and where a turn's changes
    /// were made. Kept on its own, since its transcript holds the active
    /// branch alone, which begins anew with every call of an external agent
    /// and every compaction. `None` before the first.
    pub last_message: Option<MessageId>,
    /// Where the agent stands in its channel's history (issue 223): what
    /// of it was delivered to it and taken in. Written as it takes in, so
    /// that every put stores it with what it took in; what its channel
    /// delivers on from after a restart - what the stored state lacks,
    /// nothing twice.
    pub heard: Heard,
    /// What it saw and was given (issue 653): its transcript, a branch per thread, what its
    /// contexts name by digest, and the numbers it gave attachments - what the kernel reads of it.
    /// Flattened into the document, where only the numbers of its attachments stand.
    #[serde(flatten)]
    pub record: AgentChannelRecord,
}

impl AgentChannelState {
    /// The kind of its prompt texts (`AgentChannelRecord::prompts`), as a store keeps them (issue
    /// 657).
    pub const PROMPTS: KeptKind<String> = KeptKind::new("prompts");
    /// The kind of the tool sets offered to it (`AgentChannelRecord::offered_tools`).
    pub const OFFERED_TOOLS: KeptKind<Vec<ToolSet>> = KeptKind::new("offered_tools");
    /// The kind of the frames of its contexts (`AgentChannelRecord::frames`).
    pub const FRAMES: KeptKind<FrameRef> = KeptKind::new("frames");
    /// The name of its transcript among its parts, as a store keeps it.
    pub const TRANSCRIPT: &'static str = "transcript";

    /// The agent's part of `thread`, `None` if it has none there yet.
    pub fn thread(&self, thread: ThreadId) -> Option<&AgentThreadState> {
        self.threads.get(&thread)
    }

    /// The turn under way in `thread`, `None` between turns there.
    pub fn turn(&self, thread: ThreadId) -> Option<&TurnState> {
        self.thread(thread).and_then(|part| part.turn.as_ref())
    }

    /// The turns under way in all its threads.
    pub fn turns(&self) -> impl Iterator<Item = &TurnState> {
        self.threads.values().filter_map(|part| part.turn.as_ref())
    }

    /// The threads it has a turn under way in.
    pub fn threads_with_a_turn(&self) -> BTreeSet<ThreadId> {
        let with_a_turn =
            |(thread, part): (&ThreadId, &AgentThreadState)| part.turn.is_some().then_some(*thread);
        self.threads.iter().filter_map(with_a_turn).collect()
    }

    /// What its calls used in all its threads (issue 602): the calls and tokens summed, the
    /// context of the thread whose context is fullest (`TokenUsage::filled`). `None` while no call
    /// reported its tokens.
    pub fn used(&self) -> Option<TokenUsage> {
        self.threads.values().filter_map(|part| part.used).reduce(|all, used| {
            let fuller = if used.filled() > all.filled() { used } else { all };
            TokenUsage {
                calls: all.calls + used.calls,
                prompt_tokens: all.prompt_tokens + used.prompt_tokens,
                completion_tokens: all.completion_tokens + used.completion_tokens,
                ..fuller
            }
        })
    }

    /// Lets go of what it holds only for its store, once it is stored (issue 380): of its record
    /// what its turns under way do not name (`AgentChannelRecord::keep_window`).
    pub fn keep_window(&mut self) {
        let under_way = self.threads.values().filter_map(|part| part.turn.as_ref());
        self.record.keep_window(under_way.map(|turn| &turn.work.context));
    }

    /// The inquiries its turns wait for (issues 165, 172, 648), in all its threads.
    pub fn pending_inquiries(&self) -> Vec<Inquiry> {
        self.turns().flat_map(TurnState::pending_inquiries).collect()
    }
}

/// Why an agent does not answer again instead of one of its messages (issue
/// 234), as `ActorEvent::RetryRefused` tells it: a closed set, so that a
/// user interface can word and react to each itself. The text is for logs
/// and the TUI, after "… cannot answer again:".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum RetryRefused {
    #[error("it is not an answer of its own that it could give again")]
    NotItsAnswer,
    #[error("more was said or done since")]
    NotLast,
    #[error("calls of tools that ran would be taken back with it")]
    CallsRan,
    /// A later request, to respond or to answer again, came with it and is
    /// answered instead.
    #[error("it was asked again since")]
    AskedAgain,
    /// An external agent's remote side keeps what it was given (issue 205).
    #[error("it runs elsewhere and cannot take back what it was given")]
    Elsewhere,
    /// The answer asked for again while under way (issue 235) had ended
    /// when the request came: a cancel came first, or it failed.
    #[error("its answer had already ended")]
    Ended,
}

/// A change to an [`AgentChannelState`] since it was last stored (issue
/// 193): a variant per part of the state. A change of the agent's *state* -
/// what it heard, said, noted - as against an update of the agent itself.
/// The growing parts record what was added, the small ones are recorded
/// whole. The history and the transcript are kept apart by a store
/// (issues 379, 380).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentChannelStateChange {
    /// Its part of every thread, whole (issue 602): each changed in place at every step of its turn
    /// (`AgentChannel::prepare_resume`, the turn's own methods), and bounded by a turn per thread.
    Threads(BTreeMap<ThreadId, AgentThreadState>),
    /// Whether the agent sleeps in its channel, whole (issue 602).
    Asleep(bool),
    /// What it was asked and is yet to answer, whole: bounded by its threads (issue 645).
    Batch(Batch),
    /// What an external agent keeps of the remote side, whole: small, and
    /// bounded by its open tasks.
    Remote(RemoteState),
    /// The last of its channel's messages the agent took in, whole.
    LastMessage(Option<MessageId>),
    /// Where the agent stands in its channel's history, whole: small, and
    /// moved at almost every put (issue 440).
    Heard(Heard),
    /// The attachments its transcript numbered since stored, each with the
    /// message that carries it (issue 282).
    Attachments(Vec<(MessageId, ContentId)>),
}

impl Journaled for AgentChannelState {
    type Change = AgentChannelStateChange;

    fn changes(&self) -> Vec<Self::Change> {
        let mut changes = vec![
            AgentChannelStateChange::Threads(self.threads.clone()),
            AgentChannelStateChange::Asleep(self.asleep),
            AgentChannelStateChange::Batch(self.batch.clone()),
            AgentChannelStateChange::Remote(self.remote.clone()),
            AgentChannelStateChange::LastMessage(self.last_message),
            AgentChannelStateChange::Heard(self.heard.clone()),
        ];
        if !self.record.attachments.changes().is_empty() {
            changes.push(AgentChannelStateChange::Attachments(
                self.record.attachments.changes().to_vec(),
            ));
        }
        changes
    }

    /// The transcript, the prompt parts, the tool sets and the frames are marked stored by the
    /// store that wrote them.
    fn mark_stored(&mut self) {
        self.record.attachments.mark_stored();
    }

    fn apply(&mut self, change: Self::Change) -> Result<(), String> {
        match change {
            AgentChannelStateChange::Threads(threads) => self.threads = threads,
            AgentChannelStateChange::Asleep(asleep) => self.asleep = asleep,
            AgentChannelStateChange::Batch(batch) => self.batch = batch,
            AgentChannelStateChange::Remote(remote) => self.remote = remote,
            AgentChannelStateChange::LastMessage(message) => self.last_message = message,
            AgentChannelStateChange::Heard(heard) => self.heard = heard,
            AgentChannelStateChange::Attachments(given) => self.record.attachments.apply(given),
        }
        Ok(())
    }
}

/// Kept by its actor (issue 215): its prompt texts, tool sets and frames apart, written before
/// everything that names them, and its transcript (issues 380, 383, 426, 657). A state loaded holds
/// the texts and the tool sets its turns under way name, so that a turn cut off by a crash is
/// resumed with them, and no frame: the turn under way holds its own whole.
impl State for AgentChannelState {
    const KIND: StateKind = StateKind::new("agent_channel_state");
    type Key = (AgentId, ChannelId);

    fn parts(&mut self) -> Vec<Part<'_>> {
        // Its turns' contexts beside its record, borrowed apart: `turns` would borrow it whole.
        let under_way = self.threads.values().filter_map(|part| part.turn.as_ref());
        self.record.parts(under_way.map(|turn| &turn.work.context))
    }

    /// Whether the agent has work under way that goes on by itself once its channel runs again
    /// (issue 388): a turn in one of its threads stored at a step it resumes from
    /// (`AgentThreadState::has_work_under_way`), what it was asked and is yet to answer in a thread
    /// without a turn (`Batch`, issue 645) - in one with a turn, it waits for that turn -, or a
    /// remote task the remote agent works on.
    fn has_work_under_way(&self) -> bool {
        self.threads.values().any(AgentThreadState::has_work_under_way)
            || self.batch.is_ready(&self.threads_with_a_turn())
            || self.remote.has_work_under_way()
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::actor::ActorId;
    use crate::actor::{ActorState, EventContext};
    use crate::agent::testing::{asked_in, requested_operation};
    use crate::agent::AgentId;
    use crate::agent::{BatchTaken, Taking};
    use crate::approval::Approval;
    use crate::chain::Position;
    use crate::course::testing::in_tools;
    use crate::message::testing::{id, make_message};
    use crate::message::{CallMeasures, Message};
    use crate::question::{Addressee, Question, Questions};
    use crate::store::testing::{replayed, stored};
    use crate::tool::testing::make_tool_call;
    use crate::tool::ToolCallState;
    use crate::user::UserId;
    use chrono::Utc;

    /// `state` with `message` heard on the branch of `ThreadId::default()`, its attachments
    /// numbered, as its agent records what it hears.
    fn heard(state: &mut AgentChannelState, mut message: Message) {
        state.record.attachments.number(&mut message);
        state.record.transcript.push(ThreadId::default(), message);
    }

    /// The turn under way in the thread the tests run in, `ThreadId::default()`, to change it.
    fn turn_slot(state: &mut AgentChannelState) -> &mut Option<TurnState> {
        &mut state.threads.entry(ThreadId::default()).or_default().turn
    }

    /// A state whose part of `thread` holds `turn`.
    fn in_thread(thread: ThreadId, turn: Option<TurnState>) -> AgentChannelState {
        let part = AgentThreadState { turn, ..Default::default() };
        AgentChannelState {
            threads: BTreeMap::from([(thread, part)]),
            ..AgentChannelState::default()
        }
    }

    /// Holds in `state` a request to respond in `thread`, as a person's request of an operation
    /// that ended its batch leaves it (issue 645).
    fn hold_asked_in(state: &mut AgentChannelState, thread: ThreadId) {
        let command = Some(requested_operation(EventContext::default(), ActorId::None));
        let taken = BatchTaken { asked: asked_in(thread), command };
        let taking = state.batch.take(taken, &BTreeSet::new());
        assert!(matches!(taking, Taking::Command(_)), "the request handed out at once");
    }

    #[test]
    fn work_under_way_is_a_turn_of_any_thread_what_is_yet_to_answer_or_a_remote_task() {
        use crate::external_agent::{OpenTask, OpenTaskState, TaskId};
        assert!(!AgentChannelState::default().has_work_under_way(), "idle");
        let mut state = in_thread(ThreadId::default(), None);
        state.threads.insert(
            ThreadId::new(),
            AgentThreadState { turn: Some(TurnState::default()), ..Default::default() },
        );
        assert!(state.has_work_under_way(), "a turn in another thread goes on");

        // What it was asked and is yet to answer (issue 645), unless it waits for a turn there.
        let mut asked = AgentChannelState::default();
        hold_asked_in(&mut asked, ThreadId::default());
        assert!(asked.has_work_under_way(), "a request to answer");
        let asking = ToolCallState::pending(make_tool_call("ask"), Approval::default(), None);
        let waiting = TurnState { course: in_tools(vec![asking]), ..TurnState::default() };
        asked.threads.entry(ThreadId::default()).or_default().turn = Some(waiting);
        assert!(!asked.has_work_under_way(), "one that waits with a turn that waits for a person");

        let open = |state: OpenTaskState| {
            let mut external = AgentChannelState::default();
            external.remote.open_tasks.push(OpenTask {
                task: TaskId("t-1".to_string()),
                since: Utc::now(),
                state,
                unsaid: None,
                work: None,
            });
            external
        };
        assert!(open(OpenTaskState::Working).has_work_under_way(), "the remote agent works on it");
        assert!(!open(OpenTaskState::InputRequired).has_work_under_way(), "it waits for an answer");
    }

    #[test]
    fn an_agent_keeps_what_the_heads_of_its_transcript_reach() {
        let line = ThreadId::default();
        let mut state = AgentChannelState::default();
        state.record.transcript.extend(line, (1..=3).map(|n| make_message(id(n))).collect());
        let given = state.record.transcript.start_anew(line).expect("a branch");
        state.record.transcript.extend(line, vec![make_message(id(4))]);
        state.keep_window();
        assert!(
            state.record.transcript.prefix(&given).is_some(),
            "nothing goes before it is stored"
        );
        state.record.transcript.mark_stored();
        state.keep_window();
        assert_eq!(
            state.record.transcript.messages(line).len(),
            1,
            "the branch of its thread stays"
        );
        assert!(
            state.record.transcript.prefix(&given).is_none(),
            "what no head reaches is the store's"
        );
        state.record.transcript.start_anew(line);
        state.record.transcript.mark_stored();
        state.keep_window();
        assert_eq!(
            (state.record.transcript.digest(line), state.record.transcript.end().get()),
            (None, 4),
            "right after it began anew, nothing, and the next entry goes on after the last"
        );
    }

    #[test]
    fn what_changed_in_an_agents_channel_state_replays_onto_what_was_stored() {
        use crate::content::testing::make_content_ref;
        let mut state = AgentChannelState::default();
        state.record.transcript.push(ThreadId::default(), make_message(id(1)));
        let mut copy = stored(&mut state);

        heard(
            &mut state,
            Message { attachments: vec![make_content_ref("a.png", b"a")], ..make_message(id(2)) },
        );
        state.asleep = true;
        let asking = ToolCallState::pending(make_tool_call("ask"), Approval::default(), None);
        *turn_slot(&mut state) =
            Some(TurnState { course: in_tools(vec![asking]), ..TurnState::default() });
        let measures = CallMeasures { prompt_tokens: Some(5), ..CallMeasures::default() };
        state.threads.entry(ThreadId::default()).or_default().used =
            TokenUsage::counted(None, &measures);
        state.last_message = Some(id(2));
        state.heard.took(Position::new(4));
        state.heard.took_ahead(Position::new(7));
        // Asked before a person's request ended the batch (issue 645): held past where it stands.
        hold_asked_in(&mut state, ThreadId::default());

        let changes = state.changes();
        let parts: Vec<&str> = changes
            .iter()
            .map(|c| match c {
                AgentChannelStateChange::Threads(_) => "threads",
                AgentChannelStateChange::Asleep(_) => "asleep",
                AgentChannelStateChange::Batch(_) => "batch",
                AgentChannelStateChange::Remote(_) => "remote",
                AgentChannelStateChange::LastMessage(_) => "last_message",
                AgentChannelStateChange::Heard(_) => "heard",
                AgentChannelStateChange::Attachments(_) => "attachments",
            })
            .collect();
        assert_eq!(parts, ["threads", "asleep", "batch", "remote", "last_message", "heard", "attachments"], "the small parts whole, then what was added; the transcript, the prompt parts and the tool sets are the store's to write");
        replayed(&state, &mut copy);
        assert!(
            !copy.record.attachments.is_empty(),
            "the numbers its transcript gave attachments (issue 282)"
        );
        assert_eq!(
            copy.thread(ThreadId::default()).and_then(|part| part.used),
            state.thread(ThreadId::default()).and_then(|part| part.used),
            "the running total with them"
        );
        assert_eq!(
            copy.turn(ThreadId::default()).map(TurnState::standing),
            Some(ActorState::WaitingForUser),
            "where its turn stands in the thread"
        );
        assert!(copy.asleep, "and whether it sleeps, its own as a whole");
        let held = serde_json::to_value(&copy.batch).unwrap().to_string();
        assert!(held.contains("ResponseRequested"), "and what it is yet to answer: {held}");
        assert!(!held.contains("CommandRequested"), "never a command: {held}");
        assert_eq!(
            (copy.last_message, &copy.heard),
            (Some(id(2)), &state.heard),
            "and where it stands in its channel's history (issue 440)"
        );

        state.mark_stored();
        *turn_slot(&mut state) = None;
        state.heard.took(Position::new(5));
        assert_eq!(state.changes().len(), 6, "between turns a step is the small parts alone");
        replayed(&state, &mut copy);
        assert!(copy.turn(ThreadId::default()).is_none());
    }

    #[test]
    fn what_its_turns_wait_for_is_found_in_every_thread() {
        let call =
            |name: &str| ToolCallState::pending(make_tool_call(name), Approval::default(), None);
        let agent = ActorId::Agent(AgentId::new());
        // Its turn waiting in `thread`, as a turn begun there knows its thread.
        let waiting = |name: &str, thread: ThreadId| {
            let mut turn = TurnState { course: in_tools(vec![call(name)]), ..TurnState::default() };
            turn.work.event_context.sender_id = agent;
            turn.work.event_context.thread_id = thread;
            turn
        };
        let (line, second, third) = (ThreadId::default(), ThreadId::new(), ThreadId::new());
        let mut state = in_thread(line, None);
        *turn_slot(&mut state) = Some(waiting("first", line));
        state.threads.entry(second).or_default().turn = Some(waiting("second", second));
        let threads: BTreeSet<ThreadId> = state
            .pending_inquiries()
            .into_iter()
            .filter_map(|inquiry| match inquiry {
                Inquiry::Approval(asked) => Some(asked.thread_id),
                Inquiry::Questions(_) => None,
            })
            .collect();
        assert_eq!(threads, BTreeSet::from([line, second]), "an approval from each thread's turn");

        let questions = Questions {
            questions: vec![Question {
                header: "Name".to_string(),
                question: "Who?".to_string(),
                choices: Vec::new(),
                multi_select: false,
            }],
            ask: vec![Addressee::Actor(ActorId::None)],
            sensitive: false,
        };
        let asking = TurnState {
            course: in_tools(vec![ToolCallState::asking(make_tool_call("ask"), questions)]),
            ..waiting("third", third)
        };
        state.threads.entry(third).or_default().turn = Some(asking);
        let asked: Vec<ThreadId> = state
            .pending_inquiries()
            .into_iter()
            .filter_map(|inquiry| match inquiry {
                Inquiry::Questions(asked) => Some(asked.thread_id),
                Inquiry::Approval(_) => None,
            })
            .collect();
        assert_eq!(asked, [third], "and the questions of another thread's");
    }

    /// Issue 648: what a turn waits for is put on the request of the turn's initiator.
    #[test]
    fn what_its_turns_wait_for_is_put_on_the_request_of_their_initiator() {
        let call = ToolCallState::pending(make_tool_call("first"), Approval::default(), None);
        let alice = ActorId::User(UserId::new());
        let mut turn = TurnState { course: in_tools(vec![call]), ..TurnState::default() };
        turn.work.event_context.sender_id = ActorId::Agent(AgentId::new());
        turn.work.event_context.initiator_id = alice;
        let mut state = in_thread(ThreadId::default(), None);
        *turn_slot(&mut state) = Some(turn);
        let initiators: Vec<ActorId> = state
            .pending_inquiries()
            .into_iter()
            .filter_map(|inquiry| match inquiry {
                Inquiry::Approval(asked) => asked.on_request_of(),
                Inquiry::Questions(_) => None,
            })
            .collect();
        assert_eq!(initiators, [alice]);
    }

    #[test]
    fn what_its_calls_used_is_summed_over_its_threads_with_the_fullest_context() {
        let usage = |calls, context_tokens| TokenUsage {
            calls,
            prompt_tokens: 100 * calls,
            completion_tokens: 10 * calls,
            context_size: Some(1000),
            context_tokens,
        };
        assert_eq!(AgentChannelState::default().used(), None, "no call yet");
        // `ThreadId::default()` sorts before every other thread: the fuller context comes first in
        // one state, last in the other.
        for (first, later) in [(900, 300), (300, 900)] {
            let mut state = AgentChannelState::default();
            state.threads.entry(ThreadId::default()).or_default().used = Some(usage(1, first));
            state.threads.entry(ThreadId::new()).or_default().used = Some(usage(2, later));
            assert_eq!(
                state.used(),
                Some(TokenUsage {
                    calls: 3,
                    prompt_tokens: 300,
                    completion_tokens: 30,
                    context_size: Some(1000),
                    context_tokens: 900,
                }),
                "the calls and tokens of both, the context of the fuller"
            );
        }
    }

    /// Issue 653: the document of the state keeps its form with its record a part of it - the
    /// numbers of its attachments where they stood, nothing of the record's own, what is kept
    /// apart left out - and reads back with them.
    #[test]
    fn its_document_keeps_its_form_with_the_record_a_part_of_it() {
        use crate::content::testing::make_content_ref;
        let mut state = AgentChannelState::default();
        let heard =
            Message { attachments: vec![make_content_ref("a.png", b"a")], ..make_message(id(1)) };
        self::heard(&mut state, heard);
        let document = serde_json::to_value(&state).expect("serialized");
        let keys: BTreeSet<&str> =
            document.as_object().expect("an object").keys().map(String::as_str).collect();
        assert_eq!(keys, BTreeSet::from(["attachments", "heard", "last_message", "threads"]));
        assert_eq!(document["attachments"].as_array().map(Vec::len), Some(1), "as numbered");
        let read: AgentChannelState = serde_json::from_value(document).expect("read back");
        assert_eq!(read.record.attachments.named("a1").map(|(m, _)| m), Some(id(1)));
        assert!(read.record.transcript.messages(ThreadId::default()).is_empty(), "kept apart");
    }

    #[test]
    fn what_changed_in_an_external_agents_state_replays_onto_what_was_stored() {
        use crate::external_agent::{ConversationId, OpenTask, OpenTaskState, TaskId};
        let mut state = AgentChannelState::default();
        state.record.transcript.extend(ThreadId::default(), vec![make_message(id(1))]);
        let mut copy = stored(&mut state);
        assert!(copy.remote.is_empty(), "nothing kept of the remote side yet");

        state.record.transcript.extend(ThreadId::default(), vec![make_message(id(2))]);
        let remote = &mut state.remote;
        remote.conversation = Some(ConversationId("c-1".to_string()));
        remote.open_tasks.push(OpenTask {
            task: TaskId("t-1".to_string()),
            since: Utc::now(),
            state: OpenTaskState::Working,
            unsaid: Some("so far".to_string()),
            work: None,
        });
        assert_eq!(state.changes().len(), 6, "the small parts; the transcript is the store's");
        replayed(&state, &mut copy);

        state.mark_stored();
        state.remote.open_tasks.clear();
        assert_eq!(state.changes().len(), 6, "the small parts alone");
        replayed(&state, &mut copy);
        assert!(copy.remote.open_tasks.is_empty());
    }
}
