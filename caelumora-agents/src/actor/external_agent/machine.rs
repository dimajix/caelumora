//! What an external agent decides (issue 667): where it stands, and what comes next from there and
//! from what reaches it - a move at a time, none of which awaits anything, driven by the shell
//! every agent's machine has (`shell::run`).
//!
//! The machine works on the agent's state in its channel and on what it keeps of its run - the
//! answer under way (`Exchange`), the open tasks it follows (`OpenTasks`), the prompt parts its
//! remote agent was not given yet. What takes long or reaches out is an effect its actor runs:
//! gathering the prompt parts, sending to the remote agent and following what it sends, following
//! an open task again, cancelling one, carrying out a command - and what an effect brings comes
//! back a move each. Where the agent stands is derived from what it works on (`Doing::standing`),
//! never kept, and told as it changes.

use super::super::agent_control::{AgentControl, Life, Published, Signal};
use super::super::body::{AgentBody, Told};
use super::super::intake::{Batch, TakenIn, Taking, ToAnswer};
use super::super::shell::{self, Input, Machine, Moving, Next, Storing};
use super::exchange::{answered, record, Answer, Asked, Asking, Ending, Exchange, Step, Taken};
use super::open_tasks::OpenTasks;
use crate::command::AgentCommandOutput;
use crate::external::{ExternalAgentError, ExternalAgentResult, ExternalEvent, OutboundMessage};
use crate::tool::Interruption;
use anyhow::{Error, Result};
use caelumora_api::actor::Answering;
use caelumora_api::command::CommandResult;
use caelumora_api::logging::agent_span;
use caelumora_api::runtime::WorkRuntime;
use caelumora_domain::actor::{ActorEvent, ActorState, Envelope};
use caelumora_domain::agent::{AgentChannelState, RetryRefused};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, PromptPart};
use caelumora_domain::course::Ending as TurnEnding;
use caelumora_domain::external_agent::{ConversationId, TaskId};
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::work::{TurnId, Work};
use std::collections::{BTreeSet, HashSet};
use std::mem;
use std::sync::Arc;
use tokio::time::Instant;
use tracing::{debug, info, trace, warn, Span};

/// What a move of the external agent's machine leaves its shell to do.
pub(super) type Moved = shell::Moved<EffectId, Effect>;

/// What an external agent works on (issue 667).
enum Doing {
    /// Nothing: between requests, following its open tasks.
    Nothing,
    /// Answering a request: the exchange, how far it is, whether a cancel decided its end, and what
    /// could not be told while its message was being sent - it ends so, once the remote agent has
    /// the message.
    Answering { exchange: Box<Exchange>, at: Exchanging, cancelled: bool, failed: Option<Error> },
    /// The command a request asks for, carried out as a step from its beginning (issue 269).
    Command(Box<Envelope>),
}

/// How far an answer is.
enum Exchanging {
    /// The task asked back before its channel was lowered is cancelled first, before what is
    /// asked is gathered.
    CancellingAsked(Asking),
    /// The prompt parts of what is asked are gathered.
    Gathering(Asking),
    /// The message is sent, its prompt parts given once the remote agent has it.
    Sending(Vec<(String, PromptPart)>),
    /// The remote agent has it; what it sends comes in.
    Streaming,
    /// Its task, named, is cancelled at the remote agent before it is decided how the answer ends -
    /// the order the security suite holds.
    CancellingTask(TaskId),
}

/// What names an effect of the external agent: at most one running each (`Machine::EffectId`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EffectId {
    /// What the answer of the turn named asks of the remote agent: its prompt parts gathered, then
    /// sent and what comes back.
    Answer(TurnId),
    /// An open task followed again.
    Task(TaskId),
    /// An open task cancelled at the remote agent.
    Cancel(TaskId),
    /// A command carried out.
    Command,
}

/// An effect of the external agent, with what it reads, copied as it starts.
pub(super) enum Effect {
    /// Its context provider assembles the prompt parts for `work`, served as `work_runtime`, from
    /// `state`.
    Gather { state: Box<AgentChannelState>, work: Box<Work>, work_runtime: Arc<dyn WorkRuntime> },
    /// Sends `outbound` in the conversation `conversation`, in the name of `work_runtime`.
    Send {
        work_runtime: Arc<dyn WorkRuntime>,
        conversation: Option<ConversationId>,
        outbound: Box<OutboundMessage>,
    },
    /// Follows the open task `task` again, in the name of `work_runtime`.
    Follow { work_runtime: Arc<dyn WorkRuntime>, task: TaskId },
    /// Asks the remote agent, in the name of `work_runtime`, to cancel `task`.
    Cancel { work_runtime: Arc<dyn WorkRuntime>, task: TaskId },
    /// Carries out the command `request` asks for, on `state`.
    Command { request: Box<Envelope>, state: Box<AgentChannelState> },
}

/// What an effect of the external agent brings.
pub(super) enum Brought {
    /// The prompt parts and the knowledge they hold, or why they could not be assembled.
    Gathered(Result<(Vec<PromptPart>, Vec<KnowledgeRef>)>),
    /// Sent, or followed again: the remote agent has it.
    Reached,
    /// What the remote agent sends, one event at a time.
    Event(ExternalAgentResult<ExternalEvent>),
    /// What the remote agent sends ended.
    Ended,
    /// The call failed: nothing of it is sent.
    Failed(ExternalAgentError),
    /// The remote agent was asked to cancel the task.
    Cancelled,
    /// The command was carried out.
    CommandDone(CommandResult<AgentCommandOutput>),
    /// Broken off as its machine asked, its last.
    Interrupted,
}

/// The state machine of an external agent, over what it is in its channel (`AgentBody`), what its
/// remote agent declares to bring, and its state in its channel, publishing what it is to its
/// control.
pub(super) struct ExternalMachine<'a> {
    body: &'a AgentBody,
    /// How what the remote agent brings in itself is classified, if its component declares it.
    declared: Option<Classification>,
    /// Where it publishes what it is after every move, and the signals come from.
    control: &'a AgentControl,
    state: &'a mut AgentChannelState,
    /// The one thread it keeps to (issue 602).
    thread: ThreadId,
    /// How far its run has come.
    life: Life,
    /// What it works on.
    doing: Doing,
    /// What it decides of the open tasks it follows (issue 591).
    open: OpenTasks,
    /// The prompt parts the remote agent has not been given yet, by what tells them apart, in the
    /// order they came: a part that changed, until a send that reaches the remote agent gave it.
    pending: Vec<(String, PromptPart)>,
    /// Where it last told it stands.
    told: Told,
    /// What the batches taken in asked that is yet to be answered: held where a command ended a
    /// batch, as `Batch` rules.
    batch: Batch,
    /// What the move under way gathers.
    moving: Moving<EffectId, Effect>,
    /// The effects the last move started - none of which starts if what it told could not be
    /// (`Machine::untold`).
    started: Vec<EffectId>,
    /// The tasks cancelled at the remote agent whose cancel has not come back - open tasks given
    /// up, the task of an answer broken off, the task asked back before its channel was lowered:
    /// the run ends only once none is left.
    cancelling: HashSet<TaskId>,
    /// Whether the run is to end, once no cancel at the remote agent is left.
    ended: bool,
}

impl<'a> ExternalMachine<'a> {
    /// The machine of the external agent of `body`, whose remote agent declares to bring what is
    /// classified `declared`, over its `state` in its one thread `thread`, publishing to `control`.
    pub(super) fn new(
        body: &'a AgentBody,
        declared: Option<Classification>,
        control: &'a AgentControl,
        state: &'a mut AgentChannelState,
        thread: ThreadId,
    ) -> Self {
        Self {
            body,
            declared,
            control,
            state,
            thread,
            life: Life::Running,
            doing: Doing::Nothing,
            open: OpenTasks::default(),
            pending: Vec::new(),
            told: Told::default(),
            batch: Batch::default(),
            moving: Moving::default(),
            started: Vec::new(),
            cancelling: HashSet::new(),
            ended: false,
        }
    }

