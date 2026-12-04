//! What an agent stores of its channel (the prototype's `AgentChannelState`): its threads, the
//! turn under way in each, and the transcript its model is given.
//!
//! Only what the machine's rules need is kept: what was said is a line of text, a classification
//! is the one flag `lowered`, and the transcript is one list of every thread's entries rather than
//! a tree of branches.

use crate::course::{Call, CallResult, Course, LoopStep};
use std::collections::BTreeMap;

/// A thread of the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ThreadId(pub u32);

/// A turn of the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TurnId(pub u32);

/// A tool call of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CallId(pub u32);

/// A participant of the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActorId(pub u32);

/// What an agent stores of its channel, as a whole.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentState {
    /// Whether the agent sleeps: it then takes up no turn and answers no request. Written by the
    /// machine, which holds it, whenever it stores.
    pub asleep: bool,
    /// What it keeps of each thread it takes part in.
    pub threads: BTreeMap<ThreadId, ThreadPart>,
    /// What its model is given, in order, each entry on the branch of its thread.
    pub transcript: Vec<(ThreadId, Entry)>,
    /// Whether the channel was lowered below what the turns under way saw (issue 141): stands in
    /// for asking the runtime whether a turn still flows into its channel.
    pub lowered: bool,
    /// The last id handed out, of a turn or a call.
    last_id: u32,
}

/// What an agent keeps of one thread (issue 602).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThreadPart {
    /// The turn under way in the thread: one that runs, waits for a person, or is to end.
    pub turn: Option<Turn>,
    /// The turn given up in the thread because its answer was asked for again (issue 235), until
    /// a turn begins there: the request on its way finds it so.
    pub given_up_for: Option<TurnId>,
    /// The turn that ended last in the thread as it should, with its initiator, while nothing else
    /// came in the thread since (issue 567): a request of that initiator right after it is
    /// answered by it.
    pub answered_by: Option<(TurnId, ActorId)>,
}

/// One turn of the agent: who it is for, what it staged, and what kind of turn it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub id: TurnId,
    /// Whose request it answers, or whose command it carries out.
    pub initiator: ActorId,
    /// What it staged for system services, committed as it is taken over (issue 518).
    pub staged: Vec<String>,
    pub kind: TurnKind,
}

/// The two kinds of turn: an answer, or a command carried out (issue 269).
#[derive(Debug, Clone, PartialEq)]
pub enum TurnKind {
    /// It answers: how it works towards its answer, and how it ends once that is decided - stored,
    /// so that a turn cut off between deciding its end and taking it over is ended as it resumes.
    Answer { course: Course, ending: Option<Ending> },
    /// It carries out a command: no model, no tools, never resumed.
    Command { command: String },
}

/// How an answering turn ends, once decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// Its answer is done; the agent lands as `then` says.
    Done { then: Landing },
    /// It was cancelled: taken over without its answer.
    Cancelled,
    /// It is given up: nothing of it is taken over (issue 145).
    GivenUp(GivenUp),
}

/// Where the agent lands after a turn: awake, or asleep (the `stop` tool).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    Awake,
    Asleep,
}

/// Why a turn was given up (issue 145).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GivenUp {
    /// A step failed (issue 02); what its users are told.
    Failed(String),
    /// What the turn saw may no longer flow into the channel (issue 141).
    Lowered,
    /// The agent left the channel.
    Left,
    /// Its answer was asked for again (issue 235).
    Retried,
    /// It asked the model as often as it may (issue 411).
    CallLimit,
}

/// An entry of the transcript.
#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    /// What another participant said.
    Heard(String),
    /// What the agent said, internal if it is a step of a plan, with the calls it made.
    Said { text: String, internal: bool, calls: Vec<CallId> },
    /// The results of the calls of a tool step, internal as the message that made them: written
    /// once the step ends, in the order the calls were made.
    ToolResults { results: Vec<(CallId, CallResult)>, internal: bool },
    /// An instruction placed for the model.
    Prompt(String),
    /// Something the agent is told rather than hears, or given to read.
    Noted(String),
    /// A turn was taken over, cancelled or not.
    TakenOver { turn: TurnId, cancelled: bool },
    /// A turn was given up.
    GaveUp { turn: TurnId, reason: GivenUp },
}

