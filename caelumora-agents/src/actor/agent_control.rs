//! What controls an agent's actor from outside its task (issue 667) - an agent run here's and an
//! external agent's alike: the signals the synchronous methods of its actor leave for it
//! (`Signal`), how far its run has come as they ask (`Life`), and what its machine publishes of it
//! for them to answer from (`Published`) - the signals and what is published kept together in its
//! `AgentControl`.

use super::doing::Doing;
use crate::agent_channel::AgentChannel;
use caelumora_domain::actor::ActorState;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::turn::Ending;
use caelumora_domain::turn::TurnState;
use caelumora_domain::work::TurnId;
use std::collections::BTreeMap;
use std::mem;
use std::sync::{Mutex, MutexGuard};
use tokio::sync::Notify;

/// What an agent's actor is asked past its channel's events, from other tasks, at once (issue
/// 152): what its machine - an `AgentMachine` or an `ExternalMachine` - decides on its state as it
/// takes it (`Machine::on_signal`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Signal {
    /// End the turns under way in a thread, or in every thread (issue 602).
    Cancel(Option<ThreadId>),
    /// Give the turn up, its answer asked for again (issue 235).
    Retry(TurnId),
    /// Interrupt one call of the turn under way alone, for `by` (issue 276).
    InterruptCall { turn: TurnId, call: String, by: String },
    /// The channel stops: end the run, every turn kept where it stands (issue 377).
    Stop,
    /// The actor left the channel: give every turn up and end the run.
    End,
    /// End a sleep.
    Wakeup,
}

/// How far an agent's run has come: it runs, or it is to end as a signal asked (issue 377).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Life {
    /// It runs.
    Running,
    /// Its channel stops: it ends, every turn kept where it stands, to be resumed.
    Stopping,
    /// It left its channel: it gives every turn up and ends.
    Leaving,
}

/// A turn under way as an agent publishes it: which it is, whether its end is decided, and the
/// calls of its tool step a user may interrupt alone.
#[derive(Debug, Clone, PartialEq)]
struct PublishedTurn {
    turn: TurnId,
    ending: Option<Ending>,
    calls: Vec<String>,
}

/// What an agent publishes of itself after every move, derived whole from its state: what the
/// synchronous methods of its actor answer from - never a fact of its own.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Published {
    /// Where it stands as a whole: what `Turns::state` tells.
    standing: ActorState,
    /// The thread of the turn it works on now (issue 595).
    answering_in: Option<ThreadId>,
    /// Its turns under way, by thread: the one it works on, and those that wait (`Doing::waiting`,
    /// issue 602).
    turns: BTreeMap<ThreadId, PublishedTurn>,
}

impl Published {
    /// What an agent run here publishes that works on `doing`, its state in its channel
    /// `agent_channel`: where it stands (`Doing::standing`), where it answers, and its turns under
    /// way - the one it works on, then those that wait (`Doing::waiting`) -, each as its state
    /// holds it.
    pub(crate) fn of(doing: &Doing, agent_channel: &AgentChannel) -> Self {
        let standing = doing.standing(agent_channel);
        let turns = doing
            .thread()
            .into_iter()
            .chain(doing.waiting_threads(agent_channel))
            .filter_map(|thread| {
                let turn = agent_channel.state().turn(thread)?;
                // A call that ended, its end held back (`Doing::ended_calls`), is none to
                // interrupt.
                let ended: Vec<String> = match doing.thread() == Some(thread) {
                    true => doing.ended_calls().filter_map(|at| call_id(turn, at)).collect(),
                    false => Vec::new(),
                };
                let mut calls = calls_to_interrupt(turn);
                calls.retain(|call| !ended.contains(call));
                let published =
                    PublishedTurn { turn: turn.work.turn_id, ending: turn.ending, calls };
                Some((thread, published))
            })
            .collect();
        let answering_in = doing.thread().filter(|_| standing.answers());
        Self { standing, answering_in, turns }
    }

    /// What an agent publishes that stands at `standing`, answers in `answering_in`, and has the
    /// turns `turns` under way - each in its thread, with its ending if decided -, none with calls
    /// a user may interrupt alone: an external agent's (issue 667).
    pub(crate) fn new(
        standing: ActorState,
        answering_in: Option<ThreadId>,
        turns: impl IntoIterator<Item = (ThreadId, TurnId, Option<Ending>)>,
    ) -> Self {
        let turns = turns
            .into_iter()
            .map(|(thread, turn, ending)| {
                (thread, PublishedTurn { turn, ending, calls: Vec::new() })
            })
            .collect();
        Self { standing, answering_in, turns }
    }
}

