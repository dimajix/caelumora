//! The actor of an external agent (issue 179): an agent that runs elsewhere
//! and is reached through its personality's `ExternalAgent` component. It
//! has no turn, no tools, no transcript - the remote agent does all that.
//! What it does here is what every participant does: it is asked, it
//! answers, and it can be cancelled and stopped.
//!
//! It hears what the others say, as every participant does, and takes it in
//! as an agent run here does (issue 206): all of it into its history, with
//! its own answers; what it hears of what others said - their words
//! (`Message::as_heard`, issue 224) - as it passes its perceive processors,
//! into its transcript (issue 196). When it is
//! asked, it gives the remote agent the prompt parts its context provider
//! assembles that it was not given yet - the frame of what was said, such
//! as who is in the channel (issues 204, 214) - and its transcript - which then starts anew, so
//! that it holds what the remote agent has not heard yet, and what was
//! given in each call stays as a branch of it, the context of that call's
//! answer (issue 205) - and publishes what comes back. That is all that is
//! known of it, and all that is kept: in its `AgentChannelState`, as every
//! agent's, with what ties it to the remote side (`RemoteState`, issue
//! 206). What it reads beyond that, its prompt providers read, as for a
//! turn (`Situation`).
//!
//! Every request is a piece of work (`Work`), as a turn is (issues 211,
//! 212): done in the request's contexts, bound by the channel as it was
//! when it began, its answer classified as what it has seen - and given up
//! when the channel was lowered since.

mod exchange;
mod open_tasks;

use self::exchange::{answered, record, Answer, Asked, Ending, Exchange, Step, Taken};
use self::open_tasks::{OpenTasks, TaskStreams};
use super::body::AgentBody;
use super::run_control::{Aside, RunControl};
use crate::command::AgentCommand;
use crate::external::{ExternalAgent, ExternalAgentError, ExternalAgentResult, ExternalEvent};
use crate::message::PerceiveInProcessor;
use crate::prompt::external_context::EXTERNAL_CONTEXT_KIND;
use crate::prompt::ContextProvider;
use crate::telling::Telling;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use caelumora_api::actor::{Actor, Answering};
use caelumora_api::command::CommandProvider;
use caelumora_api::component::ComponentImpl;
use caelumora_api::logging::envelope_span;
use caelumora_api::model::ModelProfileProvider;
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{ActorDescription, ActorEvent, ActorId, ActorState, Envelope};
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::agent::RetryRefused;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::command::CommandDescription;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::context::{KnowledgeRef, PromptPart};
use caelumora_domain::external_agent::TaskId;
use caelumora_domain::history::Heard;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::text::shortened;
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::turn::GivenUpReason;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use futures::StreamExt;
use std::sync::Arc;
use tokio::time;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, trace, warn, Instrument};

#[derive(Debug)]
pub(crate) struct ExternalAgentActor {
    /// What it is in the channel, as every agent is (issue 355): who it is, in whose name it acts,
    /// its state there, how it hears, its commands - what they stage is in its transcript, given to
    /// the remote agent with its next call. Its context provider gives the remote agent what it is
    /// given besides what was said - the frame of it, such as who is in the channel (issues 204,
    /// 214) -, by default `external_context`.
    body: AgentBody,
    /// Where it stands and which of its turns run or are set aside, and what `cancel`, `stop` and
    /// `end` asked of it (issue 363): `Planning` while the remote agent works on an answer - a turn
    /// of its own, which `cancel` and `stop` end -, else `Idle`.
    control: RunControl,
    /// The remote agent: exactly one (issue 179).
    remote: ComponentImpl<dyn ExternalAgent>,
}

/// What a handling of an external agent's open tasks leaves its run loop to do, in this order: the
/// remote tasks to cancel, each in the authority of whoever began it and closed in its state
/// already, the state to store if it changed, then what it told (`carry_out_handled`). Unlike a
/// move of a machine (`shell::Moved`), whose effects start after what it told, the remote agent is
/// asked to cancel first, as the external agent did before its machine (issue 667).
#[derive(Default)]
struct Handled {
    cancel: Vec<(ActorId, TaskId)>,
    store: bool,
    told: Telling,
}

impl ExternalAgentActor {
    /// The facets it asks its components for (issue 337) - its commands
    /// through its body.
    pub(crate) const COMPONENT_FACETS: &[TypeKey] = &[
        TypeKey::of::<dyn ExternalAgent>(),
        TypeKey::of::<dyn ModelProfileProvider>(),
        TypeKey::of::<dyn PerceiveInProcessor>(),
        TypeKey::of::<dyn ContextProvider>(),
        TypeKey::of::<dyn CommandProvider<dyn AgentCommand>>(),
    ];

    /// The one thread it takes part in (`one_thread`), whose branch of its transcript all its work
    /// reads and extends (issue 602): its remote agent keeps one conversation, so an external agent
    /// keeps to one thread.
    fn thread(&self) -> ThreadId {
        one_thread(&*self.body.runtime)
    }

