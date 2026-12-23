//! The shell of an agent's machine: it carries out what each move leaves to do, runs the effects
//! the machine starts and takes in what reaches the agent, its control's signals first.
//!
//! The machine decides and awaits nothing (`Machine`); its actor runs its effects (`Effects`).
//! Several effects run at once, each bringing back what it brings, and each is broken off as the
//! machine asks (`Interruption`). The shell carries out every move in one order: commit what a turn
//! staged, store, tell, drop what was answered. So what is told follows what is stored, whatever
//! machine it drives. What a move gathers until it is handed over (`Moving`, `Storing`) every
//! machine keeps alike, and finds here.

use super::agent_control::{AgentControl, Signal};
use super::body::AgentBody;
use super::intake::TakenIn;
use super::waiting::Waiting;
use crate::agent_channel::AgentChannel;
use crate::staged::StagedCommit;
use crate::telling::Telling;
use anyhow::{Error, Result};
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorEvent, ActorId, Envelope, Picked};
use caelumora_domain::channel::ThreadId;
use futures::future;
use futures::stream::{BoxStream, SelectAll};
use futures::StreamExt;
use std::mem;
use tokio::sync::oneshot;
use tokio::time::{self, Instant};
use tracing::{warn, Instrument, Span};

/// What a move leaves its shell to do: its effects on the world, which the shell carries out in
/// the order of the fields - commit, store, tell, drop what was answered (issues 65, 85, 405) -,
/// the effects it starts and breaks off, named by `I`, and what comes next. A move that does
/// nothing yet carries what it did over to the next (`Moved::default`).
pub(super) struct Moved<I, E> {
    /// What the turns the move ended staged, for the kernel to commit (issue 518).
    pub(super) committed: Vec<StagedCommit>,
    /// Whether the move changed what is stored.
    pub(super) store: bool,
    /// What the move did, to tell the channel once it is stored.
    pub(super) told: Telling,
    /// The thread and the initiator of the turn the move ended: a request to respond of the
    /// initiator, the very next event in the thread, the turn answered too (issue 567), and it is
    /// dropped and the state stored.
    pub(super) drop_answered: Option<(ThreadId, ActorId)>,
    /// The effects it starts, each with what names it.
    pub(super) start: Vec<(I, E)>,
    /// The effects that run that are to be broken off, and how - the first word for each counts.
    pub(super) abort: Vec<(I, Interruption)>,
    /// What comes after the move.
    pub(super) next: Next,
}

impl<I, E> Default for Moved<I, E> {
    fn default() -> Self {
        Self {
            committed: Vec::new(),
            store: false,
            told: Telling::default(),
            drop_answered: None,
            start: Vec::new(),
            abort: Vec::new(),
            next: Next::default(),
        }
    }
}

/// What a move of an agent's machine gathers while it is under way (issue 667): what it tells,
/// commits, starts and breaks off, what its turn answered, and whether what is stored changed
/// since it last was - handed to the shell once the move is done (`moved`).
pub(super) struct Moving<I, E> {
    /// What the move tells.
    pub(super) telling: Telling,
    /// What the turns the move ended staged, for the kernel to commit.
    committed: Vec<StagedCommit>,
    /// The effects the move starts, each with what names it.
    start: Vec<(I, E)>,
    /// The effects that run that the move breaks off, and how.
    abort: Vec<(I, Interruption)>,
    /// The thread and the initiator of the request the move's turn answered too (issue 567).
    answered_by: Option<(ThreadId, ActorId)>,
    /// Whether what is stored changed since it last was - a move held back keeps it for a later
    /// one.
    changed: bool,
}

/// Whether a move stores what changed: now, or held back while a turn is prepared, whose end
/// stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Storing {
    /// What changed is stored with this move.
    Now,
    /// What changed waits for a later move.
    HeldBack,
}

impl<I, E> Default for Moving<I, E> {
    fn default() -> Self {
        Self {
            telling: Telling::default(),
            committed: Vec::new(),
            start: Vec::new(),
            abort: Vec::new(),
            answered_by: None,
            changed: false,
        }
    }
}

impl<I, E> Moving<I, E> {
    /// What is stored changed: stored with this move, or a later one if this is held back.
    pub(super) fn change(&mut self) {
        self.changed = true;
    }