/// The calls of the tool step of `turn` a user may interrupt alone (`ToolStep::interruptible`,
/// issue 276).
fn calls_to_interrupt(turn: &TurnState) -> Vec<String> {
    let Some(step) = turn.tool_step() else { return Vec::new() };
    step.interruptible().filter_map(|(_, call)| call.tool_call.id.clone()).collect()
}

/// The id of the call at `at` of the tool step of `turn`, if it has one.
fn call_id(turn: &TurnState, at: usize) -> Option<String> {
    turn.tool_step()?.calls().get(at)?.tool_call.id.clone()
}

/// What the methods of an agent's actor left that its machine has not answered yet: the signals
/// not taken, and the calls interrupted alone that may still be.
#[derive(Debug, Default)]
struct Left {
    signals: Vec<Signal>,
    interrupted: Vec<(TurnId, String)>,
}

/// Where an agent's machine publishes what it is, and where the synchronous methods of its actor
/// read it and leave their signals (issue 667): a small lock over both, never held across an
/// `await`, so that every method returns at once. What they answer is true of the agent as it
/// stood after its last move, with what they left that it has not answered yet.
#[derive(Debug)]
pub(crate) struct AgentControl {
    board: Mutex<(Published, Left)>,
    signalled: Notify,
}

impl AgentControl {
    /// The control of an agent that publishes `published` as it starts.
    pub(crate) fn new(published: Published) -> Self {
        Self { board: Mutex::new((published, Left::default())), signalled: Notify::new() }
    }

    /// Publishes `published`, the machine's, after a move - before what it stores and tells. A call
    /// interrupted alone is answered once it is no longer among those that may be.
    pub(crate) fn publish(&self, published: Published) {
        let mut board = self.lock();
        let open = |(turn, call): &(TurnId, String)| {
            published.turns.values().any(|of| of.turn == *turn && of.calls.contains(call))
        };
        board.1.interrupted.retain(open);
        board.0 = published;
    }

    /// Leaves `signal` for the machine, after those left before, and answers whether it reaches
    /// something - from what is published and the signals not taken yet: a cancel a turn under way
    /// whose end is not decided, a retry a turn under way whose answer is not done (issue 235), an
    /// interrupt a call of a turn under way that runs or is still to run and was not interrupted
    /// already (issue 276), a wakeup a sleep. A stop and leaving always do. What reaches nothing is
    /// not left.
    pub(crate) fn signal(&self, signal: Signal) -> bool {
        let mut board = self.lock();
        let (published, left) = &*board;
        let reaches = match &signal {
            Signal::Cancel(thread) => published.turns.iter().any(|(of, turn)| {
                thread.is_none_or(|thread| thread == *of) && turn.ending.is_none()
            }),
            Signal::Retry(turn) => published
                .turns
                .values()
                .any(|of| of.turn == *turn && !matches!(of.ending, Some(Ending::Done { .. }))),
            Signal::InterruptCall { turn, call, .. } => {
                let open = published
                    .turns
                    .values()
                    .any(|of| of.turn == *turn && of.ending.is_none() && of.calls.contains(call));
                open && !left.interrupted.iter().any(|(t, c)| t == turn && c == call)
            }
            Signal::Wakeup => {
                published.standing == ActorState::Sleeping && !left.signals.contains(&signal)
            }
            Signal::Stop | Signal::End => true,
        };
        if reaches {
            if let Signal::InterruptCall { turn, call, .. } = &signal {
                board.1.interrupted.push((*turn, call.clone()));
            }
            board.1.signals.push(signal);
            drop(board);
            self.signalled.notify_one();
        }
        reaches
    }

    /// Takes the signals left, in the order left.
    pub(crate) fn take(&self) -> Vec<Signal> {
        mem::take(&mut self.lock().1.signals)
    }

    /// Returns once a signal is left - at once if one was since it was last waited for.
    pub(crate) async fn signalled(&self) {
        self.signalled.notified().await;
    }

    /// Where the agent stands as a whole: as published, awake once a wakeup is left (the channel
    /// wakes a sleeping agent itself, for its moderator to ask it right after, issue 243).
    pub(crate) fn standing(&self) -> ActorState {
        let board = self.lock();
        let (published, left) = &*board;
        match published.standing {
            ActorState::Sleeping if left.signals.contains(&Signal::Wakeup) => ActorState::Idle,
            standing => standing,
        }
    }

