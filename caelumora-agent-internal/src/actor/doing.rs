//! What an agent run here works on, and how far its step is (`Doing`).
//!
//! It works on nothing or on a turn: being prepared, a step of it running, an activity among them,
//! the calls of its tool step that run, or between its steps. Where the agent stands is derived
//! from it and its state, never kept, and so is what the agent publishes (`Doing::published`).

use crate::turn::TurnChanges;
use caelumora_agent_body::actor::agent_control::{Published, PublishedTurn};
use caelumora_agent_body::actor::waiting::Waiting;
use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_body::telling::Telling;
use caelumora_domain::actor::{ActorState, Envelope};
use caelumora_domain::channel::ThreadId;
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::turn::TurnState;
use std::collections::{BTreeMap, BTreeSet};
use std::mem;

/// A turn begun and being prepared (`Step::Prepare`): the request it answers, and what beginning
/// it told - held back until the turn is prepared, as what it changed is (`Storing::HeldBack`),
/// so that a turn without its tools and context is never stored, and what is told follows what is
/// stored (issue 667).
#[derive(Debug)]
struct Preparing {
    request: Envelope,
    telling: Telling,
}

/// What an agent run here works on, and how far its step is (issue 667): nothing, or a turn - from
/// its beginning to its end, or until it waits for a person. Where the agent stands is
/// derived from it and the agent's state (`standing`), never kept.
#[derive(Debug)]
pub(super) enum Doing {
    /// Nothing: it is between turns, and its turns under way, if any, wait.
    Nothing,
    /// The turn under way in a thread, and how far its step is.
    Turn(TurnWorkedOn),
}

/// The turn an agent works on: its thread, and how far its step is.
#[derive(Debug)]
pub(super) struct TurnWorkedOn {
    thread: ThreadId,
    at: TurnAt,
}

/// How far the turn an agent works on is with its step.
#[derive(Debug)]
enum TurnAt {
    /// Being prepared (`Step::Prepare`), what beginning it told and changed held back.
    Preparing(Box<Preparing>),
    /// A step of it runs, whose end the machine has not taken.
    Stepping,
    /// An activity due before its next model call is carried out (`Step::CarryOut`, issue 284),
    /// whose end the machine has not taken: the agent is busy (issue 688).
    CarryingOut,
    /// Calls of its tool step run (issue 667), whose ends the machine has not taken: by their
    /// places in the step, the failure it gives the turn up for once the last has ended, if the
    /// turn failed meanwhile - so that no end of a call comes after the turn is gone -, and what
    /// calls that ended brought, held until every earlier call that runs has ended, to be taken
    /// over in the order the model made them among the calls that ran at once (`Doing::end_call`).
    Calling { running: BTreeSet<usize>, failed: Option<String>, ended: BTreeMap<usize, Brought> },
    /// Between its steps: the next move goes on with it.
    Between,
}

/// What a call of a turn's tool step brought as it ended: its result, and what it changes of its
/// turn (`StepEnd::CallDone`).
pub(super) type Brought = (ToolCallResult, TurnChanges);

/// What the end of a call of a turn's tool step comes to (`Doing::end_call`), with what calls
/// that ended brought that no earlier call that runs holds back any more, by their places, in the
/// order the model made them - to be taken over now.
pub(super) enum CallEnd {
    /// Of a call it does not run: none of its turn's calls that run - whose turn is gone, or that
    /// it never started.
    Stale,
    /// Of one of the calls that run, others running still.
    Others(Vec<(usize, Brought)>),
    /// Of the last call that ran, with the failure the turn is to be given up for, if it failed
    /// meanwhile.
    Last { failed: Option<String>, taken: Vec<(usize, Brought)> },
}

impl Doing {
    /// The turn under way in `thread`, between its steps.
    pub(super) fn between(thread: ThreadId) -> Self {
        Doing::Turn(TurnWorkedOn { thread, at: TurnAt::Between })
    }

    /// The turn begun in `thread` and being prepared, for `request`, `telling` what its beginning
    /// told, held back.
    pub(super) fn begun(thread: ThreadId, request: Envelope, telling: Telling) -> Self {
        let preparing = Box::new(Preparing { request, telling });
        Doing::Turn(TurnWorkedOn { thread, at: TurnAt::Preparing(preparing) })
    }