    /// What an external agent whose state in its channel is `state` publishes as it starts, in its
    /// one thread `thread`: working on nothing.
    pub(super) fn resuming(state: &AgentChannelState, thread: ThreadId) -> Published {
        published(&Doing::Nothing, state, thread)
    }

    /// The first move, as the run starts: where its membership ended or changed since what it
    /// stored began - `stale`, its one thread (`AgentBody::stale_threads`, issue 659) -, its parts
    /// are renewed (`AgentBody::renew`) and every open task is given up (`give_up_open_tasks`).
    /// Whoever watches learns where it starts: its first move tells it, after what it gave up.
    pub(super) fn start(&mut self, stale: &[(ThreadId, Option<Position>)]) -> Moved {
        if !stale.is_empty() {
            self.body.renew(self.state, stale);
            self.give_up_open_tasks();
            self.moving.change();
        }
        self.moved(Next::Advance)
    }

    /// Where the agent stands as a whole (`Doing::standing`).
    fn standing(&self) -> ActorState {
        self.doing.standing(self.state)
    }

    /// What the move leaves its shell to do: what it committed, whether to store, what it told -
    /// then what the agent recorded meanwhile, then where it stands if that changed -, what its
    /// answer answered, the effects it starts and breaks off, and `next` - or the run's end once
    /// no cancel at the remote agent is left. While a command is carried out, nothing is stored
    /// (issue 269). It publishes what the agent is (`AgentControl::publish`).
    fn moved(&mut self, next: Next) -> Moved {
        self.body.tell_recorded(self.state, &mut self.moving.telling);
        let next = match next {
            _ if self.ended && self.cancelling.is_empty() => Next::Exit,
            _ if self.ended => Next::Await,
            next => next,
        };
        let standing = self.standing();
        let in_turn = self.answering().map(|_| self.thread);
        self.told.tell(self.body, standing, in_turn, &mut self.moving.telling);
        let storing = match self.doing {
            Doing::Command(_) => Storing::HeldBack,
            Doing::Nothing | Doing::Answering { .. } => Storing::Now,
        };
        self.told.published(standing);
        self.control.publish(published(&self.doing, self.state, self.thread));
        let moved = self.moving.moved(next, storing);
        self.started = moved.start.iter().map(|(id, _)| id.clone()).collect();
        moved
    }

    /// The exchange under way, if it answers.
    fn answering(&self) -> Option<&Exchange> {
        match &self.doing {
            Doing::Answering { exchange, .. } => Some(exchange),
            Doing::Nothing | Doing::Command(_) => None,
        }
    }

    // --- Between requests --------------------------------------------------------------------

    /// Takes in a batch taken in between requests (`Intake::take_in`, issues 196, 206, 222):
    /// what others said was taken in already, stored with this move. A command in it is carried
    /// out where it came (issue 269), what came before it held and answered as `Batch` rules. A
    /// request to answer again is refused (issue 234): the remote agent keeps what it was given,
    /// and nothing here can take its answer back from it. One answer to what was queued that one
    /// turn answers, to its last request - the oldest first (`Batch::take`).
    fn taken_in(&mut self, taken: TakenIn) -> Moved {
        self.moving.change();
        let waiting = self.waiting();
        let taken = match self.batch.take(taken, &waiting) {
            Taking::Command(command) => return self.begin_command(*command),
            Taking::Whole(asked) => *asked,
        };
        let ToAnswer { request, retries } = taken;
        self.body.refuse_retries(retries, RetryRefused::Elsewhere, &mut self.moving.telling);
        match request {
            Some(request) => self.begin_answer(&request),
            None => self.moved(Next::Advance),
        }
    }

    /// Begins carrying out the command `request` asks for (`AgentBody::begin_command`): shown
    /// carrying it out meanwhile - and the batch goes on once it is carried out. One not carried
    /// out is answered so, and the batch goes on at once.
    fn begin_command(&mut self, request: Envelope) -> Moved {
        if !self.body.begin_command(self.state, &request, &mut self.moving.telling) {
            return self.moved(Next::TakeIn);
        }
        let request = Box::new(request);
        self.doing = Doing::Command(request.clone());
        let state = Box::new(self.state.clone());
        self.moving.start(EffectId::Command, Effect::Command { request, state });
        self.moved(Next::Await)
    }

    /// The command carried out (`carried_out`): its turn ended (`AgentBody::end_command`) -
    /// committed, stored, then answered -, and the batch it came in goes on.
    fn command_done(&mut self, carried_out: CommandResult<AgentCommandOutput>) -> Moved {
        if let Doing::Command(request) = mem::replace(&mut self.doing, Doing::Nothing) {
            let (state, telling) = (&mut *self.state, &mut self.moving.telling);
            let staged = self.body.end_command(state, &request, carried_out, telling);
            self.moving.commit(staged);
            self.moving.change();
        }
        self.moved(Next::TakeIn)
    }

    // --- An answer ---------------------------------------------------------------------------

    /// Begins answering the `ResponseRequested` in `request` (`Exchange::begin`), telling
    /// `ResponseStarted`, and asks the remote agent (`Exchange::ask`): refused if what it brings
    /// may not be published; the task that asked back before its channel was lowered cancelled
    /// first (`Exchanging::CancellingAsked`); nothing if nothing is new; else what is asked
    /// gathered (`Effect::Gather`). As its run ends, nothing is asked: the request is answered at
    /// once - with nothing as its channel stops, as before, since an external agent resumes no
    /// answer; given up as it leaves.
    fn begin_answer(&mut self, request: &Envelope) -> Moved {
        let mut exchange =
            Box::new(Exchange::begin(self.body, request, self.thread, &mut self.moving.telling));
        match self.life {
            Life::Stopping => {
                let ending = exchange.stopped(self.body, self.state);
                return self.finish(exchange, Ok(ending));
            }
            Life::Leaving => return self.finish(exchange, Ok(Ending::Left)),
            Life::Running => {}
        }
        let declared = self.declared.clone();
        let brings = declared.unwrap_or_else(|| exchange.work().classification.clone());
        let at = match exchange.ask(self.body, self.state, brings) {
            Err(e) => return self.finish(exchange, Err(e)),
            Ok(Asked::Refused(reason)) => return self.finish(exchange, Ok(Ending::Failed(reason))),
            Ok(Asked::Asking(asking)) => match asking.cancel.clone() {
                // Closed in its state already: cancelled at the remote agent before it goes on.
                Some((work_runtime, task)) => {
                    self.cancel_at_remote(work_runtime, task);
                    Exchanging::CancellingAsked(asking)
                }
                None if asking.is_empty() => {
                    let id = self.body.id();
                    debug!("External agent {} has nothing new to give; nothing to ask", id);
                    return self.finish(exchange, Ok(Ending::Answered(None)));
                }
                None => gather(&mut self.moving, self.state, &exchange, asking),
            },
        };
        self.doing = Doing::Answering { exchange, at, cancelled: false, failed: None };
        self.moved(Next::Await)
    }