    /// Its turn under way in `thread` that can still be ended (issues 235, 602): the one that runs
    /// there, or one that waits there for a person, its end not decided.
    pub(crate) fn turn_under_way(&self, thread: ThreadId) -> Option<TurnId> {
        let board = self.lock();
        let turn = board.0.turns.get(&thread).filter(|turn| turn.ending.is_none());
        turn.map(|turn| turn.turn)
    }

    /// The thread of the turn it works on now (issue 595).
    pub(crate) fn answering_in(&self) -> Option<ThreadId> {
        self.lock().0.answering_in
    }

    fn lock(&self) -> MutexGuard<'_, (Published, Left)> {
        self.board.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::course::Landing;

    /// What an agent publishes with `turn` under way in `thread`, its end `ending`, the calls `a`
    /// and `b` of its step open, standing at `standing`.
    fn publishing(
        thread: ThreadId,
        turn: TurnId,
        ending: Option<Ending>,
        standing: ActorState,
    ) -> Published {
        let calls = vec!["a".to_string(), "b".to_string()];
        let turns = BTreeMap::from([(thread, PublishedTurn { turn, ending, calls })]);
        Published { standing, answering_in: Some(thread), turns }
    }

    /// What an agent publishes that stands at `standing`, no turn under way.
    fn standing(standing: ActorState) -> Published {
        Published { standing, answering_in: None, turns: BTreeMap::new() }
    }

    #[test]
    fn a_signal_is_left_where_it_reaches_something_and_taken_in_order() {
        let (thread, turn) = (ThreadId::default(), TurnId::new());
        let control = AgentControl::new(publishing(thread, turn, None, ActorState::Planning));
        assert!(!control.signal(Signal::Cancel(Some(ThreadId::new()))), "no turn there");
        assert!(!control.signal(Signal::Retry(TurnId::new())), "another turn");
        assert!(control.signal(Signal::Cancel(None)), "the turn under way");
        assert!(control.signal(Signal::Retry(turn)), "it is under way all the same (issue 235)");
        let interrupt = |call: &str| Signal::InterruptCall {
            turn,
            call: call.to_string(),
            by: "alice".to_string(),
        };
        assert!(control.signal(interrupt("b")), "a call still to run");
        assert!(!control.signal(interrupt("b")), "once");
        assert!(!control.signal(interrupt("c")), "no such call");
        assert!(control.signal(Signal::Stop), "a stop always");
        assert_eq!(
            control.take(),
            [Signal::Cancel(None), Signal::Retry(turn), interrupt("b"), Signal::Stop],
            "in the order left, what reached nothing left out"
        );
        assert!(control.take().is_empty(), "taken once");
        assert!(!control.signal(interrupt("b")), "interrupted already, while it may still be");
        control.publish(publishing(thread, turn, None, ActorState::Planning));
        assert!(!control.signal(interrupt("b")), "and published so");
        let mut ended = publishing(thread, turn, None, ActorState::Planning);
        ended.turns.values_mut().for_each(|of| of.calls.retain(|call| call != "b"));
        control.publish(ended);
        assert!(!control.signal(interrupt("b")), "once ended, it is no longer to interrupt");
    }

    #[test]
    fn its_answers_follow_what_it_published() {
        let (thread, turn) = (ThreadId::default(), TurnId::new());
        let done = Some(Ending::Done { then: Landing::Awake });
        let control = AgentControl::new(publishing(thread, turn, done, ActorState::Planning));
        assert!(!control.signal(Signal::Cancel(None)), "its end is decided: nothing to cancel");
        assert!(!control.signal(Signal::Retry(turn)), "its answer is done");
        assert_eq!(control.turn_under_way(thread), None, "it can no longer be ended");

        control.publish(publishing(thread, turn, Some(Ending::Cancelled), ActorState::Planning));
        assert!(control.signal(Signal::Retry(turn)), "a cancel decided first: still under way");
        control.publish(standing(ActorState::Idle));
        assert_eq!(control.answering_in(), None, "as published now");
    }

    #[test]
    fn a_wakeup_left_wakes_the_agent_at_once() {
        let control = AgentControl::new(standing(ActorState::Sleeping));
        control.signal(Signal::Wakeup);
        assert_eq!(
            control.standing(),
            ActorState::Idle,
            "for its moderator right after (issue 243)"
        );
        assert!(!control.signal(Signal::Wakeup), "woken already");
        let awake = AgentControl::new(standing(ActorState::Planning));
        assert!(!awake.signal(Signal::Wakeup), "only a sleeping agent is woken");
        assert_eq!(awake.standing(), ActorState::Planning);
    }
}