    /// What an agent whose state in its channel is `agent_channel` works on as it resumes: the turn
    /// it goes on with (`AgentChannel::resumes_in`), between its steps, else nothing.
    pub(super) fn resuming(agent_channel: &AgentChannel) -> Self {
        agent_channel.resumes_in().map_or(Doing::Nothing, Doing::between)
    }

    /// How far the step of the turn it works on is, if it works on one.
    fn at(&self) -> Option<&TurnAt> {
        match self {
            Doing::Turn(turn) => Some(&turn.at),
            Doing::Nothing => None,
        }
    }

    /// How far the step of the turn it works on is, to change, if it works on one.
    fn at_mut(&mut self) -> Option<&mut TurnAt> {
        match self {
            Doing::Turn(turn) => Some(&mut turn.at),
            Doing::Nothing => None,
        }
    }

    /// The thread of the turn it works on.
    pub(super) fn thread(&self) -> Option<ThreadId> {
        match self {
            Doing::Turn(turn) => Some(turn.thread),
            Doing::Nothing => None,
        }
    }

    /// Whether a step of what it works on runs - preparing a turn included, calls of its tool
    /// step.
    pub(super) fn stepping(&self) -> bool {
        match self {
            Doing::Turn(turn) => !matches!(turn.at, TurnAt::Between),
            Doing::Nothing => false,
        }
    }

    /// Whether a step of the turn in `thread` runs.
    pub(super) fn steps_in(&self, thread: ThreadId) -> bool {
        self.thread() == Some(thread) && self.stepping()
    }

    /// Whether the turn it works on is being prepared: neither stored nor told before it is.
    pub(super) fn preparing(&self) -> bool {
        matches!(self.at(), Some(TurnAt::Preparing(_)))
    }

    /// A step it asked for starts: the turn it works on steps - one being prepared is that step.
    pub(super) fn start_step(&mut self) {
        if let Some(at @ TurnAt::Between) = self.at_mut() {
            *at = TurnAt::Stepping;
        }
    }

    /// The activity it asked for starts, a step of the turn it works on: the agent is busy.
    pub(super) fn start_activity(&mut self) {
        if let Some(at @ TurnAt::Between) = self.at_mut() {
            *at = TurnAt::CarryingOut;
        }
    }

    /// The call at `index` of the turn's tool step it asked for starts, beside those that run.
    pub(super) fn start_call(&mut self, index: usize) {
        let Some(at) = self.at_mut() else { return };
        match at {
            TurnAt::Calling { running, .. } => {
                running.insert(index);
            }
            _ => {
                let running = BTreeSet::from([index]);
                *at = TurnAt::Calling { running, failed: None, ended: BTreeMap::new() };
            }
        }
    }

    /// The step it ran ended: the turn it works on is between its steps again; what preparing it
    /// held back - the request it answers, and what its beginning told -, if it was being prepared.
    /// Calls that run are no such step (`end_call`).
    pub(super) fn end_step(&mut self) -> Option<(Envelope, Telling)> {
        let Some(at @ (TurnAt::Preparing(_) | TurnAt::Stepping | TurnAt::CarryingOut)) =
            self.at_mut()
        else {
            return None;
        };
        match mem::replace(at, TurnAt::Between) {
            TurnAt::Preparing(preparing) => Some((preparing.request, preparing.telling)),
            _ => None,
        }
    }

    /// Whether calls of the turn's tool step run.
    pub(super) fn calling(&self) -> bool {
        matches!(self.at(), Some(TurnAt::Calling { .. }))
    }