    /// Takes what the answer's effect `turn` brought - nothing of an answer that ended.
    fn answer_brought(&mut self, turn: TurnId, brought: Brought) -> Moved {
        let body = self.body;
        let Doing::Answering { exchange, at, cancelled, .. } = &mut self.doing else {
            return self.moved(Next::Advance);
        };
        if exchange.work().turn_id != turn {
            return self.moved(Next::Await);
        }
        let after = match (brought, mem::replace(at, Exchanging::Streaming)) {
            (Brought::Gathered(Ok((parts, knowledge))), Exchanging::Gathering(asking)) => {
                let prompts =
                    exchange.take_in_prompts(self.state, parts, knowledge, &mut self.pending);
                let outbound = exchange.outbound(self.state, asking, &prompts);
                trace!("External agent {} is given {:?}", body.id(), outbound);
                let send = Effect::Send {
                    work_runtime: Arc::clone(exchange.work_runtime()),
                    conversation: self.state.remote.conversation.clone(),
                    outbound: Box::new(outbound),
                };
                self.moving.start(EffectId::Answer(turn), send);
                *at = Exchanging::Sending(prompts);
                After::Await
            }
            (Brought::Gathered(Err(e)), _) => After::End(Err(e)),
            // Sent: from now on the remote agent has heard it, whatever comes back; a send that
            // failed sends it again with the next call.
            (Brought::Reached, Exchanging::Sending(prompts)) => {
                self.pending.clear();
                if exchange.sent(self.state, prompts) {
                    self.moving.change();
                }
                After::Await
            }
            (Brought::Failed(e), _) => After::End(Err(e.into())),
            (Brought::Event(Ok(event)), Exchanging::Streaming) => {
                match exchange.take(body, self.state, event, &mut self.moving.telling) {
                    Taken::On => After::Await,
                    // Stored at once: a crash while the task works leaves it to be followed.
                    Taken::Begun => {
                        self.moving.change();
                        After::Await
                    }
                    Taken::Ended => After::End(Ok(exchange.answered_so_far(body, self.state))),
                    Taken::Failed(reason) => After::End(Ok(Ending::Failed(reason))),
                }
            }
            (Brought::Event(Err(e)), Exchanging::Streaming) => {
                let id = body.id();
                warn!("External agent {}: the answer broke off before its task ended: {:#}", id, e);
                After::End(exchange.broke(self.state).map_or_else(|| Err(e.into()), Ok))
            }
            (Brought::Ended, Exchanging::Streaming) => {
                warn!("External agent {}: the answer ended before its task did", body.id());
                let ending = exchange.broke(self.state);
                After::End(Ok(ending.unwrap_or_else(|| exchange.answered_so_far(body, self.state))))
            }
            // Broken off by a signal (`on_signal`): how it ends is decided now.
            (Brought::Interrupted, _) => After::BrokenOff,
            // The task that asked back cancelled: unless a signal came meanwhile, what is asked is
            // gathered - or nothing is asked, if nothing is new.
            (Brought::Cancelled, Exchanging::CancellingAsked(_))
                if *cancelled || self.life != Life::Running =>
            {
                After::BrokenOff
            }
            (Brought::Cancelled, Exchanging::CancellingAsked(asking)) if asking.is_empty() => {
                debug!("External agent {} has nothing new to give; nothing to ask", body.id());
                After::End(Ok(Ending::Answered(None)))
            }
            (Brought::Cancelled, Exchanging::CancellingAsked(asking)) => {
                *at = gather(&mut self.moving, self.state, exchange, asking);
                After::Await
            }
            // Its task cancelled at the remote agent: given up as left, or cancelled (`cancelled`).
            (Brought::Cancelled, Exchanging::CancellingTask(_)) => match self.life {
                Life::Leaving => After::End(Ok(Ending::Left)),
                Life::Running | Life::Stopping => {
                    After::End(Ok(exchange.cancelled(body, self.state)))
                }
            },
            // Anything else leaves it where it stood.
            (_, stood) => {
                *at = stood;
                After::Await
            }
        };
        match after {
            After::Await => self.moved(Next::Await),
            After::End(ending) => self.end_answer(ending),
            After::BrokenOff => self.broken_off(),
        }
    }

    /// Takes that the remote agent was asked to cancel `task`, the answer under way: what it
    /// awaits, if it cancels its task, or the task that asked back, first.
    fn answer_brought_cancel(&mut self, task: TaskId) -> Moved {
        let Doing::Answering { exchange, at, .. } = &self.doing else {
            return self.moved(Next::Advance);
        };
        let awaits = match at {
            Exchanging::CancellingAsked(asking) => {
                asking.cancel.as_ref().is_some_and(|(_, asked)| *asked == task)
            }
            Exchanging::CancellingTask(cancelled) => *cancelled == task,
            Exchanging::Gathering(_) | Exchanging::Sending(_) | Exchanging::Streaming => false,
        };
        match awaits {
            true => self.answer_brought(exchange.work().turn_id, Brought::Cancelled),
            false => self.moved(Next::Await),
        }
    }

    /// Decides how the answer a signal broke off ends, once nothing of it runs - what could not be
    /// told while it was sent decides first, then the first of a cancel and a stop: the channel
    /// stopping, kept with its task (`Exchange::stopped`, issue 377); else its task, if any,
    /// cancelled at the remote agent first (`Exchanging::CancellingTask`), as every cancel does -
    /// and then given up as left, or cancelled (`Exchange::cancelled`).
    fn broken_off(&mut self) -> Moved {
        let body = self.body;
        let Doing::Answering { exchange, at, cancelled, failed } = &mut self.doing else {
            return self.moved(Next::Advance);
        };
        if let Some(failed) = failed.take() {
            return self.end_answer(Err(failed));
        }
        // A cancel decided first stands, a stop after it notwithstanding (issue 667).
        if self.life == Life::Stopping && !*cancelled {
            let ending = exchange.stopped(body, self.state);
            return self.end_answer(Ok(ending));
        }
        if let Some(task) = exchange.close_task(self.state) {
            let work_runtime = Arc::clone(exchange.work_runtime());
            *at = Exchanging::CancellingTask(task.clone());
            self.cancel_at_remote(work_runtime, task);
            return self.moved(Next::Await);
        }
        let ending = match self.life {
            Life::Leaving => Ending::Left,
            Life::Running | Life::Stopping => exchange.cancelled(body, self.state),
        };
        self.end_answer(Ok(ending))
    }

    /// Breaks off the answer under way, for a signal, as `why` says: what runs of it is broken
    /// off - and how it ends is decided once it is (`Brought::Interrupted`) -, or, while the task
    /// that asked back is cancelled first, once that cancel comes back. Its prompt parts are not
    /// sent once they are gathered; a send under way is not broken off before the remote agent has
    /// it.
    fn break_off(&mut self, why: Interruption) {
        let Doing::Answering { exchange, at, .. } = &self.doing else { return };
        match at {
            Exchanging::Gathering(_) | Exchanging::Sending(_) | Exchanging::Streaming => {
                let turn = exchange.work().turn_id;
                self.moving.abort(EffectId::Answer(turn), why);
            }
            Exchanging::CancellingAsked(_) | Exchanging::CancellingTask(_) => {}
        }
    }

    /// Ends the answer under way as `ended` says (`finish`).
    fn end_answer(&mut self, ended: Result<Ending>) -> Moved {
        match mem::replace(&mut self.doing, Doing::Nothing) {
            Doing::Answering { exchange, .. } => self.finish(exchange, ended),
            doing => {
                self.doing = doing;
                self.moved(Next::Advance)
            }
        }
    }

    /// Ends the answer of `exchange` as `ended` says, told as its turn's end (`Exchange::end`) and
    /// stored; what runs of it broken off. Published or deferred, it answered a request to respond
    /// that is the very next event in its thread too, in its authority, which is dropped (issue
    /// 567); deferred, its turn goes on in its task, which a cancel reaches (issue 591).
    fn finish(&mut self, exchange: Box<Exchange>, ended: Result<Ending>) -> Moved {
        if matches!(ended, Ok(Ending::Answered(_) | Ending::Deferred)) {
            self.moving.answered(self.thread, exchange.work().initiator());
        }
        let turn = exchange.work().turn_id;
        self.moving.abort(EffectId::Answer(turn), Interruption::TurnEnded);
        self.moving.change();
        exchange.end(self.body, ended, &mut self.moving.telling);
        self.moved(Next::Advance)
    }

    /// Has the remote agent asked, in the name of `work_runtime`, to cancel `task` - closed in the
    /// agent's state already -, once what the move told is out (`Effect::Cancel`).
    fn cancel_at_remote(&mut self, work_runtime: Arc<dyn WorkRuntime>, task: TaskId) {
        self.cancelling.insert(task.clone());
        let cancel = Effect::Cancel { work_runtime, task: task.clone() };
        self.moving.start(EffectId::Cancel(task), cancel);
    }
}