    /// The actor of the external agent of `actor_runtime` (issue 516), built from its
    /// personality, in its channel.
    ///
    /// # Errors
    /// If its personality provides no `ExternalAgent` - or more than one -
    /// or its answers, as the component classifies them, may not be
    /// published in the channel; whatever its state store reports.
    pub(crate) async fn new(actor_runtime: Arc<dyn ActorRuntime>) -> Result<Self> {
        let channel = actor_runtime.channel_id();
        let channel_classification = actor_runtime.channel_classification();
        // Its context provider is, unless it configures one, not a turn's.
        let defaults = ComponentConfig {
            component_nodes: vec![ComponentDescriptor::new(
                EXTERNAL_CONTEXT_KIND,
                EXTERNAL_CONTEXT_KIND,
            )],
        };
        // It resumes no answer: the remote agent's tasks are followed again
        // (`follow_open_tasks`), and it starts idle - it keeps no turn of its own in its state, and
        // never sleeps (issue 602).
        let resume = |_: &mut AgentChannelState| {};
        let (body, components) =
            AgentBody::build(Self::COMPONENT_FACETS, &defaults, actor_runtime, resume).await?;
        let remote = components.one::<dyn ExternalAgent>().await?;

        // Answers that may never enter the channel would each be dropped
        // there in silence: refused here instead, once - and once more with
        // every request, should the channel have been lowered since.
        let classification =
            remote.classification().unwrap_or_else(|| channel_classification.clone());
        // What it brings in itself - classified as its component declares,
        // else as the channel - has to enter the channel: asked here, and
        // before every exchange, as the channel may have been lowered since
        // (issue 212).
        if !body.runtime.may_publish(body.id(), &classification, &channel_classification) {
            return Err(anyhow!(
                "the answers of external agent {} are classified {}, which may not be published in channel {} ({})",
                body.agent_id(), classification, channel, channel_classification
            ));
        }

        let control = RunControl::resuming(&*body.state.lock().await);
        Ok(Self {
            // A change of a message it was given is told by a notice (issue 236).
            body: body.handing_over(tell),
            control,
            remote,
        })
    }

    /// The prompt parts its context provider assembles for `work` (issues 204, 214), with the
    /// knowledge they hold.
    ///
    /// # Errors
    /// If its context provider cannot assemble them.
    async fn context(
        &self,
        state: &AgentChannelState,
        work: &Work,
    ) -> Result<(Vec<PromptPart>, Vec<KnowledgeRef>)> {
        let situation = self.body.situation(work, self.thread(), state);
        self.body.current_context(&situation, state).await
    }

    /// Moves it to `state` and tells the users at once, if that is a move
    /// (issue 243): an answer begins and ends as it happens.
    async fn go_to(&self, state: ActorState, output: &dyn EventSender) {
        self.control.go_to(state);
        self.announce_state(output).await;
    }

    /// Tells the users where it stands, if it moved since it last told them (issue 243).
    async fn announce_state(&self, output: &dyn EventSender) {
        if let Some(now) = self.control.unannounced() {
            self.announce(now, output).await;
        }
    }

    /// Tells the users that it stands at `state` (issue 243) - in its own context
    /// (`AgentBody::standing_in`), in the thread of the turn it runs while a step of it does. Not
    /// sent is only logged.
    async fn announce(&self, state: ActorState, output: &dyn EventSender) {
        let running = state.in_turn() && self.control.state() == state;
        let in_turn = self.control.thread().filter(|_| running);
        let (own, changed) = self.body.standing_in(state, in_turn);
        if let Err(e) = own.send(changed, output).await {
            warn!("{:#}", e);
        }
    }

    /// Takes in `received` and everything queued behind it as an agent run here does (`take_in`,
    /// issues 196, 206, 222, 224): what it hears of what others said, as it passes its perceive
    /// processors, for the remote agent to be given when it is next asked; stored at once, so that
    /// a restart loses none of it. Returns the last request to respond, if any. A request to answer
    /// again is refused (issue 234): the remote agent keeps what it was given, and nothing here can
    /// take its answer back from it. A message it was given that was modified or taken back since
    /// is told to it by a notice (`tell`, issue 236). A command is carried out where it came
    /// (`carry_out`, issue 269), and then what follows it is taken in, what the inbox holds
    /// already.
    async fn hear(
        &self,
        state: &mut AgentChannelState,
        received: Envelope,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
    ) -> Option<Envelope> {
        let waiting = self.control.waiting_threads();
        let mut taken = self.body.take_in(state, received, rx, &waiting).await;
        while let Some(command) = taken.command.take() {
            self.carry_out(state, &command, output).await;
            let waiting = self.control.waiting_threads();
            let Some(next) = self.body.next_between_turns(rx, &waiting).await else { break };
            taken = taken.then(self.body.take_in(state, next, rx, &waiting).await);
        }
        let (request, retries) = (taken.request, taken.retries);
        self.body.store(state).await;
        let mut refused = Telling::default();
        self.body.refuse_retries(retries, RetryRefused::Elsewhere, &mut refused);
        if let Err(e) = refused.send(output).await {
            warn!("Agent {} cannot refuse a request to answer again: {:#}", self.body.id(), e);
        }
        request
    }

    /// Carries out the `CommandRequested` in `request` in a turn of its own
    /// (`AgentBody::begin_command`, `execute_command`, `end_command`), committed and stored before
    /// what it tells is sent. Idle, it is shown carrying it out meanwhile, told after it began, as
    /// an agent run here is, and is idle again after - told with its run loop's next step; else -
    /// only as it resumed from a state stored asleep, since it never sleeps - it is left where it
    /// stands.
    async fn carry_out(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        output: &dyn EventSender,
    ) {
        let mut telling = Telling::default();
        if self.body.begin_command(state, request, &mut telling) {
            telling.send(output).await.unwrap_or_else(|e| warn!("{:#}", e));
            let awake = self.control.state() == ActorState::Idle;
            if awake {
                self.go_to(ActorState::CarryingOutCommand, output).await;
            }
            let carried_out = self.body.execute_command(state, request).await;
            let staged = self.body.end_command(state, request, carried_out, &mut telling);
            if let Some(staged) = staged {
                staged.commit().await;
                self.body.store(state).await;
            }
            if awake {
                self.control.go_to(ActorState::Idle);
            }
        }
        telling.send(output).await.unwrap_or_else(|e| warn!("{:#}", e));
    }