    /// The move committed `staged`, what the turns it ended staged (issue 518).
    pub(super) fn commit(&mut self, staged: impl IntoIterator<Item = StagedCommit>) {
        self.committed.extend(staged);
    }

    /// The move starts the effect `effect`, named `id`.
    pub(super) fn start(&mut self, id: I, effect: E) {
        self.start.push((id, effect));
    }

    /// The move breaks off the effect named `id`, as `why` says.
    pub(super) fn abort(&mut self, id: I, why: Interruption) {
        self.abort.push((id, why));
    }

    /// The move's turn answered the request of `initiator` in `thread` too (issue 567).
    pub(super) fn answered(&mut self, thread: ThreadId, initiator: ActorId) {
        self.answered_by = Some((thread, initiator));
    }

    /// Hands the move over to the shell with `next`, storing what changed unless `storing` holds
    /// it back.
    pub(super) fn moved(&mut self, next: Next, storing: Storing) -> Moved<I, E> {
        let store = storing == Storing::Now && mem::take(&mut self.changed);
        Moved {
            committed: mem::take(&mut self.committed),
            store,
            told: mem::take(&mut self.telling),
            drop_answered: self.answered_by.take(),
            start: mem::take(&mut self.start),
            abort: mem::take(&mut self.abort),
            next,
        }
    }
}

/// What a move of the machine `M` leaves to do.
pub(super) type MovedOf<M> = Moved<<M as Machine>::EffectId, <M as Machine>::Effect>;

/// What comes after a move: exactly one.
#[derive(Default)]
pub(super) enum Next {
    /// The next move from where the agent stands (`Machine::advance`).
    #[default]
    Advance,
    /// Wait for what an effect that runs brings (`Machine::brought`), and for nothing else but the
    /// signals.
    Await,
    /// Take in what was said in the thread of the turn while it worked (`Input::HeardDuringTurn`).
    Hear(ThreadId),
    /// Wait for what reaches the agent (`Machine::take`), for what an effect that runs brings
    /// (`Machine::brought`), and until `until`, if given (`Input::Due`).
    Wait { until: Option<Instant> },
    /// Take in what the inbox holds already between turns, without waiting: the rest of a batch a
    /// command ended (`Input::TakenIn`, empty if nothing waits).
    TakeIn,
    /// The run has ended.
    Exit,
}

/// What the shell takes in for its machine.
pub(super) enum Input {
    /// What `take_in` took in between turns (`TakenIn`): what settles a turn that waits, taken
    /// alone, or a batch.
    TakenIn(Box<TakenIn>),
    /// Whether what was said in the turn's thread while it worked was taken in, before its next
    /// model call (issue 431).
    HeardDuringTurn(bool),
    /// The agent's input is closed: the run ends.
    Closed,
    /// The time it waited until has come (`Next::Wait`).
    Due,
}

/// A machine of an agent's actor, whose moves await nothing (issue 667): what its shell drives.
pub(super) trait Machine {
    /// What names an effect it runs, to break it off and to take what it brings: at most one
    /// running effect at a time - one started again under its name before it ended would leave
    /// the older to be broken off in its place.
    type EffectId: Clone + PartialEq + Send;
    /// An effect it starts: what takes long or reaches out - a step, or what a remote side sends.
    type Effect;
    /// What an effect brings back: its end, or one of its events.
    type Brought: Send;

    /// One move from where it stands.
    fn advance(&mut self) -> MovedOf<Self>;

    /// Takes `input`, taken in by the shell.
    fn take(&mut self, input: Input) -> MovedOf<Self>;

    /// Takes what the effect `effect` brought.
    fn brought(&mut self, effect: Self::EffectId, brought: Self::Brought) -> MovedOf<Self>;

    /// Takes `signal`, decided on its state as it is.
    fn on_signal(&mut self, signal: Signal) -> MovedOf<Self>;

    /// What could not be told costs the work under way: the move that gives it up - `error` back
    /// if there is none, for the shell to log.
    fn untold(&mut self, error: Error) -> Result<MovedOf<Self>, Error>;