    /// The call at `index` of the turn's tool step ended, bringing `brought` - or never started,
    /// as what started it could not be told, bringing nothing -: what it brought is held until
    /// every earlier call that runs has ended, so that among calls that ran at once what they
    /// bring is taken over in the order the model made them, not in the order they ended (issue
    /// 667) - the order as they really ran, which across a call started later may depend on
    /// timing; between its steps once no other runs.
    pub(super) fn end_call(&mut self, index: usize, brought: Option<Brought>) -> CallEnd {
        let Some(at) = self.at_mut() else { return CallEnd::Stale };
        let TurnAt::Calling { running, failed, ended } = at else { return CallEnd::Stale };
        if !running.remove(&index) {
            return CallEnd::Stale;
        }
        if let Some(brought) = brought {
            ended.insert(index, brought);
        }
        let held = match running.first() {
            Some(first) => ended.split_off(first),
            None => BTreeMap::new(),
        };
        let taken = mem::replace(ended, held).into_iter().collect();
        if !running.is_empty() {
            return CallEnd::Others(taken);
        }
        let failed = failed.take();
        *at = TurnAt::Between;
        CallEnd::Last { failed, taken }
    }

    /// The calls of the turn's tool step that ended and whose ends are held, by their places
    /// (`end_call`): no longer running, nor to be broken off or interrupted.
    pub(super) fn ended_calls(&self) -> impl Iterator<Item = usize> + '_ {
        let ended = match self.at() {
            Some(TurnAt::Calling { ended, .. }) => Some(ended),
            _ => None,
        };
        ended.into_iter().flat_map(BTreeMap::keys).copied()
    }

    /// The calls of the turn's tool step that run, by their places.
    pub(super) fn calls(&self) -> impl Iterator<Item = usize> + '_ {
        let running = match self.at() {
            Some(TurnAt::Calling { running, .. }) => Some(running),
            _ => None,
        };
        running.into_iter().flatten().copied()
    }

    /// Holds back the turn's failure, `message`, while calls of its tool step run - the first
    /// failure standing -, to give the turn up for once the last has ended; whether it did.
    pub(super) fn hold_failure(&mut self, message: String) -> bool {
        match self.at_mut() {
            Some(TurnAt::Calling { failed, .. }) => {
                failed.get_or_insert(message);
                true
            }
            _ => false,
        }
    }

    /// Whether the turn failed while calls of its tool step run: no call starts any more.
    pub(super) fn failing(&self) -> bool {
        matches!(self.at(), Some(TurnAt::Calling { failed: Some(_), .. }))
    }

    /// What the agent publishes that works on this, its state in its channel `agent_channel`: where
    /// it stands (`standing`), where it answers, and its turns under way, the one it works on, then
    /// those that wait (`waiting_threads`), each as its state holds it.
    pub fn published(&self, agent_channel: &AgentChannel) -> Published {
        let standing = self.standing(agent_channel);
        let turns =
            self.thread().into_iter().chain(self.waiting_threads(agent_channel)).filter_map(
                |thread| {
                    let turn = agent_channel.state().turn(thread)?;
                    // A call that ended, its end held back (`ended_calls`), is none to interrupt.
                    let ended: Vec<String> = match self.thread() == Some(thread) {
                        true => self.ended_calls().filter_map(|at| call_id(turn, at)).collect(),
                        false => Vec::new(),
                    };
                    let mut calls = calls_to_interrupt(turn);
                    calls.retain(|call| !ended.contains(call));
                    let published =
                        PublishedTurn { turn: turn.work.turn_id, ending: turn.ending, calls };
                    Some((thread, published))
                },
            );
        let answering_in = self.thread().filter(|_| standing.answers());
        Published::new(standing, answering_in, turns)
    }

    /// Where the agent stands as a whole, its state in its channel `agent_channel`: asleep,
    /// whatever it works on - a person's call carried out asleep, or a turn that waited ended
    /// asleep (issue 667) -, else busy while an activity of the turn it works on runs (issue 688),
    /// at the step of that turn (`TurnState::standing`), waiting for a person while a turn of it
    /// waits (issue 602), or idle.
    pub(super) fn standing(&self, agent_channel: &AgentChannel) -> ActorState {
        match self {
            _ if agent_channel.state().asleep => ActorState::Sleeping,
            Doing::Turn(TurnWorkedOn { at: TurnAt::CarryingOut, .. }) => ActorState::Busy,
            Doing::Turn(turn) => agent_channel
                .state()
                .turn(turn.thread)
                .map_or(ActorState::Idle, TurnState::standing),
            Doing::Nothing if !self.waiting_threads(agent_channel).is_empty() => {
                ActorState::WaitingForUser
            }
            Doing::Nothing => ActorState::Idle,
        }
    }

    /// The threads of the turns that wait (issue 602), its state in its channel `agent_channel`:
    /// every turn under way but the one it works on - one that waits for a person, and one that
    /// goes on by itself and is not taken up yet.
    pub(super) fn waiting_threads(&self, agent_channel: &AgentChannel) -> BTreeSet<ThreadId> {
        let mut waiting = agent_channel.state().threads_with_a_turn();
        if let Some(thread) = self.thread() {
            waiting.remove(&thread);
        }
        waiting
    }

    /// The turns that wait (`waiting_threads`), each with the tool step it waits at (issue 690):
    /// what comes between turns is judged against.
    pub(super) fn waiting(&self, agent_channel: &AgentChannel) -> Waiting {
        let state = agent_channel.state();
        let step = |thread| state.turn(thread).and_then(TurnState::tool_step).cloned();
        let waiting = self.waiting_threads(agent_channel).into_iter();
        waiting.map(|thread| (thread, step(thread))).collect()
    }
}