    /// Answers the `ResponseRequested` in `request` (`Exchange`). Whatever happens, the answer ends
    /// here - published, deferred to its remote task that goes on (issue 591), or given up with
    /// `TurnGivenUp` -, or its channel stops and it ends with the remote task it waits for (issue
    /// 377); and the state is stored. An error ends the answer, never the actor. Published or
    /// deferred, it answered a request to respond that is the very next event in `rx` too, in its
    /// authority, which is dropped (`AgentBody::drop_answered`, issue 567), as by an agent run
    /// here.
    async fn respond(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        pending: &mut Vec<(String, PromptPart)>,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
    ) {
        let mut telling = Telling::default();
        let mut exchange = Exchange::begin(&self.body, request, self.thread(), &mut telling);
        // A turn of its own, whose token `cancel`, `stop` and `end` reach.
        self.control.begin_turn(self.thread(), exchange.work().turn_id);
        let token = self.control.token();
        self.go_to(ActorState::Planning, output).await;
        let ending = match telling.send(output).await {
            Ok(()) => self.exchange(state, &mut exchange, pending, &token, output).await,
            Err(e) => Err(e),
        };
        // Its answer deferred, the turn goes on in its task: set aside, so that a cancel reaches
        // it there - one asked since the exchange ended goes with it (issue 591).
        if matches!(ending, Ok(Ending::Deferred)) {
            self.control.set_aside(Aside::GoingOn);
        }
        if matches!(ending, Ok(Ending::Answered(_) | Ending::Deferred)) {
            self.body.drop_answered(state, self.thread(), request.context.initiator_id, rx).await;
        }
        self.body.store(state).await;
        let mut told = Telling::default();
        exchange.end(&self.body, ending, &mut told);
        told.send(output).await.unwrap_or_else(|e| warn!("{:#}", e));
        self.go_to(ActorState::Idle, output).await;
    }

    /// Gives the remote agent what it has not heard yet (`Exchange::ask`, `outbound`) and collects
    /// what comes back (`Exchange::take`), until the task ends, asks back, or `token` is
    /// cancelled. `pending` holds the prompt parts the remote agent has not been given yet.
    async fn exchange(
        &self,
        state: &mut AgentChannelState,
        exchange: &mut Exchange,
        pending: &mut Vec<(String, PromptPart)>,
        token: &CancellationToken,
        output: &dyn EventSender,
    ) -> Result<Ending> {
        let declared = self.remote.classification();
        let brings = declared.unwrap_or_else(|| exchange.work().classification.clone());
        let asking = match exchange.ask(&self.body, state, brings)? {
            Asked::Refused(reason) => return Ok(Ending::Failed(reason)),
            Asked::Asking(asking) => asking,
        };
        if let Some((initiator, task)) = &asking.cancel {
            self.cancel_remote(*initiator, task).await;
        }
        if asking.is_empty() {
            debug!("External agent {} has nothing new to give; nothing to ask", self.id());
            return Ok(Ending::Answered(None));
        }
        let (parts, knowledge) = self.context(state, exchange.work()).await?;
        let prompts = exchange.take_in_prompts(state, parts, knowledge, pending);
        let outbound = exchange.outbound(state, asking, &prompts);
        trace!("External agent {} is given {:?}", self.id(), outbound);
        let mut stream = self
            .remote
            .send(
                self.body.runtime.secrets(exchange.work().initiator()),
                state.remote.conversation.as_ref(),
                outbound,
            )
            .await?;
        // A send that failed sends it again with the next call.
        pending.clear();
        if exchange.sent(state, prompts) {
            self.body.store(state).await;
        }
        loop {
            let next = tokio::select! {
                biased;
                _ = token.cancelled() => {
                    if self.control.is_ending() && !self.control.has_left() {
                        return Ok(exchange.stopped(&self.body, state));
                    }
                    if let Some(task) = exchange.close_task(state) {
                        self.cancel_remote(exchange.work().initiator(), &task).await;
                    }
                    // Left meanwhile, too: nothing of it is published.
                    if self.control.has_left() {
                        return Ok(Ending::Left);
                    }
                    return Ok(exchange.cancelled(&self.body, state));
                }
                next = stream.next() => next,
            };
            let event = match next {
                Some(Ok(event)) => event,
                broken => {
                    match &broken {
                        Some(Err(e)) => warn!(
                            "External agent {}: the answer broke off before its task ended: {:#}",
                            self.id(),
                            e
                        ),
                        _ => warn!(
                            "External agent {}: the answer ended before its task did",
                            self.id()
                        ),
                    }
                    if let Some(deferred) = exchange.broke(state) {
                        return Ok(deferred);
                    }
                    match broken {
                        Some(Err(e)) => return Err(e.into()),
                        _ => break,
                    }
                }
            };
            let mut told = Telling::default();
            match exchange.take(&self.body, state, event, &mut told) {
                Taken::On => {}
                Taken::Begun => self.body.store(state).await,
                Taken::Ended => break,
                Taken::Failed(reason) => return Ok(Ending::Failed(reason)),
            }
            told.send(output).await?;
        }
        Ok(exchange.answered_so_far(&self.body, state))
    }

    /// Carries out what a handling of its open tasks left (`Handled`): the remote tasks to cancel,
    /// then the state stored if it changed, then what it told.
    async fn carry_out_handled(
        &self,
        state: &mut AgentChannelState,
        handled: Handled,
        output: &dyn EventSender,
    ) {
        let Handled { cancel, store, mut told } = handled;
        for (initiator, task) in cancel {
            self.cancel_remote(initiator, &task).await;
        }
        if store {
            self.body.store(state).await;
        }
        told.send(output).await.unwrap_or_else(|e| warn!("{:#}", e));
    }