/// What the external agent does with its open tasks between requests (issue 591) - following them
/// again, ending those a cancel asked to end, giving them up, taking what they bring and saying
/// what came of them -, whose data `OpenTasks` keeps.
impl ExternalMachine<'_> {
    /// Follows again every open task left working that is not followed and is due to be
    /// (`OpenTasks`), in the authority it is done with (`initiator_of`): after a restart, when the
    /// answer to a request ended before its task did, and again, after a pause that grows, when
    /// following it broke off or failed (issue 591). A task that asked back waits for the next
    /// request instead. A task whose channel was lowered since it began is given up instead of
    /// followed (`give_up_lowered`). A task no longer working is followed no longer. Nothing is
    /// followed once the run is to end (issue 377): the answer its channel's stop ended is left to
    /// the next run.
    fn follow_open_tasks(&mut self) {
        let working: Vec<TaskId> = self.state.remote.working().cloned().collect();
        for gone in self.open.keep_working(&working) {
            self.moving.abort(EffectId::Task(gone), Interruption::TurnEnded);
        }
        if self.life != Life::Running {
            return;
        }
        let now = Instant::now();
        for task in working {
            if !self.open.is_due(&task, now) {
                continue;
            }
            let work = self.state.remote.work_of(&task);
            if self.give_up_lowered(&task, work.as_ref()) {
                continue;
            }
            self.open.follow(task.clone(), self.state.remote.unsaid_of(&task));
            let work_runtime = self.work_runtime_of(&task);
            let follow = Effect::Follow { work_runtime, task: task.clone() };
            self.moving.start(EffectId::Task(task), follow);
        }
    }

    /// Ends the open tasks whose turns a cancel asked to end (issue 591), as they went on when it
    /// came, each as a cancel of a request ends its task: the remote agent asked to cancel it, it
    /// is forgotten, and what came of it so far is said as the end of its turn - or given up,
    /// without a word of it, if its channel was lowered since it began (`give_up_lowered`). One
    /// begun later is not reached. Nothing once the run is to end: leaving cancels every task
    /// anyway, and a stop keeps them (issue 377).
    fn cancel_asked_tasks(&mut self) {
        let asked = self.open.take_asked();
        if self.life != Life::Running {
            return;
        }
        for turn in asked {
            let Some(task) = self.state.remote.working_as(turn).cloned() else { continue };
            info!("External agent {} {} cancels its open task", self.body.id(), self.body.name());
            let unsaid = self.state.remote.unsaid_of(&task);
            let answer = self.open.forget(&task).unwrap_or_else(|| Answer::after(unsaid));
            self.moving.abort(EffectId::Task(task.clone()), Interruption::TurnEnded);
            let work = self.state.remote.work_of(&task);
            if !self.give_up_lowered(&task, work.as_ref()) {
                self.cancel_remote(&task);
                self.speak(work, Ok(answer));
            }
        }
    }

    /// Gives up every open task as it leaves its channel, or as it starts again where its
    /// membership changed or ended since they began (issue 659): nobody waits for them any more. A
    /// working one as `give_up_task` gives it up (`GivenUpReason::Left`); one that asked back is
    /// cancelled alone, as its turn ended with the question, which was its answer.
    fn give_up_open_tasks(&mut self) {
        let working: Vec<TaskId> = self.state.remote.working().cloned().collect();
        let open: Vec<TaskId> =
            self.state.remote.open_tasks.iter().map(|t| t.task.clone()).collect();
        for task in open {
            self.moving.abort(EffectId::Task(task.clone()), Interruption::TurnEnded);
            match self.state.remote.work_of(&task).filter(|_| working.contains(&task)) {
                Some(work) => self.give_up_task(&task, &work, GivenUpReason::Left),
                None => self.cancel_remote(&task),
            }
        }
        self.moving.change();
    }

    /// Takes what the open task `task` brought, it being followed (`Effect::Follow`) - nothing of
    /// a task followed no longer, forgotten or closed meanwhile.
    fn followed(&mut self, task: TaskId, brought: Brought) {
        if self.open.answer(&task).is_none() {
            return;
        }
        match brought {
            Brought::Reached => {
                debug!("External agent {} follows its open task again", self.body.id())
            }
            Brought::Event(event) => self.on_followed(task, Some(event)),
            Brought::Ended => self.on_followed(task, None),
            Brought::Failed(ExternalAgentError::UnknownTask { .. }) => self.give_up_unknown(&task),
            Brought::Failed(e) => {
                warn!("External agent {} cannot follow its open task: {:#}", self.body.id(), e);
                self.open.lost(&task, Instant::now());
            }
            Brought::Gathered(_)
            | Brought::Cancelled
            | Brought::CommandDone(_)
            | Brought::Interrupted => {}
        }
    }

    /// Takes in `event` of the followed `task` - `None` once its stream ends. When the task has
    /// ended or asks back, what came of it is said in the channel (`speak`). A stream that ends
    /// before its task does is followed again, after a pause (issue 591); one that tells that the
    /// remote agent does not know the task gives it up (`give_up_unknown`). A task followed no
    /// longer - closed meanwhile - says nothing more.
    fn on_followed(&mut self, task: TaskId, event: Option<ExternalAgentResult<ExternalEvent>>) {
        // Read before the task may be closed by what comes of it.
        let work = self.state.remote.work_of(&task);
        let Some(answer) = self.open.answer(&task) else { return };
        let outcome = match event {
            // It is known to be open and working, and nobody waits for its pieces: what it says is
            // said once it ends. Something of its work - not only where it stands - begins the
            // next pause anew.
            Some(Ok(event)) => {
                let of_its_work =
                    !matches!(event, ExternalEvent::Conversation(_) | ExternalEvent::Started(_));
                let step = answer.take(self.state, Some(&task), event);
                if of_its_work {
                    self.open.heard_of(&task);
                }
                match step {
                    Step::Continue | Step::Started(_) | Step::Partial(_) => return,
                    Step::Ended => Ok(()),
                    Step::Failed(reason) => Err(reason),
                }
            }
            Some(Err(ExternalAgentError::UnknownTask { .. })) => {
                self.give_up_unknown(&task);
                return;
            }
            // The task has not ended: nothing is said of it. What came so far waits for whatever
            // comes after, if anything.
            Some(Err(e)) => {
                let id = self.body.id();
                warn!("External agent {}: following its open task failed: {:#}", id, e);
                return;
            }
            // Ended with the task still open, as far as anyone knows: what came of it is dropped,
            // not said cut off - it is followed again after a pause, and said when it ends. A task
            // that ended or asks back is followed no longer.
            None => {
                if !answer.is_empty() {
                    let id = self.body.id();
                    warn!(
                        "External agent {}: the open task's stream ended before the task did",
                        id
                    );
                }
                if self.state.remote.working().any(|working| *working == task) {
                    self.open.lost(&task, Instant::now());
                } else {
                    self.open.forget(&task);
                }
                return;
            }
        };
        let answer = self.open.forget(&task).unwrap_or_default();
        self.moving.abort(EffectId::Task(task.clone()), Interruption::TurnEnded);
        // Said now, if it asks back and stays open.
        self.state.remote.set_unsaid(&task, None);
        // Not said at all if its channel was lowered since it began.
        if !self.give_up_lowered(&task, work.as_ref()) {
            self.speak(work, outcome.map(|()| answer));
        }
    }

    /// Gives up the open `task`, which its remote agent does not know (issue 591): followed no
    /// longer, forgotten and stored so, and its failure said as the turn of the request that began
    /// it (`speak`), so that whoever waits for its answer is not left waiting.
    fn give_up_unknown(&mut self, task: &TaskId) {
        let body = self.body;
        info!(
            "External agent {} {} gives up its open task: its remote agent does not know it",
            body.id(),
            body.name()
        );
        let work = self.state.remote.work_of(task);
        self.state.remote.close(task);
        self.open.forget(task);
        self.moving.abort(EffectId::Task(task.clone()), Interruption::TurnEnded);
        let reason = "its remote agent no longer knows the task".to_string();
        self.speak(work, Err(reason));
    }

    /// Gives up the open `task`, done as `work`, if its channel was lowered since the work began
    /// (`give_up_task`, issue 212); whether it did.
    fn give_up_lowered(&mut self, task: &TaskId, work: Option<&Work>) -> bool {
        let Some((work, channel)) = work.and_then(|work| Some((work, self.body.lowered(work)?)))
        else {
            return false;
        };
        info!(
            "External agent {} {} gives up its open task: the channel was lowered to {}",
            self.body.id(),
            self.body.name(),
            channel
        );
        self.give_up_task(task, work, GivenUpReason::Lowered { channel });
        true
    }

    /// Gives up the open `task`, done as `work`, for `reason` - its channel lowered since it began
    /// (issue 212), or the agent leaving (issue 659): nothing of what came of it is said, the
    /// remote agent is asked to cancel it if it has not ended, it is forgotten and stored so, and
    /// the users are told in its context, as for a turn.
    fn give_up_task(&mut self, task: &TaskId, work: &Work, reason: GivenUpReason) {
        if self.state.remote.work_of(task).is_some() {
            self.cancel_remote(task);
        }
        self.moving.change();
        let given_up = ActorEvent::TurnGivenUp { turn_id: work.turn_id, reason };
        self.moving.telling.tell(&Answering::continuing(work), given_up);
    }

    /// Says in the channel, on the agent's own account, what came of an open task - a long task
    /// finishing, a question back - or that it failed, and so ends the turn of the request that
    /// began it, whose answer was deferred to it or which its channel's stop left without an end
    /// (issue 591). It wakes nobody: sleeping agents hear it all the same, and only one it mentions
    /// is woken, to answer it (issue 199). What it says is kept in its history and stored first; a
    /// failure, as when it answers a request, keeps nothing of what came before it. It speaks as
    /// the task's `work` is done (`RemoteState::work_of`): with the authority of the request that
    /// began it, in the event context of the answer to it, continued - in its span, and as many
    /// hops between agents away from the last user's message as that answer (issue 45) - and
    /// classified as the work has seen (issue 212), with the context of the call that began the
    /// task or last took it up (issue 205). A task without it speaks afresh, as the agent itself,
    /// classified as its remote agent declares, else as the channel is now.
    fn speak(&mut self, work: Option<Work>, outcome: Result<Answer, String>) {
        let channel = self.body.runtime.channel_classification();
        let (answering, label) = match &work {
            Some(work) => (Answering::continuing(work), work.label()),
            None => (self.body.own(self.thread), self.declared.clone().unwrap_or(channel)),
        };
        let events = match outcome {
            // A task nobody asked for is work of its own.
            Err(reason) => vec![ActorEvent::TurnGivenUp {
                turn_id: work.as_ref().map_or_else(TurnId::new, |w| w.turn_id),
                reason: GivenUpReason::Failed {
                    message: format!("{} could not finish: {reason}", self.body.name()),
                },
            }],
            // The turn of the request that began it ends with it - with nothing said if nothing
            // came -, so that whoever waits for its deferred answer is not left waiting (issue
            // 591). A task nobody asked for says nothing if it has nothing to say.
            Ok(answer) => {
                let message = record(self.body, self.state, answer, label, work.as_ref());
                answered(work.as_ref().map(|w| w.turn_id), message)
            }
        };
        self.moving.change();
        for event in events {
            self.moving.telling.tell(&answering, event);
        }
    }

    /// The work the open `task` is done as, bound (`ActorRuntime::work`) - as a turn answers the
    /// initiator of its request (issue 211) - else, for a task stored before its request was kept,
    /// work in the agent's own name (`ActorRuntime::own_work`). In whose name and with whose rights
    /// it is done the kernel decides (issue 516).
    fn work_runtime_of(&self, task: &TaskId) -> Arc<dyn WorkRuntime> {
        let runtime = &self.body.runtime;
        self.state.remote.work_of(task).map_or_else(|| runtime.own_work(), |w| runtime.work(&w))
    }

    /// Closes `task` in its state and has the remote agent asked to cancel it, in the authority of
    /// whoever began it, once what the move told is out (`Effect::Cancel`): a cancel that does not
    /// get through leaves a task nobody waits for any more.
    fn cancel_remote(&mut self, task: &TaskId) {
        let work_runtime = self.work_runtime_of(task);
        self.state.remote.close(task);
        self.cancel_at_remote(work_runtime, task.clone());
    }
}