/// The calls of the tool step of `turn` a user may interrupt alone (`ToolStep::interruptible`).
fn calls_to_interrupt(turn: &TurnState) -> Vec<String> {
    let Some(step) = turn.tool_step() else { return Vec::new() };
    step.interruptible().filter_map(|(_, call)| call.tool_call.id.clone()).collect()
}

/// The id of the call at `at` of the tool step of `turn`, if it has one.
fn call_id(turn: &TurnState, at: usize) -> Option<String> {
    turn.tool_step()?.calls().get(at)?.tool_call.id.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_api::actor::Answering;
    use caelumora_domain::actor::{ActorEvent, ActorId, RequestReason};
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::tool::ToolCall;
    use caelumora_domain::work::{TurnId, Work};

    /// What the call `id` brings as it ends.
    fn brought(id: &str) -> Brought {
        let call = ToolCall::new(Some(id.to_string()), id, serde_json::Value::Null);
        let result =
            ToolCallResult::of(&call, Default::default(), id.to_string(), Default::default());
        (result, TurnChanges::default())
    }

    /// The places of what an end hands over, in its order.
    fn places(taken: &[(usize, Brought)]) -> Vec<usize> {
        taken.iter().map(|(place, _)| *place).collect()
    }

    /// Issue 667: among calls that run at once, what a later call brings that ends first is held
    /// until every earlier one has ended - no longer to be interrupted meanwhile -, and what was
    /// held is handed over in the order the model made the calls.
    #[test]
    fn what_calls_bring_is_handed_over_in_the_order_they_were_made() {
        let mut doing = Doing::between(ThreadId::default());
        (0..3).for_each(|index| doing.start_call(index));
        assert!(doing.calling() && doing.stepping(), "calls run");
        let CallEnd::Others(taken) = doing.end_call(2, Some(brought("c"))) else {
            panic!("earlier calls run still")
        };
        assert!(taken.is_empty(), "held behind the earlier ones");
        let CallEnd::Others(taken) = doing.end_call(0, Some(brought("a"))) else {
            panic!("a call runs still")
        };
        assert_eq!(places(&taken), [0], "no earlier call runs: handed over");
        assert_eq!(doing.ended_calls().collect::<Vec<_>>(), [2], "its end held, not to interrupt");
        assert_eq!(doing.calls().collect::<Vec<_>>(), [1], "the one that runs");
        let CallEnd::Last { failed, taken } = doing.end_call(1, Some(brought("b"))) else {
            panic!("the last call ended")
        };
        assert_eq!((failed, places(&taken)), (None, vec![1, 2]), "in the order they were made");
        assert!(!doing.calling() && !doing.stepping(), "between its steps");
    }

    /// Issue 667: a failure while calls run is held - the first standing - and comes with the end
    /// of the last; an end of a call it does not run is recognised as stale.
    #[test]
    fn the_first_failure_while_calls_run_comes_with_the_last_end() {
        let mut doing = Doing::between(ThreadId::default());
        assert!(!doing.hold_failure("none".to_string()), "no call runs: nothing to hold it for");
        doing.start_call(0);
        doing.start_call(1);
        let held = doing.hold_failure("first".to_string());
        assert!(held && doing.hold_failure("second".to_string()), "held while calls run");
        assert!(doing.failing(), "no call starts any more");
        assert!(matches!(doing.end_call(2, None), CallEnd::Stale), "a call it never ran");
        assert!(matches!(doing.end_call(0, None), CallEnd::Others(_)), "one runs still");
        let CallEnd::Last { failed, .. } = doing.end_call(1, None) else {
            panic!("the last call ended")
        };
        assert_eq!(failed.as_deref(), Some("first"), "the first failure stands");
        assert!(matches!(doing.end_call(1, None), CallEnd::Stale), "its calls have ended");
    }

    /// Issues 299, 602, 667: where the agent stands is derived from what it works on and its
    /// state: asleep first, else the step of the turn it works on, waiting while a turn of it
    /// waits, or idle; and every turn but the one it works on waits.
    #[test]
    fn where_it_stands_and_which_turns_wait_is_derived_from_what_it_works_on() {
        let (line, other) = (ThreadId::default(), ThreadId::new());
        let mut agent_channel = AgentChannel::default();
        assert_eq!(Doing::Nothing.standing(&agent_channel), ActorState::Idle, "nothing under way");
        let on_line = Doing::between(line);
        assert_eq!(on_line.standing(&agent_channel), ActorState::Idle, "no turn in its thread");
        let work = || Work::new(Default::default(), None, Default::default(), Default::default());
        agent_channel.begin_turn(line, work());
        agent_channel.begin_turn(other, work());
        assert_eq!(on_line.standing(&agent_channel), ActorState::Planning, "the step of its turn");
        let mut busy = Doing::between(line);
        busy.start_activity();
        assert_eq!(busy.standing(&agent_channel), ActorState::Busy, "while an activity of it runs");
        assert!(busy.steps_in(line), "an activity is a step");
        assert!(busy.end_step().is_none(), "nothing held back");
        assert_eq!(
            busy.standing(&agent_channel),
            ActorState::Planning,
            "once it ended, its step again"
        );
        busy.start_step();
        busy.start_activity();
        assert_eq!(busy.standing(&agent_channel), ActorState::Planning, "only between its steps");
        assert_eq!(
            on_line.waiting_threads(&agent_channel),
            BTreeSet::from([other]),
            "all but the one worked on"
        );
        let waiting = BTreeSet::from([line, other]);
        assert_eq!(Doing::Nothing.waiting_threads(&agent_channel), waiting, "every turn");
        assert_eq!(
            Doing::Nothing.standing(&agent_channel),
            ActorState::WaitingForUser,
            "a turn waits"
        );
        agent_channel.sleep();
        assert_eq!(
            on_line.standing(&agent_channel),
            ActorState::Sleeping,
            "asleep, whatever it works on"
        );
    }

    /// Issue 667: the turn an agent works on is prepared, then steps, and stands between its
    /// steps; what preparing it held back comes out once, as the preparing ends.
    #[test]
    fn the_turn_it_works_on_hands_back_what_its_preparing_held_back_once() {
        let thread = ThreadId::default();
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        assert!(!Doing::Nothing.stepping(), "nothing worked on, no step");
        let agent = ActorId::Agent(AgentId::new());
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let own = Answering::own(session, channel, thread, agent, "agent");
        let mut telling = Telling::default();
        telling.tell(&own, ActorEvent::ResponseStarted { turn_id: TurnId::new() });
        let asked_at = request.timestamp;
        let mut doing = Doing::begun(thread, request, telling);
        assert!(doing.preparing() && doing.steps_in(thread), "preparing is a step");
        doing.start_step();
        assert!(doing.preparing(), "the step it starts");
        let held_back = doing.end_step().map(|(request, telling)| {
            (
                matches!(request.event, ActorEvent::ResponseRequested { .. }),
                request.timestamp,
                telling.events().count(),
            )
        });
        assert_eq!(held_back, Some((true, asked_at, 1)), "the request and what it held back");
        assert!(!doing.stepping() && !doing.preparing(), "between its steps");
        assert!(doing.end_step().is_none(), "once");
        doing.start_step();
        assert!(doing.steps_in(thread) && !doing.steps_in(ThreadId::new()), "in its thread alone");
        assert!(doing.end_step().is_none(), "nothing held back");
    }
}