    /// Re-attaches to every task left working that is not followed and is due to be
    /// (`OpenTasks`, `ExternalAgent::resume`), in the authority it is done with
    /// (`initiator_of`): after a restart, when the answer to a request ended before its task did,
    /// and again, after a pause that grows, when following it broke off or failed (issue 591). A
    /// task its remote agent does not know is given up as failed (`give_up_unknown`). A task that
    /// asked back waits for the next request instead. A task whose channel was lowered since it
    /// began is given up instead of followed (`give_up_task`). A task no longer working is
    /// followed no longer. Nothing is followed once the run is to end (issue 377): the answer its
    /// channel's stop ended is left to the next run.
    async fn follow_open_tasks(
        &self,
        state: &mut AgentChannelState,
        open: &mut OpenTasks,
        streams: &mut TaskStreams,
        output: &dyn EventSender,
    ) {
        let working: Vec<TaskId> = state.remote.working().cloned().collect();
        open.keep_working(&working);
        streams.keep_working(&working);
        if self.control.is_ending() {
            return;
        }
        for task in working {
            if !open.is_due(&task, Instant::now()) {
                continue;
            }
            let work = state.remote.work_of(&task);
            let mut handled = Handled::default();
            if self.give_up_lowered(state, &task, work.as_ref(), &mut handled) {
                self.carry_out_handled(state, handled, output).await;
                continue;
            }
            let secrets = self.body.runtime.secrets(self.initiator_of(state, &task));
            match self.remote.resume(secrets, &task).await {
                Ok(stream) => {
                    debug!("External agent {} follows its open task again", self.id());
                    open.follow(task.clone(), state.remote.unsaid_of(&task));
                    streams.follow(task, stream);
                }
                Err(ExternalAgentError::UnknownTask { .. }) => {
                    self.give_up_unknown(state, &task, open, streams, &mut handled);
                    self.carry_out_handled(state, handled, output).await;
                }
                Err(e) => {
                    warn!("External agent {} cannot follow its open task: {:#}", self.id(), e);
                    open.lost(&task, Instant::now());
                }
            }
        }
    }

    /// Keeps the turns its run control holds set aside as going on (`Aside::GoingOn`) in step with
    /// its open tasks in `state` (issue 591): the turn of each task that works, and no other - the
    /// one point where a task that ended, however it ended, stops being reached by a cancel, and
    /// one that works is, however it came to.
    fn keep_tasks_in_step(&self, state: &AgentChannelState) {
        let turns: Vec<(ThreadId, TurnId)> = state.remote.working_turns().collect();
        self.control.keep_going_on(&turns);
    }

    /// Ends the open tasks whose turns a cancel asked to end (issue 591,
    /// `RunControl::asked_aside`), set aside as their answers were deferred or as the run resumed
    /// them, each as a cancel of a request ends its task: the remote agent asked to cancel it, it
    /// is forgotten, and what came of it so far is said as the end of its turn - or given up,
    /// without a word of it, if its channel was lowered since it began (`give_up_lowered`). Only
    /// the tasks set aside when the cancel came: one begun later is not reached. Nothing once the
    /// run is to end: leaving cancels every task anyway, and a stop keeps them (issue 377).
    async fn cancel_asked_tasks(
        &self,
        state: &mut AgentChannelState,
        open: &mut OpenTasks,
        streams: &mut TaskStreams,
        output: &dyn EventSender,
    ) {
        while let Some((_, turn)) = self.control.asked_aside(Aside::GoingOn) {
            if self.control.is_ending() {
                return;
            }
            if let Some(task) = state.remote.working_as(turn).cloned() {
                info!("External agent {} {} cancels its open task", self.id(), self.name());
                let unsaid = state.remote.unsaid_of(&task);
                let answer = open.forget(&task).unwrap_or_else(|| Answer::after(unsaid));
                streams.cut(&task);
                let work = state.remote.work_of(&task);
                let mut handled = Handled::default();
                if !self.give_up_lowered(state, &task, work.as_ref(), &mut handled) {
                    let initiator = self.initiator_of(state, &task);
                    state.remote.close(&task);
                    handled.cancel.push((initiator, task));
                    self.speak(state, work, Ok(answer), &mut handled);
                }
                self.carry_out_handled(state, handled, output).await;
            }
            // Its turn is set aside no longer, the task ended or not found.
            self.keep_tasks_in_step(state);
        }
    }

    /// Gives up the open `task`, done as `work`, if its channel was lowered since the work began
    /// (`give_up_task`, issue 212); whether it did.
    fn give_up_lowered(
        &self,
        state: &mut AgentChannelState,
        task: &TaskId,
        work: Option<&Work>,
        handled: &mut Handled,
    ) -> bool {
        let Some((work, channel)) = work.and_then(|work| Some((work, self.body.lowered(work)?)))
        else {
            return false;
        };
        info!(
            "External agent {} {} gives up its open task: the channel was lowered to {}",
            self.id(),
            self.name(),
            channel
        );
        self.give_up_task(state, task, work, GivenUpReason::Lowered { channel }, handled);
        true
    }

    /// Gives up every open task as it leaves its channel, or as it starts again where its
    /// membership changed or ended since they began (issue 659): nobody waits for them any more. A
    /// working one as `give_up_task` gives it up (`GivenUpReason::Left`); one that asked back is
    /// cancelled alone, as its turn ended with the question, which was its answer. Each is carried
    /// out on its own, and the state stored once all are.
    async fn give_up_open_tasks(&self, state: &mut AgentChannelState, output: &dyn EventSender) {
        let working: Vec<TaskId> = state.remote.working().cloned().collect();
        let open: Vec<TaskId> = state.remote.open_tasks.iter().map(|t| t.task.clone()).collect();
        for task in open {
            let mut handled = Handled::default();
            match state.remote.work_of(&task).filter(|_| working.contains(&task)) {
                Some(work) => {
                    self.give_up_task(state, &task, &work, GivenUpReason::Left, &mut handled);
                }
                None => {
                    let initiator = self.initiator_of(state, &task);
                    state.remote.close(&task);
                    handled.cancel.push((initiator, task));
                }
            }
            self.carry_out_handled(state, handled, output).await;
        }
        self.body.store(state).await;
    }