/// What comes after what an answer's effect brought (`ExternalMachine::answer_brought`).
enum After {
    /// It goes on: what runs of it is awaited.
    Await,
    /// It ends so.
    End(Result<Ending>),
    /// A signal broke it off: how it ends is decided (`ExternalMachine::broken_off`).
    BrokenOff,
}

/// Has the prompt parts of what `exchange` asks (`asking`) gathered from a copy of `state`
/// (`Effect::Gather`), started by the move under way (`moving`); where the answer then stands.
fn gather(
    moving: &mut Moving<EffectId, Effect>,
    state: &AgentChannelState,
    exchange: &Exchange,
    asking: Asking,
) -> Exchanging {
    let work = Box::new(exchange.work().clone());
    let work_runtime = Arc::clone(exchange.work_runtime());
    let gather = Effect::Gather { state: Box::new(state.clone()), work, work_runtime };
    moving.start(EffectId::Answer(exchange.work().turn_id), gather);
    Exchanging::Gathering(asking)
}

/// The external agent's machine, as its shell drives it.
impl Machine for ExternalMachine<'_> {
    type EffectId = EffectId;
    type Effect = Effect;
    type Brought = Brought;

    /// One move from where it stands, between requests: the rest of a batch a command ended taken
    /// in first; what its open tasks brought while it answered taken; told to leave, every open
    /// task given up (`give_up_open_tasks`) and the run ended - once the remote agent was asked to
    /// cancel them -, told to stop, the run ended with them kept, to be followed again when the
    /// channel runs again (issue 377); else the open tasks a cancel asked to end ended
    /// (`cancel_asked_tasks`), those due followed again (`follow_open_tasks`), and it waits - for
    /// what reaches it, what its open tasks bring, and the next of them due again.
    fn advance(&mut self) -> Moved {
        // What runs is awaited first: the rest of a batch is taken in once its command is carried
        // out, never while it runs.
        if !matches!(self.doing, Doing::Nothing) {
            return self.moved(Next::Await);
        }
        if self.batch.is_held() {
            return self.moved(Next::TakeIn);
        }
        for (task, brought) in self.open.take_held() {
            self.followed(task, brought);
        }
        match self.life {
            Life::Leaving => {
                self.give_up_open_tasks();
                self.ended = true;
                return self.moved(Next::Advance);
            }
            Life::Stopping => {
                self.ended = true;
                return self.moved(Next::Advance);
            }
            Life::Running => {}
        }
        self.cancel_asked_tasks();
        self.follow_open_tasks();
        let until = self.open.next_due();
        self.moved(Next::Wait { until })
    }

    /// Takes `input`, taken in by the shell.
    fn take(&mut self, input: Input) -> Moved {
        match input {
            Input::TakenIn(taken) => self.taken_in(*taken),
            Input::Closed => {
                self.ended = true;
                self.moved(Next::Advance)
            }
            // An open task lost is due to be followed again (issue 591); it never hears during a
            // turn (`Next::Hear`).
            Input::Due | Input::HeardDuringTurn(_) => self.moved(Next::Advance),
        }
    }

    /// Takes what the effect `effect` brought: of the answer, what is asked of the remote agent
    /// and what comes back (`answer_brought`); of an open task followed, what it sends - held while
    /// it answers or carries out a command, and taken once it is done -; a cancel at the remote
    /// agent come back; a command carried out.
    fn brought(&mut self, effect: EffectId, brought: Brought) -> Moved {
        match effect {
            EffectId::Answer(turn) => self.answer_brought(turn, brought),
            EffectId::Task(task) if !matches!(self.doing, Doing::Nothing) => {
                self.open.hold(task, brought);
                self.moved(Next::Await)
            }
            EffectId::Task(task) => {
                self.followed(task, brought);
                self.moved(Next::Advance)
            }
            EffectId::Cancel(task) => {
                self.cancelling.remove(&task);
                match &self.doing {
                    Doing::Answering { .. } => self.answer_brought_cancel(task),
                    Doing::Nothing | Doing::Command(_) => self.moved(Next::Advance),
                }
            }
            EffectId::Command => match brought {
                Brought::CommandDone(carried_out) => self.command_done(carried_out),
                _ => self.moved(Next::Await),
            },
        }
    }

    /// Takes `signal`, left by a method of its actor (issue 152), decided on its state as it is: a
    /// cancel of its thread ends the answer under way - broken off, its end decided at once, so
    /// that another finds nothing to end - and the open tasks going on as it came, once no answer
    /// is under way (issue 591); a stop ends the run, the answer kept with its task (issue 377);
    /// leaving ends the answer and every open task, and the run.
    fn on_signal(&mut self, signal: Signal) -> Moved {
        match signal {
            Signal::Cancel(thread) if thread.is_none_or(|thread| thread == self.thread) => {
                let answer = self.answering().map(|exchange| exchange.work().turn_id);
                let working = self.state.remote.working_turns().map(|(_, turn)| turn);
                self.open.ask(working.filter(|turn| Some(*turn) != answer));
                let stopping = self.life == Life::Stopping;
                if let Doing::Answering { at, cancelled, .. } = &mut self.doing {
                    let decided = *cancelled || matches!(at, Exchanging::CancellingTask(_));
                    // After a stop, the stop decides (issue 667).
                    if !decided && !stopping {
                        *cancelled = true;
                        self.break_off(Interruption::TurnEnded);
                    }
                }
            }
            Signal::Stop => {
                self.life = self.life.max(Life::Stopping);
                self.break_off(Interruption::Stopped);
            }
            Signal::End => {
                self.life = Life::Leaving;
                self.break_off(Interruption::TurnEnded);
            }
            // A cancel of another thread ends nothing of it; the others are never left: its actor
            // answers them itself (`Turns`).
            Signal::Cancel(_)
            | Signal::Retry(_)
            | Signal::InterruptCall { .. }
            | Signal::Wakeup => {}
        }
        // It starts nothing: what the last move started stays what `untold` takes back, a
        // signal taken between that move and its telling notwithstanding.
        let started = mem::take(&mut self.started);
        let moved = self.moved(Next::Advance);
        self.started = started;
        moved
    }

    /// What could not be told costs the answer under way, which is given up; between requests
    /// nothing does. What the last move started does not start then: a cancel at the remote agent
    /// is awaited no longer, and an answer whose message was not sent ends at once - one whose
    /// message is being sent once the remote agent has it, so that what it was given is kept as
    /// given.
    fn untold(&mut self, error: Error) -> Result<Moved, Error> {
        if !matches!(self.doing, Doing::Answering { .. }) {
            return Err(error);
        }
        let mut answer_started = false;
        for started in mem::take(&mut self.started) {
            match started {
                EffectId::Cancel(task) => {
                    self.cancelling.remove(&task);
                }
                EffectId::Answer(_) => answer_started = true,
                EffectId::Task(_) | EffectId::Command => {}
            }
        }
        if let Doing::Answering { at: Exchanging::Sending(_), failed, .. } = &mut self.doing {
            if !answer_started {
                *failed = Some(error);
                self.break_off(Interruption::TurnEnded);
                return Ok(self.moved(Next::Await));
            }
        }
        Ok(self.end_answer(Err(error)))
    }

    /// None: it keeps no turn that waits.
    fn waiting(&self) -> BTreeSet<ThreadId> {
        BTreeSet::new()
    }

    /// The state the machine works on, for the shell to take in into or store.
    fn state(&mut self) -> &mut AgentChannelState {
        self.state
    }

    /// The agent's span, where it stands, in the context of the answer under way.
    fn span(&self) -> Span {
        let body = self.body;
        let work = self.answering().map(|exchange| &exchange.work().event_context);
        agent_span(body.agent_id(), &body.scoped_name(), self.standing(), work)
    }
}