impl AgentState {
    /// A new id, of a turn or a call.
    pub fn new_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    /// What it keeps of `thread`, made if it keeps nothing yet.
    pub fn part(&mut self, thread: ThreadId) -> &mut ThreadPart {
        self.threads.entry(thread).or_default()
    }

    /// The turn under way in `thread`, if any.
    pub fn turn(&self, thread: ThreadId) -> Option<&Turn> {
        self.threads.get(&thread)?.turn.as_ref()
    }

    /// The turn under way in `thread`, if any, to change.
    pub fn turn_mut(&mut self, thread: ThreadId) -> Option<&mut Turn> {
        self.threads.get_mut(&thread)?.turn.as_mut()
    }

    /// The course of the answering turn under way in `thread`, if any, to change.
    pub fn course_mut(&mut self, thread: ThreadId) -> Option<&mut Course> {
        self.turn_mut(thread)?.course_mut()
    }

    /// The entries of the branch of `thread`, in order.
    pub fn entries(&self, thread: ThreadId) -> impl Iterator<Item = &Entry> {
        self.transcript.iter().filter(move |(of, _)| *of == thread).map(|(_, entry)| entry)
    }

    /// Replaces the branch of `thread` by `replacement` (a compaction, issue 284).
    pub fn compact(&mut self, thread: ThreadId, replacement: Vec<Entry>) {
        self.transcript.retain(|(of, _)| *of != thread);
        self.transcript.extend(replacement.into_iter().map(|entry| (thread, entry)));
    }

    /// Writes `entry`, which came from outside the turn, into the branch of `thread` - after the
    /// tool message of the step under way there if its turn stands in a tool step, since nothing
    /// may stand between calls and their results (issue 389).
    pub fn note(&mut self, thread: ThreadId, entry: Entry) {
        let in_step =
            self.course_mut(thread).and_then(|course| match &mut course.active_mut().step {
                LoopStep::Tools(step) => Some(step),
                LoopStep::CallModel | LoopStep::Activity => None,
            });
        match in_step {
            Some(step) => step.after_step.push(entry),
            None => self.transcript.push((thread, entry)),
        }
    }
}

/// What a tool's call reads of its turn, given to it as it starts - and shared by the calls that
/// start with it -, so that the machine writes the turn while they run: what the turn staged, the
/// steps of its plan, and the calls of its step as they stood.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnView {
    pub staged: Vec<String>,
    pub plan_steps: usize,
    pub calls: Vec<Call>,
}

impl Turn {
    /// What a call reads of it, as it stands now.
    pub fn view(&self) -> TurnView {
        let course = self.course();
        let calls = match course.map(|course| &course.active().step) {
            Some(LoopStep::Tools(step)) => step.calls.clone(),
            _ => Vec::new(),
        };
        let plan_steps = course.map_or(0, Course::plan_steps);
        TurnView { staged: self.staged.clone(), plan_steps, calls }
    }

    /// Its course, if it answers.
    pub fn course(&self) -> Option<&Course> {
        match &self.kind {
            TurnKind::Answer { course, .. } => Some(course),
            TurnKind::Command { .. } => None,
        }
    }

    /// Its course, if it answers, to change.
    pub fn course_mut(&mut self) -> Option<&mut Course> {
        match &mut self.kind {
            TurnKind::Answer { course, .. } => Some(course),
            TurnKind::Command { .. } => None,
        }
    }

    /// How it ends, if that is decided.
    pub fn ending(&self) -> Option<Ending> {
        match &self.kind {
            TurnKind::Answer { ending, .. } => ending.clone(),
            TurnKind::Command { .. } => None,
        }
    }

    /// Whether it goes on by itself (issues 388, 602): an answer that is to end, or whose next
    /// step runs - not one whose tool step waits for a person. A command is carried out, never
    /// taken up.
    pub fn runnable(&self) -> bool {
        match &self.kind {
            TurnKind::Answer { ending: Some(_), .. } => true,
            TurnKind::Answer { course, ending: None } => match &course.active().step {
                LoopStep::CallModel | LoopStep::Activity => true,
                LoopStep::Tools(step) => !step.startable().is_empty() || step.finished(),
            },
            TurnKind::Command { .. } => false,
        }
    }
}