    /// Brings its stored state in line, as it starts, with where its participant takes part now
    /// (issue 659), as an agent run here does (`AgentMachine::start`): where its membership ended
    /// or changed since what it stored began (`AgentBody::stale_threads`) - in the one thread it
    /// keeps to -, its parts are renewed (`AgentBody::renew`) and it gives up every open task.
    async fn reconcile(&self, state: &mut AgentChannelState, output: &dyn EventSender) {
        let stale = self.body.stale_threads(state).await;
        if stale.is_empty() {
            return;
        }
        self.body.renew(state, &stale);
        match state.remote.open_tasks.is_empty() {
            true => self.body.store(state).await,
            false => self.give_up_open_tasks(state, output).await,
        }
    }

    /// Gives up the open `task`, which its remote agent does not know (issue 591): followed no
    /// longer, forgotten and stored so, and its failure said as the turn of the request that began
    /// it (`speak`), so that whoever waits for its answer is not left waiting.
    fn give_up_unknown(
        &self,
        state: &mut AgentChannelState,
        task: &TaskId,
        open: &mut OpenTasks,
        streams: &mut TaskStreams,
        handled: &mut Handled,
    ) {
        info!(
            "External agent {} {} gives up its open task: its remote agent does not know it",
            self.id(),
            self.name()
        );
        let work = state.remote.work_of(task);
        state.remote.close(task);
        open.forget(task);
        streams.cut(task);
        let reason = "its remote agent no longer knows the task".to_string();
        self.speak(state, work, Err(reason), handled);
    }

    /// Takes in `event` of the followed `task` - `None` once its stream ends. When the task has
    /// ended or asks back, what came of it is said in the channel (`speak`). A stream that ends
    /// before its task does is followed again, after a pause (issue 591); one that tells that the
    /// remote agent does not know the task gives it up (`give_up_unknown`). A task followed no
    /// longer - closed meanwhile - says nothing more.
    fn on_followed(
        &self,
        state: &mut AgentChannelState,
        task: TaskId,
        event: Option<ExternalAgentResult<ExternalEvent>>,
        open: &mut OpenTasks,
        streams: &mut TaskStreams,
        handled: &mut Handled,
    ) {
        // Read before the task may be closed by what comes of it.
        let work = state.remote.work_of(&task);
        let Some(answer) = open.answer(&task) else { return };
        let outcome = match event {
            // It is known to be open and working, and nobody waits for its pieces: what it says is
            // said once it ends. Something of its work - not only where it stands - begins the
            // next pause anew.
            Some(Ok(event)) => {
                let of_its_work =
                    !matches!(event, ExternalEvent::Conversation(_) | ExternalEvent::Started(_));
                let step = answer.take(state, Some(&task), event);
                if of_its_work {
                    open.heard_of(&task);
                }
                match step {
                    Step::Continue | Step::Started(_) | Step::Partial(_) => return,
                    Step::Ended => Ok(()),
                    Step::Failed(reason) => Err(reason),
                }
            }
            Some(Err(ExternalAgentError::UnknownTask { .. })) => {
                self.give_up_unknown(state, &task, open, streams, handled);
                return;
            }
            // The task has not ended: nothing is said of it. What came so far waits for whatever
            // comes after, if anything.
            Some(Err(e)) => {
                warn!("External agent {}: following its open task failed: {:#}", self.id(), e);
                return;
            }
            // Ended with the task still open, as far as anyone knows: what came of it is dropped,
            // not said cut off - it is followed again after a pause, and said when it ends. A task
            // that ended or asks back is followed no longer.
            None => {
                if !answer.is_empty() {
                    warn!(
                        "External agent {}: the open task's stream ended before the task did",
                        self.id()
                    );
                }
                if state.remote.working().any(|working| *working == task) {
                    open.lost(&task, Instant::now());
                } else {
                    open.forget(&task);
                }
                streams.cut(&task);
                return;
            }
        };
        let answer = open.forget(&task).unwrap_or_default();
        streams.cut(&task);
        // Said now, if it asks back and stays open.
        state.remote.set_unsaid(&task, None);
        // Not said at all if its channel was lowered since it began.
        if !self.give_up_lowered(state, &task, work.as_ref(), handled) {
            self.speak(state, work, outcome.map(|()| answer), handled);
        }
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
    fn speak(
        &self,
        state: &mut AgentChannelState,
        work: Option<Work>,
        outcome: Result<Answer, String>,
        handled: &mut Handled,
    ) {
        let channel = self.body.runtime.channel_classification();
        let (answering, label) = match &work {
            Some(work) => (Answering::continuing(work), work.label()),
            None => (self.body.own(self.thread()), self.remote.classification().unwrap_or(channel)),
        };
        let events = match outcome {
            // A task nobody asked for is work of its own.
            Err(reason) => vec![ActorEvent::TurnGivenUp {
                turn_id: work.as_ref().map_or_else(TurnId::new, |w| w.turn_id),
                reason: GivenUpReason::Failed {
                    message: format!("{} could not finish: {reason}", self.name()),
                },
            }],
            // The turn of the request that began it ends with it - with nothing said if nothing
            // came -, so that whoever waits for its deferred answer is not left waiting (issue
            // 591). A task nobody asked for says nothing if it has nothing to say.
            Ok(answer) => {
                let message = record(&self.body, state, answer, label, work.as_ref());
                answered(work.as_ref().map(|w| w.turn_id), message)
            }
        };
        handled.store = true;
        for event in events {
            handled.told.tell(&answering, event);
        }
    }

    /// Gives up the open `task`, done as `work`, for `reason` - its channel lowered since it began
    /// (issue 212), or the agent leaving (issue 659): nothing of what came of it is said, the
    /// remote agent is asked to cancel it if it has not ended, it is forgotten and stored so, and
    /// the users are told in its context, as for a turn.
    fn give_up_task(
        &self,
        state: &mut AgentChannelState,
        task: &TaskId,
        work: &Work,
        reason: GivenUpReason,
        handled: &mut Handled,
    ) {
        if state.remote.work_of(task).is_some() {
            state.remote.close(task);
            handled.cancel.push((work.initiator(), task.clone()));
        }
        handled.store = true;
        let given_up = ActorEvent::TurnGivenUp { turn_id: work.turn_id, reason };
        handled.told.tell(&Answering::continuing(work), given_up);
    }

    /// Who began the request the open `task` answers - as a turn answers the initiator of its
    /// request (issue 211) - else, for a task stored before its request was kept, the agent itself.
    /// In whose name and with whose rights it is done the kernel decides (issue 516).
    fn initiator_of(&self, state: &AgentChannelState, task: &TaskId) -> ActorId {
        state.remote.work_of(task).map_or_else(|| self.id(), |work| work.initiator())
    }

    /// Asks the remote agent, for `initiator`, to cancel `task`, closed in the agent's state
    /// already: a cancel that does not get through leaves a task nobody waits for any more.
    async fn cancel_remote(&self, initiator: ActorId, task: &TaskId) {
        let secrets = self.body.runtime.secrets(initiator);
        if let Err(e) = self.remote.cancel(secrets, task).await {
            warn!("External agent {} cannot cancel its task: {:#}", self.id(), e);
        }
    }
}

/// The one thread an external agent takes part in (issue 602): it keeps to one, as its remote
/// agent keeps one conversation, as its kind is registered (`Threads::One`); its channel's line if,
/// gone, it takes part in none.
fn one_thread(runtime: &dyn ActorRuntime) -> ThreadId {
    runtime.threads().first().copied().unwrap_or_else(|| ThreadId::line(runtime.channel_id()))
}

/// Tells the remote agent of `change`, a modification or revocation the
/// transcript of `state` did not take (issue 236, handed over by `take_in`
/// where it came): of a message it was given - one the transcript holds on
/// a branch no head reaches, in the conversation the remote agent
/// keeps - by a notice (`notice`) appended to the transcript, to be given
/// with the next call as any message is; or, if a notice of the message
/// was not given yet, by modifying that one, so that it is told once, of
/// the message as it stands then. Nothing for a message never given or
/// taken back where it was given, or while the remote agent keeps no
/// conversation: then it is given everything anew. In its one thread (`one_thread`, issue 602).
///
/// What the remote agent was given of the message is read from the store
/// (`ActorRuntime::transcript_message`, issue 380): it lies on a branch no
/// head reaches any more, which the actor does not hold, and every branch
/// given is stored before the next change is taken in. A store that cannot
/// be read is logged, and nothing is told.
fn tell<'a>(
    runtime: &'a dyn ActorRuntime,
    state: &'a mut AgentChannelState,
    change: TranscriptEntry,
) -> BoxFuture<'a, ()> {
    Box::pin(async move {
        let Some(id) = change.changed().filter(|_| state.remote.conversation.is_some()) else {
            return;
        };
        match runtime.transcript_message(id).await {
            Ok(was) => give_notice(state, one_thread(runtime), change, was),
            Err(e) => warn!("External agent cannot read message {} as it was given, to tell of its change: {:#}", id, e),
        }
    })
}