/// Where the agent of an external machine stands as a whole, and what it publishes.
impl Doing {
    /// Where the agent stands as a whole, its state in its channel `state`: asleep, whatever it
    /// works on, else answering (`Planning`), carrying out a command, or idle.
    fn standing(&self, state: &AgentChannelState) -> ActorState {
        match self {
            _ if state.asleep => ActorState::Sleeping,
            Doing::Answering { .. } => ActorState::Planning,
            Doing::Command(_) => ActorState::CarryingOutCommand,
            Doing::Nothing => ActorState::Idle,
        }
    }
}

/// What an external agent publishes that works on `doing`, its state in its channel `state`, in its
/// one thread `thread` (issue 602), which all its work is of: where it stands, where it answers,
/// and the turn under way there - the answer's while its end is open, else that of an open task
/// that goes on, which a cancel reaches as well (issue 591), else the answer's, its end decided.
fn published(doing: &Doing, state: &AgentChannelState, thread: ThreadId) -> Published {
    let standing = doing.standing(state);
    let answer = match doing {
        Doing::Answering { exchange, at, cancelled, .. } => {
            let decided = *cancelled || matches!(at, Exchanging::CancellingTask(_));
            Some((exchange.work().turn_id, decided.then_some(TurnEnding::Cancelled)))
        }
        Doing::Nothing | Doing::Command(_) => None,
    };
    let answer_turn = answer.map(|(turn, _)| turn);
    let mut working = state.remote.working_turns().map(|(_, turn)| turn);
    let going_on = working.find(|turn| Some(*turn) != answer_turn);
    let under_way = match (answer, going_on) {
        (Some((turn, None)), _) => Some((turn, None)),
        (_, Some(turn)) => Some((turn, None)),
        (answer, None) => answer,
    };
    let answering_in = answer.map(|_| thread);
    let turns = under_way.map(|(turn, ending)| (thread, turn, ending));
    Published::new(standing, answering_in, turns)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use caelumora_domain::actor::{ActorId, RequestReason};
    use caelumora_domain::command::CommandOutput;
    use caelumora_domain::external_agent::OpenTaskState;

    /// Begins the task `id` in `thread` of `state`, working as a turn of its own; its turn.
    fn going_on(state: &mut AgentChannelState, id: &str, thread: ThreadId) -> TurnId {
        let mut work = Work::new(Default::default(), None, Default::default(), Default::default());
        work.event_context.thread_id = thread;
        state.remote.begin(&TaskId(id.to_string()), &work);
        work.turn_id
    }

    /// What `moved` starts and breaks off, by the names of the effects.
    fn effects(moved: &Moved) -> (Vec<EffectId>, Vec<EffectId>) {
        let started = moved.start.iter().map(|(id, _)| id.clone()).collect();
        let aborted = moved.abort.iter().map(|(id, _)| id.clone()).collect();
        (started, aborted)
    }

    /// The kinds of what `moved` tells, in order.
    fn told(moved: &Moved) -> Vec<&'static str> {
        moved.told.events().map(ActorEvent::kind).collect()
    }

    /// The signal a test leaves in `control`, as the methods of `Actor` and `Turns` do, decided by
    /// `machine`.
    fn signalled(
        machine: &mut ExternalMachine<'_>,
        control: &AgentControl,
        signal: Signal,
    ) -> Moved {
        assert!(control.signal(signal), "it reaches something");
        let mut taken = control.take();
        machine.on_signal(taken.remove(0))
    }

    /// A batch of a request to respond.
    fn asked() -> Box<TakenIn> {
        let asked = ActorEvent::ResponseRequested { reason: RequestReason::default() };
        let request = Envelope::new(Default::default(), asked);
        Box::new(TakenIn {
            asked: ToAnswer { request: Some(request), ..ToAnswer::default() },
            ..TakenIn::default()
        })
    }

    /// Issue 591: a cancel reaches the open tasks that go on as it came - each cancelled at the
    /// remote agent once what came of it is said -, not one begun later.
    #[test]
    fn a_cancel_reaches_only_the_open_tasks_going_on_as_it_came() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        going_on(&mut state, "t-1", line);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let followed = machine.advance();
        assert_eq!(effects(&followed).0, [EffectId::Task(TaskId("t-1".into()))], "followed");
        signalled(&mut machine, &control, Signal::Cancel(None));
        going_on(machine.state(), "t-2", line);
        let moved = machine.advance();
        let (started, aborted) = effects(&moved);
        let (first, later) = (TaskId("t-1".into()), TaskId("t-2".into()));
        assert_eq!(started, [EffectId::Cancel(first.clone()), EffectId::Task(later)]);
        assert_eq!(aborted, [EffectId::Task(first)], "followed no longer");
        assert_eq!(told(&moved), ["TurnFinished"], "what came of it said, nothing");
    }

    /// Issue 667: a cancel decides the end of the answer under way at once, so that another finds
    /// nothing to end; the answer ends once what runs of it is broken off.
    #[test]
    fn a_second_cancel_finds_the_end_of_the_answer_decided() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        state.remote.open(&TaskId("t-1".into()), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let begun = machine.take(Input::TakenIn(asked()));
        assert_eq!(told(&begun), ["ResponseStarted", "StateChanged"]);
        let [EffectId::Answer(turn)] = effects(&begun).0[..] else { panic!("gathering") };
        assert_eq!(control.answering_in(), Some(line));
        let cancelled = signalled(&mut machine, &control, Signal::Cancel(None));
        assert_eq!(effects(&cancelled).1, [EffectId::Answer(turn)], "broken off");
        assert!(!control.signal(Signal::Cancel(None)), "its end decided");
        let ended = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert_eq!(told(&ended), ["TurnFinished", "StateChanged"], "answered with nothing");
        assert_eq!(control.standing(), ActorState::Idle);
    }

    /// Issue 667: what an open task brings while the agent answers is held, in its order, and
    /// taken once it answered.
    #[test]
    fn what_an_open_task_brings_during_an_answer_is_taken_after_it() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        going_on(&mut state, "t-1", line);
        state.remote.open(&TaskId("t-2".into()), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        machine.advance();
        let begun = machine.take(Input::TakenIn(asked()));
        let [EffectId::Answer(turn)] = effects(&begun).0[..] else { panic!("gathering") };
        let task = EffectId::Task(TaskId("t-1".into()));
        let ended = Brought::Event(Ok(ExternalEvent::Completed));
        assert!(told(&machine.brought(task, ended)).is_empty(), "held");
        signalled(&mut machine, &control, Signal::Cancel(None));
        let answered = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert_eq!(told(&answered), ["TurnFinished", "StateChanged"], "the answer first");
        assert_eq!(told(&machine.advance()), ["TurnFinished"], "then the task's end");
    }

    /// Issue 659: leaving, every open task is given up, and the run ends once the remote agent
    /// was asked to cancel them.
    #[test]
    fn leaving_ends_the_run_once_its_open_tasks_are_cancelled() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        going_on(&mut state, "t-1", line);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        signalled(&mut machine, &control, Signal::End);
        let left = machine.advance();
        assert_eq!(effects(&left).0, [EffectId::Cancel(TaskId("t-1".into()))]);
        assert_eq!(told(&left), ["TurnGivenUp"]);
        assert!(matches!(left.next, Next::Await), "the cancel awaited");
        let cancelled = machine.brought(EffectId::Cancel(TaskId("t-1".into())), Brought::Cancelled);
        assert!(matches!(cancelled.next, Next::Exit), "then the run ends");
    }

    /// The task named `id`.
    fn the_task(id: &str) -> TaskId {
        TaskId(id.to_string())
    }

    /// An answer under way to a request, the task `t-1` having asked back: what its gathering is
    /// named by, once begun.
    fn answering(machine: &mut ExternalMachine<'_>) -> TurnId {
        let begun = machine.take(Input::TakenIn(asked()));
        let [EffectId::Answer(turn)] = effects(&begun).0[..] else {
            panic!("gathering: {:?} {:?}", effects(&begun), told(&begun))
        };
        turn
    }

    /// The prompt parts of an answer gathered - none -: its message sent.
    fn gathered(machine: &mut ExternalMachine<'_>, turn: TurnId) -> Moved {
        let gathered = Brought::Gathered(Ok((Vec::new(), Vec::new())));
        let sent = machine.brought(EffectId::Answer(turn), gathered);
        assert_eq!(effects(&sent).0, [EffectId::Answer(turn)], "sent");
        sent
    }

    /// Issue 667: a cancel, a stop or leaving while the prompt parts are gathered ends the answer
    /// once the gathering is broken off: nothing is sent.
    #[test]
    fn an_answer_broken_off_while_its_parts_are_gathered_sends_nothing() {
        for (signal, end) in [
            (Signal::Cancel(None), "TurnFinished"),
            (Signal::Stop, "TurnFinished"),
            (Signal::End, "TurnGivenUp"),
        ] {
            let body = AgentBody::detached();
            let line = ThreadId::line(body.runtime.channel_id());
            let mut state = AgentChannelState::default();
            state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
            let control = AgentControl::new(ExternalMachine::resuming(&state, line));
            let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
            machine.start(&[]);
            let turn = answering(&mut machine);
            let broken = signalled(&mut machine, &control, signal.clone());
            assert_eq!(effects(&broken).1, [EffectId::Answer(turn)], "{signal:?}");
            let ended = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
            assert!(effects(&ended).0.is_empty(), "nothing sent: {signal:?}");
            assert!(told(&ended).contains(&end), "{signal:?}: {:?}", told(&ended));
        }
    }

    /// Issue 667: a send under way is not broken off before the remote agent has the message - what
    /// it was given kept as given -, and the answer ends once it is; the request it answered too
    /// is dropped after its end is told (issue 567).
    #[test]
    fn a_send_under_way_is_broken_off_once_the_remote_agent_has_the_message() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        let cancelled = signalled(&mut machine, &control, Signal::Cancel(None));
        assert!(told(&cancelled).is_empty(), "not ended yet");
        let reached = machine.brought(EffectId::Answer(turn), Brought::Reached);
        assert!(reached.store, "what it was given kept as given");
        assert_eq!(machine.state().remote.working().count(), 1, "the task asked back taken up");
        let broken = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert_eq!(effects(&broken).0, [EffectId::Cancel(the_task("t-1"))], "its task cancelled");
        let ended = machine.brought(EffectId::Cancel(the_task("t-1")), Brought::Cancelled);
        assert!(told(&ended).contains(&"TurnFinished"), "{:?}", told(&ended));
        assert!(ended.drop_answered.is_some(), "the request answered too, after the end is told");
    }

    /// Issue 667: of a cancel and a stop of an answer whose task is cancelled at the remote agent,
    /// the first decides; and that cancel is awaited before it is decided how the answer ends.
    #[test]
    fn of_a_cancel_and_a_stop_of_an_answer_the_first_decides() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        machine.brought(EffectId::Answer(turn), Brought::Reached);
        signalled(&mut machine, &control, Signal::Cancel(None));
        let broken = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert_eq!(effects(&broken).0, [EffectId::Cancel(the_task("t-1"))], "its task cancelled");
        assert!(told(&broken).is_empty(), "not ended before the cancel comes back");
        signalled(&mut machine, &control, Signal::Stop);
        let ended = machine.brought(EffectId::Cancel(the_task("t-1")), Brought::Cancelled);
        assert!(
            told(&ended).contains(&"TurnFinished"),
            "cancelled, not stopped: {:?}",
            told(&ended)
        );
    }

    /// Issue 667: a second cancel finds the answer's end decided also once its own task is begun,
    /// which goes on as the answer's turn - and is no open task a cancel reaches besides.
    #[test]
    fn the_answers_own_task_is_no_open_task_going_on_besides_it() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        machine.brought(EffectId::Answer(turn), Brought::Reached);
        signalled(&mut machine, &control, Signal::Cancel(None));
        assert!(!control.signal(Signal::Cancel(None)), "its end decided");
        machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        let ended = machine.brought(EffectId::Cancel(the_task("t-1")), Brought::Cancelled);
        assert_eq!(told(&ended), ["TurnFinished", "StateChanged"]);
        assert!(effects(&machine.advance()).0.is_empty(), "nothing else cancelled");
    }

    /// Issue 667: while a command is carried out, the rest of its batch waits for it, and what an
    /// open task brings is held - and taken, told after it is stored, once it is carried out.
    #[test]
    fn a_command_carried_out_is_awaited_and_what_a_task_brings_held() {
        let body = AgentBody::detached().noting();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        going_on(&mut state, "t-1", line);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        machine.advance();
        let commanded = ActorEvent::CommandRequested {
            command: "note".to_string(),
            args: String::new(),
            agent: ActorId::Agent(body.agent_id()),
        };
        let command = Some(Envelope::new(Default::default(), commanded));
        let begun =
            machine.take(Input::TakenIn(Box::new(TakenIn { command, ..TakenIn::default() })));
        assert_eq!(effects(&begun).0, [EffectId::Command]);
        let task = EffectId::Task(the_task("t-1"));
        let ended = machine.brought(task, Brought::Event(Ok(ExternalEvent::Completed)));
        assert!(told(&ended).is_empty(), "held");
        assert!(matches!(machine.advance().next, Next::Await), "the command awaited");
        let output = Ok(CommandOutput::private("Noted.").into());
        let done = machine.brought(EffectId::Command, Brought::CommandDone(output));
        assert!(matches!(done.next, Next::TakeIn), "then the rest of its batch");
        machine.take(Input::TakenIn(Box::default()));
        assert_eq!(told(&machine.advance()), ["TurnFinished"], "then what the task brought");
    }

    /// Issue 667: a request taken in as the run ends begins nothing: it is answered at once, with
    /// nothing as the channel stops, given up as the agent leaves.
    #[test]
    fn a_request_taken_in_as_the_run_ends_begins_nothing() {
        for (signal, end) in [(Signal::Stop, "TurnFinished"), (Signal::End, "TurnGivenUp")] {
            let body = AgentBody::detached();
            let line = ThreadId::line(body.runtime.channel_id());
            let mut state = AgentChannelState::default();
            state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
            let control = AgentControl::new(ExternalMachine::resuming(&state, line));
            let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
            machine.start(&[]);
            signalled(&mut machine, &control, signal.clone());
            let answered = machine.take(Input::TakenIn(asked()));
            assert!(effects(&answered).0.is_empty(), "nothing asked: {signal:?}");
            assert_eq!(told(&answered), ["ResponseStarted", end], "{signal:?}");
        }
    }

    /// Issue 591: what a follow brings of a task followed no longer - forgotten meanwhile - is not
    /// taken: its end was said already.
    #[test]
    fn what_a_task_followed_no_longer_brings_is_not_taken() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        going_on(&mut state, "t-1", line);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        machine.advance();
        let task = EffectId::Task(the_task("t-1"));
        let ended = machine.brought(task.clone(), Brought::Event(Ok(ExternalEvent::Completed)));
        assert_eq!(told(&ended), ["TurnFinished"]);
        let unknown = ExternalAgentError::UnknownTask { endpoint: "remote".to_string() };
        assert!(told(&machine.brought(task, Brought::Failed(unknown))).is_empty());
    }

    /// Issue 667: what could not be told costs the answer under way: at once, its message not sent,
    /// what the move started not started; once the remote agent has it, a message being sent.
    #[test]
    fn what_could_not_be_told_ends_the_answer_its_message_kept_as_given() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        let failed = machine.untold(anyhow!("refused")).expect("the answer pays");
        assert_eq!(told(&failed), ["TurnGivenUp", "StateChanged"], "its send never started");

        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        machine.advance();
        let failed = machine.untold(anyhow!("refused")).expect("the answer pays");
        assert!(told(&failed).is_empty(), "the send under way");
        let reached = machine.brought(EffectId::Answer(turn), Brought::Reached);
        assert!(reached.store, "what it was given kept as given");
        let ended = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert!(told(&ended).contains(&"TurnGivenUp"), "{:?}", told(&ended));
    }

    /// Issue 667: a cancel at the remote agent that what could not be told kept from starting is
    /// awaited by nothing: leaving, the run ends.
    #[test]
    fn a_cancel_that_never_began_is_awaited_by_nothing() {
        let body = AgentBody::detached();
        let line = ThreadId::line(body.runtime.channel_id());
        let mut state = AgentChannelState::default();
        state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
        let control = AgentControl::new(ExternalMachine::resuming(&state, line));
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        machine.brought(EffectId::Answer(turn), Brought::Reached);
        signalled(&mut machine, &control, Signal::Cancel(None));
        let broken = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert_eq!(effects(&broken).0, [EffectId::Cancel(the_task("t-1"))]);
        machine.untold(anyhow!("refused")).expect("the answer pays");
        signalled(&mut machine, &control, Signal::End);
        assert!(matches!(machine.advance().next, Next::Exit), "no cancel awaited that never began");
    }

    /// A machine over `state`, in its channel's line, the task `t-1` having asked back, with its
    /// control: what the tests of an answer start from.
    fn asked_back(body: &AgentBody, state: &mut AgentChannelState) -> (ThreadId, AgentControl) {
        let line = ThreadId::line(body.runtime.channel_id());
        state.remote.open(&the_task("t-1"), OpenTaskState::InputRequired);
        (line, AgentControl::new(ExternalMachine::resuming(state, line)))
    }

    /// Issue 667: what the move that sends the message started is what could not be told takes
    /// back, a signal taken between that move and its telling notwithstanding.
    #[test]
    fn a_signal_between_a_move_and_its_failed_telling_leaves_what_the_move_started() {
        let body = AgentBody::detached();
        let mut state = AgentChannelState::default();
        let (line, control) = asked_back(&body, &mut state);
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        machine.on_signal(Signal::Cancel(Some(ThreadId::new())));
        let failed = machine.untold(anyhow!("refused")).expect("the answer pays");
        assert_eq!(told(&failed), ["TurnGivenUp", "StateChanged"], "its send never started");
    }

    /// Issue 667: what could not be told while an answer was sent is the answer's alone: one
    /// whose send failed ends so, and the next one broken off ends as its signal says.
    #[test]
    fn what_could_not_be_told_of_an_answer_ends_with_it() {
        let body = AgentBody::detached();
        let mut state = AgentChannelState::default();
        let (line, control) = asked_back(&body, &mut state);
        let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
        machine.start(&[]);
        let turn = answering(&mut machine);
        gathered(&mut machine, turn);
        machine.advance();
        machine.untold(anyhow!("refused")).expect("the answer pays");
        let broke = ExternalAgentError::Connection {
            endpoint: "remote".to_string(),
            reason: "gone".to_string(),
        };
        let failed = machine.brought(EffectId::Answer(turn), Brought::Failed(broke));
        assert!(told(&failed).contains(&"TurnGivenUp"), "{:?}", told(&failed));
        let turn = answering(&mut machine);
        signalled(&mut machine, &control, Signal::Stop);
        let stopped = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
        assert!(told(&stopped).contains(&"TurnFinished"), "stopped: {:?}", told(&stopped));
    }

    /// Issue 667: of a cancel and a stop that come before the answer is broken off, the first
    /// decides, as for an agent run here: cancelled, its task is cancelled at the remote agent;
    /// stopped, it is kept with its task.
    #[test]
    fn of_a_cancel_and_a_stop_before_the_answer_is_broken_off_the_first_decides() {
        for (first, then, cancels) in [
            (Signal::Cancel(None), Signal::Stop, true),
            (Signal::Stop, Signal::Cancel(None), false),
        ] {
            let body = AgentBody::detached();
            let mut state = AgentChannelState::default();
            let (line, control) = asked_back(&body, &mut state);
            let mut machine = ExternalMachine::new(&body, None, &control, &mut state, line);
            machine.start(&[]);
            let turn = answering(&mut machine);
            gathered(&mut machine, turn);
            machine.brought(EffectId::Answer(turn), Brought::Reached);
            machine.on_signal(first.clone());
            machine.on_signal(then);
            let broken = machine.brought(EffectId::Answer(turn), Brought::Interrupted);
            let cancel = [EffectId::Cancel(the_task("t-1"))];
            match cancels {
                true => assert_eq!(effects(&broken).0, cancel, "{first:?} first"),
                false => {
                    assert!(effects(&broken).0.is_empty(), "{first:?} first");
                    assert!(!told(&broken).contains(&"TurnFinished"), "kept with its task");
                }
            }
        }
    }
}