    /// The turns that wait, between turns, each with the tool step it waits at (issues 602, 690):
    /// what happens in their threads waits too, but what settles them.
    fn waiting(&self) -> Waiting;

    /// Its state, for the shell to take in into and to store.
    fn agent_channel(&mut self) -> &mut AgentChannel;

    /// The span its next move runs in.
    fn span(&self) -> Span;
}

/// Why an effect that runs is broken off, which decides what its machine tells of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Interruption {
    /// The turn it works for was cancelled or given up.
    TurnEnded,
    /// Its channel stopped: the turn it works for is kept, to be resumed.
    Stopped,
    /// A user, called so, interrupted this effect alone: the turn it works for goes on.
    ByUser(String),
}

/// How an effect is broken off, once its shell tells it (`Moved::abort`).
pub(super) struct Aborted(oneshot::Receiver<Interruption>);

impl Aborted {
    /// How it is broken off, once it is; never while it is not.
    pub(super) async fn broken_off(self) -> Interruption {
        match self.0.await {
            Ok(why) => why,
            Err(_) => future::pending().await,
        }
    }
}

/// What runs the effects of a machine `M`: its actor, with its components.
pub(super) trait Effects<M: Machine> {
    /// Runs `effect`, broken off as `aborted` tells, showing on `output` what it shows: what it
    /// brings, as it brings it - a step its end alone. It keeps `aborted` until it has brought its
    /// last, and no longer: the shell counts an effect that dropped it as ended.
    fn run<'a>(
        &'a self,
        effect: M::Effect,
        aborted: Aborted,
        output: &'a dyn EventSender,
    ) -> BoxStream<'a, M::Brought>;
}

/// What moves start and break off, for the shell to launch (`Shell::launch`).
struct Launch<I, E> {
    /// The effects they start, each with what names it.
    start: Vec<(I, E)>,
    /// The effects that run that they break off, and how.
    abort: Vec<(I, Interruption)>,
}

impl<I, E> Launch<I, E> {
    /// What `other` starts and breaks off, after this.
    fn and(mut self, other: Self) -> Self {
        self.start.extend(other.start);
        self.abort.extend(other.abort);
        self
    }
}

/// The effects that run, each with what names it: what they bring, in the order it comes, and how
/// each is broken off.
struct Running<'a, I, B> {
    /// What they bring, each with what names it.
    brought: SelectAll<BoxStream<'a, (I, B)>>,
    /// How each is broken off, until it is: its word goes nowhere once it ended, which drops what
    /// it listens on.
    aborts: Vec<(I, oneshot::Sender<Interruption>)>,
}

impl<'a, I: Clone + PartialEq + Send + 'a, B: Send + 'a> Running<'a, I, B> {
    /// Starts `effect`, named `id`, as `run` runs it.
    fn start<E>(&mut self, id: I, effect: E, run: impl FnOnce(E, Aborted) -> BoxStream<'a, B>) {
        let (abort, aborted) = oneshot::channel();
        let named = id.clone();
        let brought = run(effect, Aborted(aborted)).map(move |brought| (named.clone(), brought));
        self.brought.push(brought.boxed());
        self.aborts.retain(|(_, abort)| !abort.is_closed());
        self.aborts.push((id, abort));
    }

    /// Breaks off the effect named `id`, if it runs and was not broken off before - not one of
    /// that name that ended.
    fn abort(&mut self, id: &I, why: Interruption) {
        self.aborts.retain(|(_, abort)| !abort.is_closed());
        if let Some(at) = self.aborts.iter().position(|(of, _)| of == id) {
            let (_, abort) = self.aborts.remove(at);
            // Ended meanwhile, it needs it no more.
            let _ = abort.send(why);
        }
    }

    /// What the next of them brings, with what names it; `None` if none runs.
    async fn next(&mut self) -> Option<(I, B)> {
        self.brought.next().await
    }
}

/// The shell of one run: what it serves its machine with.
struct Shell<'a, M: Machine, X> {
    effects: &'a X,
    body: &'a AgentBody,
    control: &'a AgentControl,
    rx: Box<dyn EventReceiver>,
    output: &'a dyn EventSender,
    running: Running<'a, M::EffectId, M::Brought>,
}