/// Tells the remote agent of `state` in `thread` of `change` (`tell`), which
/// it was given the message of as `was` - `None`: never.
fn give_notice(
    state: &mut AgentChannelState,
    thread: ThreadId,
    change: TranscriptEntry,
    was: Option<Message>,
) {
    if state.remote.conversation.is_none() {
        return;
    }
    let (id, now, at) = match change {
        TranscriptEntry::Modified { message } => {
            (message.id, Some(message.clone()), message.timestamp)
        }
        TranscriptEntry::Revoked { message, at } => (message, None, at),
        _ => return,
    };
    let Some(was) = was.filter(|was| was.revoked.is_none()) else { return };
    let mut told = notice(&was, now.as_ref(), at);
    match state.transcript.messages(thread).into_iter().find(|m| m.notice_of == Some(id)) {
        Some(pending) => {
            told.id = pending.id;
            state.modify(told);
        }
        None => {
            state.transcript.push(thread, told);
        }
    }
}

/// How much of the message it tells of a notice names it by (issue 236).
const NOTICE_QUOTE: usize = 200;

/// The notice to the remote agent that the message it was given as `was`
/// reads as `now` from `at` on - `None`: was taken back then (issue 236). A
/// message of its own (`Message::notice_of`), in the name and role of the
/// message's sender, so that it is marked as every message is and names
/// nobody itself; it names the message by what it said, shortened, and is
/// classified as what it quotes and what it says together - without the
/// quote where the two have no audience in common. Worded so that it only
/// tells: the remote agent decides what to make of it, and a filter may
/// take an instruction to disregard something for an injection.
fn notice(was: &Message, now: Option<&Message>, at: DateTime<Utc>) -> Message {
    let said = was.content.as_deref().unwrap_or_default();
    let quoted = shortened(said, NOTICE_QUOTE, "…");
    let (content, classification) = match now {
        Some(now) => {
            let reads = now.content.as_deref().unwrap_or_default();
            match was.classification.join(&now.classification) {
                Some(both) => (
                    format!("[changed an earlier message \"{quoted}\"; it now reads:] {reads}"),
                    both,
                ),
                None => (
                    format!("[changed an earlier message; it now reads:] {reads}"),
                    now.classification.clone(),
                ),
            }
        }
        None => (
            format!("[took back an earlier message \"{quoted}\"; it no longer stands.]"),
            was.classification.clone(),
        ),
    };
    Message {
        id: MessageId::new(),
        timestamp: at,
        sender_id: was.sender_id,
        sender_name: was.sender_name.clone(),
        role: was.role,
        content: Some(content),
        notice_of: Some(was.id),
        ..Message::new(classification)
    }
}

#[async_trait]
impl Actor for ExternalAgentActor {
    fn id(&self) -> ActorId {
        self.body.id()
    }

    fn name(&self) -> Name {
        self.body.name()
    }

    fn describe(&self) -> ActorDescription {
        self.body.describe()
    }

