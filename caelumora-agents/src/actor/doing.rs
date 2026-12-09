//! What an agent run here works on, and how far its step is (issue 667): nothing, a turn - being
//! prepared, a step of it running, the calls of its tool step that run, or between its steps -, or
//! a command (`Doing`); where the agent stands is derived from it and its state, never kept.

use crate::telling::Telling;
use crate::turn::TurnChanges;
use caelumora_domain::actor::{ActorState, Envelope};
use caelumora_domain::agent::{AgentChannelState, AgentThreadState};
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
pub(super) struct Preparing {
    pub(super) request: Envelope,
    pub(super) telling: Telling,
}

/// What an agent run here works on, and how far its step is (issue 667): nothing, a turn - from its
/// beginning to its end, or until it waits for a person -, or a command. Where the agent stands is
/// derived from it and the agent's state (`standing`), never kept.
#[derive(Debug)]
pub(super) enum Doing {
    /// Nothing: it is between turns, and its turns under way, if any, wait.
    Nothing,
    /// The turn under way in `thread`, at `at`.
    Turn { thread: ThreadId, at: TurnAt },
    /// The command a request asks for, carried out as a step from its beginning (issue 269).
    Command(Box<Envelope>),
}

/// How far the turn an agent works on is with its step.
#[derive(Debug)]
pub(super) enum TurnAt {
    /// Being prepared (`Step::Prepare`), what beginning it told and changed held back.
    Preparing(Box<Preparing>),
    /// A step of it runs, whose end the machine has not taken.
    Stepping,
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
    /// What an agent whose state in its channel is `state` works on as it resumes: the turn it
    /// goes on with (`AgentChannelState::resumes_in`), between its steps, else nothing.
    pub(super) fn resuming(state: &AgentChannelState) -> Self {
        let between = |thread| Doing::Turn { thread, at: TurnAt::Between };
        state.resumes_in().map_or(Doing::Nothing, between)
    }

    /// The thread of the turn it works on.
    pub(super) fn thread(&self) -> Option<ThreadId> {
        match self {
            Doing::Turn { thread, .. } => Some(*thread),
            Doing::Nothing | Doing::Command(_) => None,
        }
    }

    /// Whether a step of what it works on runs - preparing a turn included, calls of its tool step,
    /// a command always.
    pub(super) fn stepping(&self) -> bool {
        match self {
            Doing::Turn { at, .. } => !matches!(at, TurnAt::Between),
            Doing::Command(_) => true,
            Doing::Nothing => false,
        }
    }

    /// Whether a step of the turn in `thread` runs.
    pub(super) fn steps_in(&self, thread: ThreadId) -> bool {
        self.thread() == Some(thread) && self.stepping()
    }

    /// Whether the turn it works on is being prepared: neither stored nor told before it is.
    pub(super) fn preparing(&self) -> bool {
        matches!(self, Doing::Turn { at: TurnAt::Preparing(_), .. })
    }

    /// A step it asked for starts: the turn it works on steps - one being prepared is that step.
    pub(super) fn start_step(&mut self) {
        if let Doing::Turn { at: at @ TurnAt::Between, .. } = self {
            *at = TurnAt::Stepping;
        }
    }

    /// The call at `index` of the turn's tool step it asked for starts, beside those that run.
    pub(super) fn start_call(&mut self, index: usize) {
        let Doing::Turn { at, .. } = self else { return };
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
    /// held back, if it was being prepared. Calls that run are no such step (`end_call`).
    pub(super) fn end_step(&mut self) -> Option<Preparing> {
        let Doing::Turn { at: at @ (TurnAt::Preparing(_) | TurnAt::Stepping), .. } = self else {
            return None;
        };
        match mem::replace(at, TurnAt::Between) {
            TurnAt::Preparing(preparing) => Some(*preparing),
            _ => None,
        }
    }

    /// Whether calls of the turn's tool step run.
    pub(super) fn calling(&self) -> bool {
        matches!(self, Doing::Turn { at: TurnAt::Calling { .. }, .. })
    }

    /// The call at `index` of the turn's tool step ended, bringing `brought` - or never started,
    /// as what started it could not be told, bringing nothing -: what it brought is held until
    /// every earlier call that runs has ended, so that among calls that ran at once what they
    /// bring is taken over in the order the model made them, not in the order they ended (issue
    /// 667) - the order as they really ran, which across a call started later may depend on
    /// timing; between its steps once no other runs.
    pub(super) fn end_call(&mut self, index: usize, brought: Option<Brought>) -> CallEnd {
        let Doing::Turn { at: at @ TurnAt::Calling { .. }, .. } = self else {
            return CallEnd::Stale;
        };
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
        let ended = match self {
            Doing::Turn { at: TurnAt::Calling { ended, .. }, .. } => Some(ended),
            _ => None,
        };
        ended.into_iter().flat_map(BTreeMap::keys).copied()
    }

    /// The calls of the turn's tool step that run, by their places.
    pub(super) fn calls(&self) -> impl Iterator<Item = usize> + '_ {
        let running = match self {
            Doing::Turn { at: TurnAt::Calling { running, .. }, .. } => Some(running),
            _ => None,
        };
        running.into_iter().flatten().copied()
    }