/// Drives `machine` from its first move `first` (issue 667): carries out what each move leaves to
/// do (`Moved`), always in one order - commit what a turn staged, store, tell, drop what was
/// answered -, starts and breaks off the effects it names, as `effects` runs them, then what comes
/// next (`Next`): the next move, waiting for what an effect brings, taking in what was said while
/// a turn worked or what the inbox holds already, or waiting for what reaches the agent on `rx`,
/// for what an effect brings, and until a time named (`Input::Due`).
/// The signals its `control` holds come first, before what comes next and before what it takes in,
/// also while effects run, which a signal may break off: `cancel`, `stop` and `end` go past the
/// events. What could not be told costs the work under way (`Machine::untold`); else, and as it
/// starts, it is logged only.
pub(super) async fn run<'a, M, X>(
    mut machine: M,
    first: MovedOf<M>,
    effects: &'a X,
    body: &'a AgentBody,
    control: &'a AgentControl,
    rx: Box<dyn EventReceiver>,
    output: &'a dyn EventSender,
) where
    M: Machine,
    M::EffectId: 'a,
    M::Brought: 'a,
    X: Effects<M>,
{
    let running = Running { brought: SelectAll::new(), aborts: Vec::new() };
    let mut shell = Shell { effects, body, control, rx, output, running };
    let mut moved = first;
    // What it asks again for as it starts - for its turns that wait too - is no step of the work
    // under way: not sent, it is logged.
    let mut told_by_work = false;
    loop {
        let span = machine.span();
        let Moved { committed, store, told, drop_answered, start, abort, next } = moved;
        let told = shell.carry_out(&mut machine, committed, store, told, drop_answered, &span);
        let told = told.await;
        if matches!(next, Next::Exit) {
            shell.log_untold(told, &span);
            break;
        }
        // What the signals ask comes first: the machine goes on from where they leave it, and an
        // effect about to start that one breaks off starts broken off.
        let signals = control.take();
        let taken = !signals.is_empty();
        let (signalled, signals_told) = shell.carry_out_signals(&mut machine, signals, &span).await;
        let launch = Launch { start, abort }.and(signalled);
        let next = if taken && !matches!(next, Next::Await) { Next::Advance } else { next };
        // What could not be told costs the work under way, whose effects do not start then.
        let costs = mem::replace(&mut told_by_work, true);
        match told.and(signals_told) {
            Err(e) if costs => match span.in_scope(|| machine.untold(e)) {
                Ok(failed) => {
                    shell.launch(Launch { start: Vec::new(), ..launch });
                    moved = failed;
                    continue;
                }
                Err(e) => shell.log_untold(Err(e), &span),
            },
            told => shell.log_untold(told, &span),
        }
        shell.launch(launch);
        moved = match next {
            Next::Exit => break,
            Next::Advance => span.in_scope(|| machine.advance()),
            Next::Await => shell.await_effect(&mut machine, &span).await,
            Next::Hear(thread) => {
                let agent_channel = machine.agent_channel();
                let heard =
                    body.intake.take_in_during_turn(agent_channel, thread, &mut shell.rx).await;
                span.in_scope(|| machine.take(Input::HeardDuringTurn(heard)))
            }
            Next::TakeIn => {
                let input = shell.take_in_queued(&mut machine).await;
                span.in_scope(|| machine.take(input))
            }
            Next::Wait { until } => shell.wait(&mut machine, until, &span).await,
        };
    }
}