    fn event_filter(&self) -> fn(&Envelope) -> bool {
        |event| {
            matches!(
                event.event,
                ActorEvent::ResponseRequested { .. }
                    | ActorEvent::GivenToRead { .. }
                    | ActorEvent::CompleteMessageGenerated(_)
                    | ActorEvent::MessageModified(_)
                    | ActorEvent::MessageRevoked { .. }
                    | ActorEvent::MessageReclassified { .. }
                    | ActorEvent::RetryRequested { .. }
                    | ActorEvent::CommandRequested { .. }
                    | ActorEvent::ParticipantJoined { .. }
                    | ActorEvent::ParticipantLeft { .. }
            )
        }
    }

    fn components(&self) -> ComponentConfig {
        self.body.components()
    }

    fn commands(&self) -> Vec<CommandDescription> {
        self.body.commands()
    }

    async fn heard(&self) -> Option<Heard> {
        Some(self.body.state.lock().await.heard.clone())
    }

    async fn run(
        &self,
        mut rx: Box<dyn EventReceiver>,
        output: Box<dyn EventSender>,
    ) -> Result<()> {
        let mut state = self
            .body
            .state
            .try_lock()
            .map_err(|_| anyhow!("ExternalAgentActor {} already running", self.id()))?;
        info!("ExternalAgentActor {} is starting", self.id());
        // Whoever watches already learns where it starts.
        self.announce(self.control.state(), &*output).await;
        // The open tasks it follows between requests, what came of them so far, and the streams it
        // follows them by. While it answers a request, what they send waits.
        let mut open = OpenTasks::default();
        let mut streams = TaskStreams::default();
        // The prompt parts the remote agent has not been given yet, by what tells them apart
        // (`part_key`), in the order they came: a part that changed, until a send that reaches the
        // remote agent gave it - also when its provider, telling only changes, has nothing new by
        // then.
        let mut pending = Vec::new();
        self.reconcile(&mut state, &*output).await;
        self.follow_open_tasks(&mut state, &mut open, &mut streams, &*output).await;
        loop {
            self.keep_tasks_in_step(&state);
            // What others said, a request to respond, an open task's news, a lost one due, or a
            // cancel of its tasks.
            let next_due = open.next_due();
            let due = time::sleep_until(next_due.unwrap_or_else(Instant::now));
            tokio::select! {
                () = self.control.ending() => break,
                received = rx.recv() => {
                    let Some(received) = received else { break };
                    // One answer to all that was queued, to the last request.
                    if let Some(request) =
                        self.hear(&mut state, received, &mut rx, &*output).await
                    {
                        let span = envelope_span(&request.context, request.event.kind());
                        self.respond(&mut state, &request, &mut pending, &mut rx, &*output)
                            .instrument(span)
                            .await;
                        self.follow_open_tasks(&mut state, &mut open, &mut streams, &*output).await;
                    }
                }
                Some((task, event)) = streams.next(), if streams.follows_any() => {
                    let mut handled = Handled::default();
                    self.on_followed(
                        &mut state,
                        task,
                        event,
                        &mut open,
                        &mut streams,
                        &mut handled,
                    );
                    self.carry_out_handled(&mut state, handled, &*output).await;
                }
                // A task lost is due to be followed again (issue 591).
                () = due, if next_due.is_some() => {
                    self.follow_open_tasks(&mut state, &mut open, &mut streams, &*output).await;
                }
                // A cancel asked the turn of an open task to end (issue 591).
                () = self.control.asked() => {
                    self.cancel_asked_tasks(&mut state, &mut open, &mut streams, &*output).await;
                }
            }
            // Where it stands now, if it moved without telling: after a
            // command, as an agent run here tells it.
            self.announce_state(&*output).await;
        }
        // Left the channel: nobody waits for its open tasks any more. A
        // channel that merely stops keeps them, to be followed again (issue
        // 377).
        if self.control.has_left() {
            self.give_up_open_tasks(&mut state, &*output).await;
        }
        info!("ExternalAgentActor {} has finished", self.id());
        Ok(())
    }

    fn state(&self) -> ActorState {
        self.control.state()
    }

    /// Ends its answer under way and the open tasks that work between requests - their turns set
    /// aside as going on (issue 591) -, in `thread` or in every one.
    fn cancel(&self, thread: Option<ThreadId>) -> bool {
        info!("Cancelling external agent {} {}", self.id(), self.name());
        self.control.cancel(thread)
    }

    fn stop(&self) {
        info!("Stopping external agent {} {}: its channel stops", self.id(), self.name());
        // The answer under way is left to its remote task, and `run` ends.
        self.control.stop();
    }