    /// Holds back the turn's failure, `message`, while calls of its tool step run - the first
    /// failure standing -, to give the turn up for once the last has ended; whether it did.
    pub(super) fn hold_failure(&mut self, message: String) -> bool {
        match self {
            Doing::Turn { at: TurnAt::Calling { failed, .. }, .. } => {
                failed.get_or_insert(message);
                true
            }
            _ => false,
        }
    }

    /// Whether the turn failed while calls of its tool step run: no call starts any more.
    pub(super) fn failing(&self) -> bool {
        matches!(self, Doing::Turn { at: TurnAt::Calling { failed: Some(_), .. }, .. })
    }

    /// Where the agent stands as a whole, its state in its channel `state`: asleep, whatever it
    /// works on - a command carried out asleep (issue 299), or a turn that waited ended asleep, the
    /// only turn it takes up asleep (issue 667) -, else at the step of the turn it works on
    /// (`TurnState::standing`), carrying out a command, waiting for a person while a turn of it
    /// waits (issue 602), or idle.
    pub(super) fn standing(&self, state: &AgentChannelState) -> ActorState {
        match self {
            _ if state.asleep => ActorState::Sleeping,
            Doing::Turn { thread, .. } => {
                state.turn(*thread).map_or(ActorState::Idle, TurnState::standing)
            }
            Doing::Command(_) => ActorState::CarryingOutCommand,
            Doing::Nothing if !self.waiting(state).is_empty() => ActorState::WaitingForUser,
            Doing::Nothing => ActorState::Idle,
        }
    }

    /// The threads of the turns that wait (issue 602), its state in its channel `state`: every
    /// answering turn under way but the one it works on - one that waits for a person, and one
    /// that goes on by itself and is not taken up yet.
    pub(super) fn waiting(&self, state: &AgentChannelState) -> BTreeSet<ThreadId> {
        let is_answer = |turn: &TurnState| turn.course().is_some();
        let waits = |(thread, part): (&ThreadId, &AgentThreadState)| {
            let waits = Some(*thread) != self.thread() && part.turn.as_ref().is_some_and(is_answer);
            waits.then_some(*thread)
        };
        state.threads.iter().filter_map(waits).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::body::AgentBody;
    use super::*;
    use caelumora_domain::actor::{ActorEvent, RequestReason};
    use caelumora_domain::work::TurnId;

    /// Issue 667: the turn an agent works on is prepared, then steps, and stands between its
    /// steps; what preparing it held back comes out once, as the preparing ends.
    #[test]
    fn the_turn_it_works_on_hands_back_what_its_preparing_held_back_once() {
        let thread = ThreadId::default();
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        assert!(
            Doing::Command(Box::new(request.clone())).stepping(),
            "a command from its beginning"
        );
        assert!(!Doing::Nothing.stepping(), "nothing worked on, no step");
        let body = AgentBody::detached();
        let mut telling = Telling::default();
        telling.tell(&body.own(thread), ActorEvent::ResponseStarted { turn_id: TurnId::new() });
        let preparing = Preparing { request, telling };
        let mut doing = Doing::Turn { thread, at: TurnAt::Preparing(Box::new(preparing)) };
        assert!(doing.preparing() && doing.steps_in(thread), "preparing is a step");
        doing.start_step();
        assert!(doing.preparing(), "the step it starts");
        let held_back = doing.end_step().map(|preparing| preparing.telling.events().count());
        assert_eq!(held_back, Some(1), "what it held back");
        assert!(!doing.stepping() && !doing.preparing(), "between its steps");
        assert!(doing.end_step().is_none(), "once");
        doing.start_step();
        assert!(doing.steps_in(thread) && !doing.steps_in(ThreadId::new()), "in its thread alone");
        assert!(doing.end_step().is_none(), "nothing held back");
    }
}