impl<'a, M, X> Shell<'a, M, X>
where
    M: Machine,
    M::EffectId: 'a,
    M::Brought: 'a,
    X: Effects<M>,
{
    /// Carries out what a move leaves to do on the world, in its order - commit what a turn
    /// staged, store, tell, drop what the turn it ended answered. Fails as telling fails, after
    /// what it carried out.
    async fn carry_out(
        &mut self,
        machine: &mut M,
        committed: Vec<StagedCommit>,
        store: bool,
        mut told: Telling,
        drop_answered: Option<(ThreadId, ActorId)>,
        span: &Span,
    ) -> Result<()> {
        for staged in committed {
            staged.commit().instrument(span.clone()).await;
        }
        if store {
            self.body.store(machine.agent_channel()).await;
        }
        let sent = told.send(self.output).await;
        if let Some((thread, initiator)) = drop_answered {
            self.body
                .intake
                .drop_answered(machine.agent_channel(), thread, initiator, &mut self.rx)
                .await;
            self.body.store(machine.agent_channel()).await;
        }
        sent
    }

    /// Carries out `signals`, taken from its control (`AgentControl::take`), in order, each decided
    /// by the machine (`Machine::on_signal`) - and returns the effects they start and break off,
    /// and how telling failed, if it did.
    async fn carry_out_signals(
        &mut self,
        machine: &mut M,
        signals: Vec<Signal>,
        span: &Span,
    ) -> (Launch<M::EffectId, M::Effect>, Result<()>) {
        let mut launch = Launch { start: Vec::new(), abort: Vec::new() };
        let mut told = Ok(());
        for signal in signals {
            let moved = span.in_scope(|| machine.on_signal(signal));
            let Moved { committed, store, told: telling, drop_answered, start, abort, .. } = moved;
            launch = launch.and(Launch { start, abort });
            let carried_out =
                self.carry_out(machine, committed, store, telling, drop_answered, span).await;
            told = told.and(carried_out);
        }
        (launch, told)
    }

    /// Starts the effects `launch` starts, then breaks off those it breaks off.
    fn launch(&mut self, launch: Launch<M::EffectId, M::Effect>) {
        let (effects, output) = (self.effects, self.output);
        for (id, effect) in launch.start {
            self.running.start(id, effect, |effect, aborted| effects.run(effect, aborted, output));
        }
        for (id, why) in launch.abort {
            self.running.abort(&id, why);
        }
    }

    /// Waits for what an effect that runs brings, and takes the signals left meanwhile: what they
    /// ask is carried out at once, and what they break off is told so. With no effect running,
    /// the machine moves on from where it stands.
    async fn await_effect(&mut self, machine: &mut M, span: &Span) -> MovedOf<M> {
        loop {
            tokio::select! {
                biased;
                () = self.control.signalled() => {
                    let signals = self.control.take();
                    let (launch, told) = self.carry_out_signals(machine, signals, span).await;
                    self.log_untold(told, span);
                    self.launch(launch);
                }
                // In the span of the move that awaits it, as what it logs.
                brought = self.running.next().instrument(span.clone()) => {
                    return match brought {
                        Some((id, brought)) => span.in_scope(|| machine.brought(id, brought)),
                        None => Moved::default(),
                    };
                }
            }
        }
    }

    /// Waits, between turns, for what reaches the agent, and takes it in with everything queued
    /// behind it (`take_in`) - what waits for a turn that waits it does not take (issue 602) -, for
    /// what an effect that runs brings, and until `until`, if given. The signals left meanwhile
    /// are taken first: the channel wakes a sleeping agent before it delivers the message that
    /// asks it. Woken by a signal left in its control instead (`AgentControl::signalled`), it
    /// moves on, and the signal is taken as the next move begins.
    async fn wait(&mut self, machine: &mut M, until: Option<Instant>, span: &Span) -> MovedOf<M> {
        let waiting = machine.waiting();
        let body = self.body;
        let takes = |envelope: &Envelope| body.intake.waited_for(envelope, &waiting);
        let due = async {
            match until {
                Some(until) => time::sleep_until(until).await,
                None => future::pending().await,
            }
        };
        let received = tokio::select! {
            biased;
            () = self.control.signalled() => return Moved::default(),
            received = self.rx.recv_picked(&takes) => received,
            // In the span of the move that waits, as what it logs.
            Some((id, brought)) = self.running.next().instrument(span.clone()) => {
                return span.in_scope(|| machine.brought(id, brought));
            }
            () = due => return span.in_scope(|| machine.take(Input::Due)),
        };
        let signals = self.control.take();
        let (launch, told) = self.carry_out_signals(machine, signals, span).await;
        self.log_untold(told, span);
        self.launch(launch);
        let input = match received {
            Some(Picked::Taken(received)) => self.take_in(machine, received).await,
            // What declines a waiting turn's questions settles it, and stays to be heard (issue
            // 690): peeked at, as the turn takes it.
            Some(Picked::Peeked(declining)) => {
                Input::TakenIn(Box::new(TakenIn::Settled(declining)))
            }
            None => Input::Closed,
        };
        span.in_scope(|| machine.take(input))
    }

    /// Takes in what the inbox holds already between turns, without waiting - the rest of a batch
    /// a command ended (issue 269) -, as `take_in` takes it in; nothing if nothing waits.
    async fn take_in_queued(&mut self, machine: &mut M) -> Input {
        match self.body.intake.next_between_turns(&mut self.rx, &machine.waiting()).await {
            Some(next) => self.take_in(machine, next).await,
            None => Input::TakenIn(Box::default()),
        }
    }

    /// Takes in `received` and everything queued behind it, up to a command, which is carried out
    /// where it came (`Intake::take_in`, issues 222, 269), the turns that wait in `machine`
    /// waiting. Who left while a turn waits for a person is noted as between turns - after the
    /// step's results, where it may stand (`AgentChannel::note_announced`) -, before they are
    /// taken off the questions.
    async fn take_in(&mut self, machine: &mut M, received: Envelope) -> Input {
        let waiting = machine.waiting();
        let agent_channel = machine.agent_channel();
        let taken = self.body.intake.take_in(agent_channel, received, &mut self.rx, &waiting).await;
        if let TakenIn::Settled(settling) = &taken {
            if matches!(settling.event, ActorEvent::ParticipantLeft { .. }) {
                self.body.intake.take_in_said(agent_channel, settling.clone()).await;
            }
            agent_channel.catch_up_to(self.rx.heard());
        }
        Input::TakenIn(Box::new(taken))
    }

    /// Logs that what was `told` could not be sent, where no work pays for it.
    fn log_untold(&self, told: Result<()>, span: &Span) {
        if let Err(e) = told {
            let id = self.body.id();
            span.in_scope(|| warn!("Agent {} cannot tell what it did: {:#}", id, e));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::agent_control::Published;
    use super::*;
    use async_trait::async_trait;
    use caelumora_api::actor::Answering;
    use caelumora_api::transport::{EventPick, TransportError, TransportResult};
    use caelumora_domain::actor::ActorState;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::history::Heard;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::work::TurnId;
    use futures::stream;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    /// A move of `Scripted`'s.
    type ScriptedMove = Moved<u8, u8>;

    /// A machine that notes in `noted` what its shell asks of it: it moves as `script` says, a move
    /// for each `advance`, works on something while `working`, and breaks off its effect `1` at a
    /// signal.
    struct Scripted<'n> {
        agent_channel: AgentChannel,
        script: VecDeque<ScriptedMove>,
        working: bool,
        noted: &'n RefCell<Vec<String>>,
    }

    impl Scripted<'_> {
        fn note(&self, what: String) {
            self.noted.borrow_mut().push(what);
        }
    }

    /// The move that ends the run.
    fn exit() -> ScriptedMove {
        Moved { next: Next::Exit, ..Moved::default() }
    }

    impl Machine for Scripted<'_> {
        type EffectId = u8;
        type Effect = u8;
        type Brought = Option<Interruption>;

        fn advance(&mut self) -> ScriptedMove {
            self.note("advance".to_string());
            self.script.pop_front().unwrap_or_else(exit)
        }

        fn take(&mut self, input: Input) -> ScriptedMove {
            let input = match input {
                Input::TakenIn(_) => "taken in",
                Input::HeardDuringTurn(_) => "heard",
                Input::Closed => "closed",
                Input::Due => "due",
            };
            self.note(format!("take {input}"));
            exit()
        }

        fn brought(&mut self, effect: u8, brought: Option<Interruption>) -> ScriptedMove {
            self.note(format!("{effect} brought {brought:?}"));
            exit()
        }

        fn on_signal(&mut self, signal: Signal) -> ScriptedMove {
            self.note(format!("{signal:?}"));
            Moved { abort: vec![(1, Interruption::Stopped)], ..Moved::default() }
        }

        fn untold(&mut self, error: Error) -> Result<ScriptedMove, Error> {
            self.note("untold".to_string());
            if self.working {
                Ok(exit())
            } else {
                Err(error)
            }
        }

        fn waiting(&self) -> Waiting {
            Waiting::default()
        }

        fn agent_channel(&mut self) -> &mut AgentChannel {
            &mut self.agent_channel
        }

        fn span(&self) -> Span {
            Span::none()
        }
    }

    /// Runs `Scripted`'s effects: `1` until it is broken off, any other ending at once.
    struct ScriptedEffects;

    impl<'n> Effects<Scripted<'n>> for ScriptedEffects {
        fn run<'a>(
            &'a self,
            effect: u8,
            aborted: Aborted,
            _: &'a dyn EventSender,
        ) -> BoxStream<'a, Option<Interruption>> {
            let broken_off = async move {
                match effect {
                    1 => Some(aborted.broken_off().await),
                    _ => None,
                }
            };
            stream::once(broken_off).boxed()
        }
    }

    /// A transport that refuses all.
    struct Refusing;

    #[async_trait]
    impl EventSender for Refusing {
        async fn send(&self, _: Envelope) -> TransportResult<()> {
            Err(TransportError::Closed)
        }
    }

    /// An input that is closed.
    struct Closed;

    #[async_trait]
    impl EventReceiver for Closed {
        async fn recv(&mut self) -> Option<Envelope> {
            None
        }
        async fn recv_picked(&mut self, _: &EventPick<'_>) -> Option<Picked> {
            None
        }
        async fn try_recv(&mut self) -> Option<Envelope> {
            None
        }
        async fn try_recv_if(&mut self, _: &EventPick<'_>) -> Option<Picked> {
            None
        }
        fn heard(&self) -> Heard {
            Heard::default()
        }
    }

    /// An input on which nothing comes.
    struct Silent;

    #[async_trait]
    impl EventReceiver for Silent {
        async fn recv(&mut self) -> Option<Envelope> {
            future::pending().await
        }
        async fn recv_picked(&mut self, _: &EventPick<'_>) -> Option<Picked> {
            future::pending().await
        }
        async fn try_recv(&mut self) -> Option<Envelope> {
            None
        }
        async fn try_recv_if(&mut self, _: &EventPick<'_>) -> Option<Picked> {
            None
        }
        fn heard(&self) -> Heard {
            Heard::default()
        }
    }

    /// A move that tells something, then moves on.
    fn telling() -> ScriptedMove {
        let agent = ActorId::Agent(AgentId::new());
        let (session, channel) = (SessionId::new(), ChannelId::new());
        let answering = Answering::own(session, channel, ThreadId::default(), agent, "agent");
        let mut told = Telling::default();
        told.tell(&answering, ActorEvent::ResponseStarted { turn_id: TurnId::new() });
        Moved { told, ..Moved::default() }
    }

    /// What `Scripted`, working if `working` and moving as `script` says, notes as its shell drives
    /// it from `first` with `control`, telling nothing that gets through, its input closed.
    async fn noted(
        working: bool,
        script: Vec<ScriptedMove>,
        first: ScriptedMove,
        control: &AgentControl,
    ) -> Vec<String> {
        noted_on(working, script, first, control, Box::new(Closed)).await
    }

    /// What `Scripted` notes as `noted` says, with `input`.
    async fn noted_on(
        working: bool,
        script: Vec<ScriptedMove>,
        first: ScriptedMove,
        control: &AgentControl,
        input: Box<dyn EventReceiver>,
    ) -> Vec<String> {
        let noted = RefCell::new(Vec::new());
        let agent_channel = AgentChannel::default();
        let script = script.into();
        let machine = Scripted { agent_channel, script, working, noted: &noted };
        let body = AgentBody::detached();
        run(machine, first, &ScriptedEffects, &body, control, input, &Refusing).await;
        noted.into_inner()
    }

    /// The control of an agent that does nothing.
    fn idle() -> AgentControl {
        AgentControl::new(Published::new(ActorState::Idle, None, Vec::new()))
    }

    /// Issue 667: what could not be told costs the work under way, which the machine gives up -
    /// but not as the run starts, and between turns it is logged only.
    #[tokio::test]
    async fn what_could_not_be_told_costs_the_work_under_way() {
        let control = idle();
        let working = noted(true, vec![telling()], telling(), &control).await;
        assert_eq!(working, ["advance", "untold"], "the first move's telling only logged");
        let idle = noted(false, vec![telling()], telling(), &control).await;
        assert_eq!(idle, ["advance", "untold", "advance"], "nothing to give up: logged, on");
    }

    /// Issue 667: the signals come first, before what a move leaves to come next - an effect the
    /// move starts that a signal breaks off starts broken off.
    #[tokio::test]
    async fn an_effect_a_signal_breaks_off_as_it_starts_starts_broken_off() {
        let control = idle();
        assert!(control.signal(Signal::Stop));
        let first = Moved { start: vec![(1, 1)], next: Next::Await, ..Moved::default() };
        let noted = noted(true, Vec::new(), first, &control).await;
        assert_eq!(noted, ["Stop", "1 brought Some(Stopped)"]);
    }

    /// What an effect of the tests brings: its number, and how it was broken off, if it was.
    type Ended = (u32, Option<Interruption>);

    /// Issue 667: an effect is broken off by its name, the first word for it counting - not
    /// another, nor one of that name that ended before.
    #[tokio::test]
    async fn an_effect_is_broken_off_by_its_name_alone_and_once() {
        let mut running: Running<'_, char, Ended> =
            Running { brought: SelectAll::new(), aborts: Vec::new() };
        let at_once = |n, _: Aborted| stream::once(async move { (n, None) }).boxed();
        let until_broken_off = |n, aborted: Aborted| {
            stream::once(async move { (n, Some(aborted.broken_off().await)) })
        };
        running.start('a', 1, at_once);
        assert_eq!(running.next().await, Some(('a', (1, None))), "ended at once");
        running.start('a', 2, |n, aborted| until_broken_off(n, aborted).boxed());
        running.start('b', 3, |n, aborted| until_broken_off(n, aborted).boxed());
        running.abort(&'a', Interruption::TurnEnded);
        let broken_off = Some(('a', (2, Some(Interruption::TurnEnded))));
        assert_eq!(running.next().await, broken_off, "the one of that name that runs");
        running.abort(&'b', Interruption::Stopped);
        running.abort(&'b', Interruption::TurnEnded);
        let stopped = Some(('b', (3, Some(Interruption::Stopped))));
        assert_eq!(running.next().await, stopped, "the first word counts");
        assert_eq!(running.next().await, None, "none runs");
    }

    /// Issue 667: waiting, the shell takes what an effect that runs brings, and the time waited
    /// until as it comes.
    #[tokio::test]
    async fn waiting_it_takes_what_an_effect_brings_and_the_time_it_waited_until() {
        let control = idle();
        let wait = |until| Next::Wait { until };
        let first = Moved { start: vec![(2, 2)], next: wait(None), ..Moved::default() };
        let noted = noted_on(true, Vec::new(), first, &control, Box::new(Silent)).await;
        assert_eq!(noted, ["2 brought None"], "what the effect brought");
        let first = Moved { next: wait(Some(Instant::now())), ..Moved::default() };
        let noted = noted_on(true, Vec::new(), first, &control, Box::new(Silent)).await;
        assert_eq!(noted, ["take due"], "the time it waited until");
    }

    /// Issue 667: a move held back keeps what changed for a later move; a move handed over takes
    /// what it gathered, once.
    #[test]
    fn a_move_held_back_keeps_what_changed_for_a_later_one() {
        let mut moving: Moving<u8, u8> = Moving::default();
        moving.change();
        moving.start(1, 1);
        moving.abort(2, Interruption::Stopped);
        moving.answered(ThreadId::default(), ActorId::None);
        let held = moving.moved(Next::Advance, Storing::HeldBack);
        assert!(!held.store, "held back");
        assert_eq!(held.start.len() + held.abort.len(), 2, "what it started and broke off");
        assert!(held.drop_answered.is_some(), "what its turn answered");
        let later = moving.moved(Next::Advance, Storing::Now);
        assert!(later.store, "stored with a later move");
        let taken = later.start.is_empty() && later.abort.is_empty();
        assert!(taken && later.drop_answered.is_none(), "taken once");
        assert!(!moving.moved(Next::Advance, Storing::Now).store, "stored once");
    }
}