    fn end(&self) {
        info!("Stopping external agent {} {}: it left the channel", self.id(), self.name());
        // The answer under way ends too, and so does `run`.
        self.control.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageRole;
    use caelumora_domain::user::UserId;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::transcript::{TranscriptStore, Transcripts};
    use caelumora_store::StateStore;

    /// Issue 602: where it stands is announced in the thread of its turn while a step of it runs,
    /// and else in its channel's line, as what names no thread is.
    #[tokio::test]
    async fn where_it_stands_is_announced_in_its_turns_thread_else_in_the_line() {
        use crate::external::testing::ScriptedExternalAgent;
        use caelumora_kernel::transport::InMemoryEventSender;
        use tokio::sync::mpsc;
        let there = ThreadId::new();
        let actor = ExternalAgentActor {
            body: AgentBody::detached(Vec::new()).taking_part_also_in(there),
            control: RunControl::resuming(&AgentChannelState::default()),
            remote: ComponentImpl {
                id: "remote".to_string(),
                fail_policy: Default::default(),
                facet: Arc::new(ScriptedExternalAgent::answering(Vec::new())),
            },
        };
        let (tx, mut rx) = mpsc::channel(8);
        let output = InMemoryEventSender::new(tx);
        actor.control.begin_turn(there, TurnId::new());
        actor.go_to(ActorState::Planning, &output).await;
        actor.go_to(ActorState::Idle, &output).await;

        let line = ThreadId::line(actor.body.runtime.channel_id());
        let mut told = Vec::new();
        while let Ok(envelope) = rx.try_recv() {
            told.push(envelope.context.thread_id);
        }
        assert_eq!(told, [there, line], "in its turn's thread, then in the line");
    }

    fn said(sender: ActorId, name: &str, text: &str) -> Message {
        Message {
            content: Some(text.to_string()),
            sender_id: sender,
            sender_name: name.to_string(),
            ..make_message(MessageId::new())
        }
    }

    /// Tells of `change` as `tell` does, reading what the remote agent was
    /// given of the message from `store`, which `state` is put into first,
    /// as the actor stores it before it takes a change in.
    async fn tell_from(
        store: &Arc<MemoryStore>,
        state: &mut AgentChannelState,
        change: TranscriptEntry,
    ) {
        let agent = AgentId::default();
        let channel = ChannelId::default();
        let states: &dyn StateStore = &**store;
        states.put((agent, channel), state).await.expect("put");
        state.keep_window();
        let transcripts = Transcripts::over(Arc::<MemoryStore>::clone(store));
        let was = match change.changed() {
            Some(id) => transcripts.message(agent, channel, id).await.expect("read"),
            None => None,
        };
        give_notice(state, ThreadId::default(), change, was);
    }

    #[tokio::test]
    async fn a_change_of_a_message_given_is_told_by_a_notice_once_until_it_is_given() {
        use caelumora_domain::external_agent::ConversationId;
        let alice = ActorId::User(UserId::new());
        let (first, second) = (said(alice, "alice", "first"), said(alice, "alice", "second"));
        let at = Utc::now();
        let modified = |text: &str| TranscriptEntry::Modified {
            message: Message { content: Some(text.to_string()), timestamp: at, ..first.clone() },
        };
        let told = |state: &AgentChannelState| {
            state
                .transcript
                .messages(ThreadId::default())
                .into_iter()
                .map(|m| (m.notice_of, m.content.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        let store = Arc::new(MemoryStore::new());
        let mut state = AgentChannelState::default();
        state.transcript.extend(ThreadId::default(), vec![first.clone(), second.clone()]);
        state.transcript.start_anew(ThreadId::default());

        tell_from(&store, &mut state, modified("first, corrected")).await;
        assert!(
            state.transcript.messages(ThreadId::default()).is_empty(),
            "no conversation that holds it: nothing to tell"
        );

        state.remote.conversation = Some(ConversationId("c-1".to_string()));
        for change in [
            modified("first, corrected"),
            TranscriptEntry::Revoked { message: second.id, at },
            modified("first, corrected again"),
            TranscriptEntry::Revoked { message: MessageId::new(), at },
        ] {
            tell_from(&store, &mut state, change).await;
        }
        assert_eq!(
            told(&state),
            [
                (
                    Some(first.id),
                    "[changed an earlier message \"first\"; it now reads:] first, corrected again"
                        .to_string()
                ),
                (
                    Some(second.id),
                    "[took back an earlier message \"second\"; it no longer stands.]".to_string()
                ),
            ],
            "each once, where it was first told, as it stands; nothing of what it never held"
        );
        let notice = &state.transcript.messages(ThreadId::default())[0];
        assert_ne!(notice.id, first.id, "an id of its own");
        assert_eq!(
            (notice.sender_id, notice.role, notice.sender_name.as_str()),
            (alice, MessageRole::User, "alice"),
            "in the name of the message's sender"
        );

        state.transcript.start_anew(ThreadId::default());
        tell_from(&store, &mut state, modified("once more")).await;
        assert_eq!(
            told(&state),
            [(
                Some(first.id),
                "[changed an earlier message \"first\"; it now reads:] once more".to_string()
            )],
            "after a call, a notice of its own, naming it as it was first given"
        );

        let mut revoked = AgentChannelState::default();
        revoked.remote.conversation = Some(ConversationId("c-1".to_string()));
        revoked.transcript.push(ThreadId::default(), first.clone());
        revoked.record_change(TranscriptEntry::Revoked { message: first.id, at });
        revoked.transcript.start_anew(ThreadId::default());
        tell_from(&Arc::new(MemoryStore::new()), &mut revoked, modified("again")).await;
        assert!(
            revoked.transcript.messages(ThreadId::default()).is_empty(),
            "taken back where it was given"
        );
    }

    #[test]
    fn a_notice_names_the_message_by_what_it_said_shortened_and_is_classified_as_both() {
        use caelumora_domain::confidentiality::{Compartment, Confidentiality};
        let alice = ActorId::User(UserId::new());
        let at = Utc::now();
        let long = said(alice, "alice", &"ä".repeat(NOTICE_QUOTE + 1));
        let told = notice(&long, None, at).content.unwrap_or_default();
        assert!(told.contains(&format!("\"{}…\"", "ä".repeat(NOTICE_QUOTE))), "{told}");

        let hello = said(alice, "alice", "hello");
        let confidential = Classification::general(Confidentiality::Confidential);
        let raised = Message { classification: confidential.clone(), ..hello.clone() };
        assert_eq!(
            notice(&hello, Some(&raised), at).classification,
            confidential,
            "what it says and what it quotes"
        );
        let of = |compartment: &str| {
            Classification::new(Confidentiality::Internal, [Compartment::new(compartment)])
                .expect("a classification")
        };
        let was = Message { classification: of("hr"), ..hello.clone() };
        let now = Message { classification: of("sales"), ..hello };
        let apart = notice(&was, Some(&now), at);
        assert_eq!(
            (apart.content.as_deref(), apart.classification),
            (Some("[changed an earlier message; it now reads:] hello"), of("sales")),
            "no audience in common: without the quote"
        );
    }
}
