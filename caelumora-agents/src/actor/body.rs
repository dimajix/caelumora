//! The body of an agent in one channel (issue 355): what an agent is there and what it works with,
//! alike for both kinds of agent - the `AgentActor`, whose mind is a model run here, and the
//! `ExternalAgentActor`, whose mind runs elsewhere. Who the agent is in the channel and the runtime
//! it asks the kernel through - which builds in whose name it acts (issue 516) -, what it holds of
//! the channel (its `AgentChannelState`) and the way to the turn under way in a thread, the work,
//! context and telling it acts with, how it takes in what it hears there (its `Intake`), the
//! commands it carries out itself (`commands`). Where each stands its machine derives, an agent
//! run here's (`AgentMachine`) and an external agent's (`ExternalMachine`, issue 667). What the two
//! minds do with it is their actors'.

use super::intake::{HandOver, Intake};
use crate::command::AgentCommand;
use crate::message::PerceiveInProcessor;
use crate::prompt::ContextProvider;
use crate::situation::Situation;
use crate::telling::Telling;
use crate::turn::TurnUnderWay;
use anyhow::{anyhow, Context, Result};
use caelumora_api::actor::Answering;
use caelumora_api::command::CommandProvider;
use caelumora_api::command::CommandSet;
use caelumora_api::component::ComponentContainer;
use caelumora_api::component::ComponentImpl;
use caelumora_api::model::ModelProfileProvider;
use caelumora_api::runtime::{ActorRuntime, WorkRuntime};
use caelumora_domain::actor::{
    ActorDescription, ActorEvent, ActorId, ActorState, Envelope, RetryTarget,
};
use caelumora_domain::agent::{AgentChannelState, AgentId, RetryRefused};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, ModelProfile, PromptPart};
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::Work;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{info, warn};

/// The body of one agent in one channel (issue 355): its runtime, its state in the channel, its
/// intake, the component that frames what it is given, and its commands.
#[derive(Debug)]
pub(super) struct AgentBody {
    /// What it asks the kernel through (issue 516): who the agent and its personality are as they
    /// are now - how it is introduced, who sees its reasoning (issue 406) -, its state in its
    /// channel, and what it asks of its channel and of the system services bound to its work.
    /// Its components stay as they were built from its personality.
    pub(super) runtime: Arc<dyn ActorRuntime>,
    /// How it takes in what reaches it, by the threads it follows.
    pub(super) intake: Intake,
    /// What frames what its mind is given (issues 98, 204, 214): exactly one.
    context_provider: ComponentImpl<dyn ContextProvider>,
    /// The commands it carries out itself (issue 269), from its
    /// personality's components; who may see and ask for them is the
    /// channel's to decide (issue 516).
    pub(super) commands: CommandSet<dyn AgentCommand>,
    /// How its model is given its context, kept with every turn of it - its
    /// model's, or its remote agent's (`ModelProfileProvider`).
    pub(super) profile: ModelProfile,
    /// What it was built from, the component bundles it includes resolved
    /// (issue 270).
    built_from: ComponentConfig,
    /// Its state in this channel, held by its actor's run for as long as it
    /// runs.
    pub(super) state: Mutex<AgentChannelState>,
}

impl AgentBody {
    /// The body of the agent of `runtime` in its channel, as its personality makes it, and the
    /// components it was built with - those `facets` asks for (issue 337), with the components of
    /// `defaults` as the defaults of the singles they provide - for its actor to take its own from.
    /// Its state in the channel is made fit to run from by `resume`, as its actor resumes. It hands
    /// nothing over (`handing_over`).
    ///
    /// # Errors
    /// If its components cannot be built, two of them provide the same command, or its state
    /// cannot be loaded.
    pub(super) async fn build(
        facets: &[TypeKey],
        defaults: &ComponentConfig,
        runtime: Arc<dyn ActorRuntime>,
        resume: impl FnOnce(&mut AgentChannelState),
    ) -> Result<(Self, ComponentContainer)> {
        // Its components get nothing of its runtime (issue 128); what they read of the session they
        // read through their work (issue 163). They are built in its name as the kernel holds it
        // (issue 516).
        let components =
            runtime.build_components(&runtime.personality().components, defaults, facets).await?;
        let perceive_in_processors = components.get_all::<dyn PerceiveInProcessor>()?;
        let context_provider = components.one::<dyn ContextProvider>().await?;
        let profile = components.one::<dyn ModelProfileProvider>().await?.profile();
        let commands =
            CommandSet::new(components.get_all::<dyn CommandProvider<dyn AgentCommand>>()?)?;
        let mut state = runtime.load_channel_state().await?;
        resume(&mut state);
        let body = Self {
            intake: Intake::new(Arc::clone(&runtime), perceive_in_processors),
            runtime,
            context_provider,
            commands,
            profile,
            built_from: components.components(),
            state: Mutex::new(state),
        };
        Ok((body, components))
    }

    /// This body, handing a change its transcript did not take to
    /// `hand_over` (issue 236).
    pub(super) fn handing_over(self, hand_over: HandOver) -> Self {
        Self { intake: self.intake.handing_over(hand_over), ..self }
    }

    /// The agent's id.
    pub(super) fn agent_id(&self) -> AgentId {
        self.runtime.agent().id
    }

    /// The agent as an actor.
    pub(super) fn id(&self) -> ActorId {
        self.runtime.actor_id()
    }

    /// The agent's name as it is now.
    pub(super) fn name(&self) -> Name {
        self.runtime.agent().name.name.clone()
    }

    /// The agent's name as it is now, with its scope, as the channel knows it.
    pub(super) fn scoped_name(&self) -> String {
        self.runtime.agent().name.to_string()
    }

    /// What of it is public in its channel (issue 403): its name as it is
    /// now, introduced as its personality says now.
    pub(super) fn describe(&self) -> ActorDescription {
        ActorDescription {
            id: self.id(),
            name: self.name(),
            introduction: self.runtime.personality().introduction.clone(),
        }
    }

    /// What it was built from, the component bundles it includes resolved
    /// (issue 270).
    pub(super) fn components(&self) -> ComponentConfig {
        self.built_from.clone()
    }

    /// The turn under way in `thread` of `state`, as its steps work with it; `None` between turns
    /// there.
    pub(super) fn turn<'s>(
        &self,
        state: &'s mut AgentChannelState,
        thread: ThreadId,
    ) -> Option<TurnUnderWay<'s>> {
        TurnUnderWay::of(state, thread, Arc::clone(&self.runtime))
    }

    /// The turn under way in `thread` of `state` - the thread of the turn the agent works on -, for
    /// a step of it. Without one - a step of a turn is stored with the turn
    /// (`TurnState::standing`) - the step fails as a turn's step does.
    pub(super) fn turn_under_way<'s>(
        &self,
        state: &'s mut AgentChannelState,
        thread: Option<ThreadId>,
    ) -> Result<TurnUnderWay<'s>> {
        let thread = thread.ok_or_else(|| anyhow!("Agent {} works on no turn", self.id()))?;
        self.turn(state, thread).ok_or_else(|| {
            anyhow!("Agent {} has no turn under way in thread {}", self.id(), thread)
        })
    }

    /// The channel's classification as it is now, if `work` - begun under another - may no longer
    /// flow into it (`WorkRuntime::may_publish`, in the work's name, as its tools' results are
    /// admitted): once the channel was lowered below the classification the work began with
    /// (issues 141, 212); `None` while it flows.
    pub(super) fn lowered(&self, work: &Work) -> Option<Classification> {
        let channel = self.runtime.channel_classification();
        let flows = self.runtime.work(work).may_publish(&work.classification, &channel);
        (!flows).then_some(channel)
    }

    /// The context `request` is answered in, continued in the agent's name
    /// (`Answering::to`), and the work that answers it:
    /// asked for as the request says (issue 439), bound by the channel as it
    /// is now - its classification (issue 212), and its session's time zone
    /// the times of messages are given in (issue 424). How its model is
    /// given its context is the answerer's to add (`Work::given_as`).
    pub(super) fn work_for(&self, request: &Envelope) -> (Answering, Work) {
        let answering = Answering::to(request, self.id(), self.name());
        let work = Work::new(
            answering.event_context.clone(),
            request.event.request_reason(),
            self.runtime.channel_classification(),
            self.runtime.session_time_zone(),
        );
        (answering, work)
    }

    /// Begins carrying out the person's call `request` asks for (`CommandRequested`, issue 645) in
    /// a turn of its own on `state` (`AgentChannelState::begin_call_turn`), in the thread of the
    /// request, in its context continued in the agent's name (`work_for`): its owner's rights, the
    /// person its initiator - the request the work answers being what the kernel checks the call
    /// against. Told begun as every turn is (`ResponseStarted`); the call is made and admitted as
    /// its first step (`ToolExecutor::invoked`). Returns its thread and the person who asked;
    /// `None`, and nothing begun, for a request of anyone but a person, which the channel admits
    /// from none.
    pub(super) fn begin_call(
        &self,
        state: &mut AgentChannelState,
        request: &Envelope,
        telling: &mut Telling,
    ) -> Option<(ThreadId, UserId)> {
        let ActorId::User(by) = request.context.sender_id else {
            warn!(
                "Agent {} was asked for a call by {}, who is no person",
                self.id(),
                request.context.sender_id
            );
            return None;
        };
        let (_, work) = self.work_for(request);
        let thread = request.context.thread_id;
        let turn_id = state.begin_call_turn(thread, work.given_as(self.profile));
        if let Some(turn) = self.turn(state, thread) {
            turn.tell(ActorEvent::ResponseStarted { turn_id }, telling);
        }
        Some((thread, by))
    }

    /// The situation of `work`, served as `work_runtime` (`ActorRuntime::work`), on the branch of
    /// `thread`, as the agent's components read it, with the tools it was offered as its `state` in
    /// the channel keeps them - for work that is no turn of `state`, as an external agent's answer
    /// is.
    pub(super) fn situation<'a>(
        &'a self,
        work: &'a Work,
        work_runtime: &'a dyn WorkRuntime,
        thread: ThreadId,
        state: &'a AgentChannelState,
    ) -> Situation<'a> {
        let tool_sets = state.tool_sets(work);
        Situation::new(work, work_runtime, thread, tool_sets, &*self.runtime)
    }

    /// The prompt parts and the knowledge they hold that its context provider assembles for
    /// `situation` from `state`, whatever its fail policy: without a context there is nothing to
    /// give the mind. Parts that may be left out are the prompt providers', each by its own policy.
    ///
    /// # Errors
    /// If the context provider cannot assemble them.
    pub(super) async fn current_context(
        &self,
        situation: &Situation<'_>,
        state: &AgentChannelState,
    ) -> Result<(Vec<PromptPart>, Vec<KnowledgeRef>)> {
        self.context_provider.current_context(situation, state).await.with_context(|| {
            format!("component '{}' could not assemble the context", self.context_provider.id)
        })
    }

    /// The threads of its state whose memberships ended or changed since what it stored there began
    /// (issue 659), each with its participant's membership there now - none if it was let go from
    /// it -: what it brings in line as it starts, comparing its state with where its participant
    /// takes part now (`ActorRuntime::memberships`, `AgentChannelState::stale_threads`). Nothing if
    /// that cannot be read, or if it takes part nowhere by the history while its channel runs it -
    /// the history and the channel's document disagree then -, which is logged, as what it finds.
    pub(super) async fn stale_threads(
        &self,
        state: &AgentChannelState,
    ) -> Vec<(ThreadId, Option<Position>)> {
        let now = match self.runtime.memberships().await {
            Ok(now) if !now.is_empty() => now,
            Ok(_) => {
                warn!("Agent {} takes part nowhere by its channel's history", self.id());
                return Vec::new();
            }
            Err(e) => {
                warn!("Agent {} cannot read where it takes part: {:#}", self.id(), e);
                return Vec::new();
            }
        };
        let stale = state.stale_threads(&now);
        if !stale.is_empty() {
            info!("Agent {} takes part elsewhere than it stored: {:?}", self.id(), stale);
        }
        stale
    }

    /// Renews its parts of the `stale` threads in `state` (issue 659), what was under way there
    /// given up before, as taking in the leave or the join it missed would have: a thread it was
    /// let go from it leaves (`AgentChannelState::leave_thread`); in another membership its part
    /// keeps its branch and belongs to the new one (`AgentChannelState::join_thread`).
    pub(super) fn renew(
        &self,
        state: &mut AgentChannelState,
        stale: &[(ThreadId, Option<Position>)],
    ) {
        for (thread, now) in stale.iter().copied() {
            match now {
                Some(now) => state.join_thread(thread, None, Some(now)),
                None => state.leave_thread(thread),
            }
        }
    }

    /// Stores its `state` in the channel - whether it sleeps too, its own as a whole (issue 602);
    /// where a turn stands it keeps itself (`TurnState::standing`). A failure is logged: the actor
    /// carries on with the state in memory.
    pub(super) async fn store(&self, state: &mut AgentChannelState) {
        if let Err(e) = self.runtime.store_channel_state(state).await {
            warn!(
                "Agent {} cannot store its state in channel {}: {:#}",
                self.agent_id(),
                self.runtime.channel_id(),
                e
            );
        }
    }

    /// What tells that the agent stands at `state` (`ActorEvent::StateChanged`, issue 243), and
    /// its own context to tell it in (`own`): in the thread of the turn `in_turn` it works on, else
    /// in its channel's line, as the channel names what is of no thread (issue 602) - the state is
    /// the agent's, not a turn's.
    pub(super) fn standing_in(
        &self,
        state: ActorState,
        in_turn: Option<ThreadId>,
    ) -> (Answering, ActorEvent) {
        let thread = in_turn.unwrap_or_else(|| ThreadId::line(self.runtime.channel_id()));
        (self.own(thread), ActorEvent::StateChanged(state))
    }

    /// Tells its channel what the agent recorded since it last did - what it was given to read,
    /// where it stopped reading a part given, a compaction of its context (issues 417, 537) -, in
    /// its own context, each in the thread whose branch it was recorded on (issue 602), for the
    /// channel's history to hold what it saw where it saw it. Not sent is only logged: the
    /// transcript holds it.
    pub(super) fn tell_recorded(&self, state: &mut AgentChannelState, telling: &mut Telling) {
        let told = state.take_told();
        // What was recorded on one branch after another shares a span, as all of it did with one
        // thread.
        for run in told.chunk_by(|(one, _), (other, _)| one == other) {
            let Some((thread, _)) = run.first() else { continue };
            let answering = self.own(*thread);
            for (_, event) in run {
                telling.tell(&answering, event.clone());
            }
        }
    }

    /// The context the agent speaks in of itself in `thread`, nobody having asked: in its channel,
    /// its own initiator (`Answering::own`).
    pub(super) fn own(&self, thread: ThreadId) -> Answering {
        let runtime = &self.runtime;
        let (session, channel) = (runtime.session_id(), runtime.channel_id());
        Answering::own(session, channel, thread, self.id(), self.name())
    }
}

impl AgentBody {
    /// Tells whoever asked each of `retries` that the agent does not answer again, for `reason`
    /// (issue 234) - in the context of each request, as an answer to it, in the agent's name and
    /// with its rights.
    pub(super) fn refuse_retries(
        &self,
        retries: Vec<Envelope>,
        reason: RetryRefused,
        telling: &mut Telling,
    ) {
        let (own, name) = (self.id(), self.name());
        for retry in retries {
            let Some(target) = retry_target(&retry) else { continue };
            let answering = Answering::to(&retry, own, name.to_string());
            telling.tell(&answering, ActorEvent::RetryRefused { target, reason });
        }
    }
}

/// What the request to answer again in `retry` is about (issue 235);
/// `None` for any other event.
pub(super) fn retry_target(retry: &Envelope) -> Option<RetryTarget> {
    match retry.event {
        ActorEvent::RetryRequested { target, .. } => Some(target),
        _ => None,
    }
}

/// Where an agent last told it stands (`ActorEvent::StateChanged`, issue 243), as long as it was
/// published standing nowhere else since (`AgentControl::publish`): nothing before its first move,
/// and forgotten once it was published standing elsewhere while that was held back - which a
/// reader of `Turns::state` may have seen, and the next telling corrects. For every agent's
/// machine.
#[derive(Default)]
pub(super) struct Told(Option<ActorState>);

impl Told {
    /// Tells `standing` into `telling` as `body` tells it (`AgentBody::standing_in`) - in the
    /// thread `in_turn`, else in the line -, if it moved since it was last told or published.
    pub(super) fn tell(
        &mut self,
        body: &AgentBody,
        standing: ActorState,
        in_turn: Option<ThreadId>,
        telling: &mut Telling,
    ) {
        if self.0 == Some(standing) {
            return;
        }
        self.0 = Some(standing);
        let (own, changed) = body.standing_in(standing, in_turn);
        telling.tell(&own, changed);
    }

    /// It was published standing at `standing`: as told, or to be told next.
    pub(super) fn published(&mut self, standing: ActorState) {
        if self.0 != Some(standing) {
            self.0 = None;
        }
    }
}

#[cfg(test)]
mod testing {
    use super::*;
    use crate::command::AgentCommandOutput;
    use crate::prompt::external_context::ExternalContextProvider;
    use crate::testing::detached_actor_runtime;
    use crate::turn::Turn;
    use caelumora_api::command::CommandResult;
    use caelumora_api::operation::Operation;
    use caelumora_domain::agent::Branch;
    use caelumora_domain::command::CommandOutput;
    use caelumora_domain::operation::OperationDescription;
    use caelumora_domain::value::operation_name::OperationName;
    use serde_json::Value;

    /// A command that notes nothing, carried out as `/note` (issue 269).
    #[derive(Debug)]
    struct Noting(OperationDescription);

    impl Operation for Noting {
        fn description(&self) -> &OperationDescription {
            &self.0
        }
    }

    #[async_trait::async_trait]
    impl AgentCommand for Noting {
        async fn execute(
            &self,
            _: &Value,
            _: &Turn<'_>,
            _: &Branch<'_>,
        ) -> CommandResult<AgentCommandOutput> {
            Ok(CommandOutput::private("Noted.").into())
        }
    }

    /// What the tests make of an agent's body past its own API.
    impl AgentBody {
        /// The body of an agent in a channel outside a session: for the tests of the body and of
        /// the machines.
        pub(in crate::actor) fn detached() -> Self {
            let runtime = detached_actor_runtime(AgentId::new());
            Self {
                intake: Intake::new(Arc::clone(&runtime), Vec::new()),
                runtime,
                context_provider: ComponentImpl {
                    id: "context".to_string(),
                    fail_policy: Default::default(),
                    facet: Arc::new(ExternalContextProvider { prompt_providers: Vec::new() }),
                },
                commands: CommandSet::empty(),
                profile: ModelProfile::default(),
                built_from: ComponentConfig::default(),
                state: Mutex::new(AgentChannelState::default()),
            }
        }

        /// This body, carrying out `commands` (issue 269).
        pub(in crate::actor) fn commanding(self, commands: Vec<Arc<dyn AgentCommand>>) -> Self {
            let commands = CommandSet::of("the test", commands).expect("no two collide");
            Self { commands, ..self }
        }

        /// This body, carrying out `/note`, which notes nothing (issue 269).
        pub(in crate::actor) fn noting(self) -> Self {
            let description = OperationDescription {
                summary: Some("Notes.".to_string()),
                ..OperationDescription::new(OperationName::fixed("note"))
            };
            self.commanding(vec![Arc::new(Noting(description))])
        }

        /// This body, its agent taking part in `thread` as well as in its line (issue 602), with a
        /// runtime of its own.
        pub(in crate::actor) fn taking_part_also_in(self, thread: ThreadId) -> Self {
            let intake = self.intake.taking_part_also_in(thread);
            Self { runtime: intake.runtime(), intake, ..self }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::chain::Position;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::value::time_zone::TimeZone;
    use caelumora_kernel::transport::InMemoryEventSender;
    use chrono::Utc;
    use tokio::sync::mpsc;

    /// Issue 602: what the agent recorded is told in the thread of the branch it was recorded on,
    /// what was recorded on one branch after another in one span.
    #[tokio::test]
    async fn what_it_recorded_is_told_in_the_thread_of_its_branch() {
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let body = AgentBody::detached().taking_part_also_in(there);
        let mut state = AgentChannelState::default();
        let withdrawn =
            |_| ActorEvent::MessageWithdrawn { message: MessageId::new(), at: Utc::now() };
        state.to_tell = vec![(joined, withdrawn(1)), (joined, withdrawn(2)), (there, withdrawn(3))];
        let (tx, mut rx) = mpsc::channel(8);
        let mut recorded = Telling::default();
        body.tell_recorded(&mut state, &mut recorded);
        recorded.send(&InMemoryEventSender::new(tx)).await.unwrap();

        let mut told = Vec::new();
        while let Ok(envelope) = rx.try_recv() {
            told.push((envelope.context.thread_id, envelope.context.span_id));
        }
        let threads: Vec<_> = told.iter().map(|(thread, _)| *thread).collect();
        assert_eq!(threads, [joined, joined, there], "each in its thread, in order");
        assert_eq!(told[0].1, told[1].1, "one branch's in one span");
        assert_ne!(told[1].1, told[2].1, "another's in a span of its own");
        assert!(state.to_tell.is_empty(), "taken");
    }

    /// Issue 602: where an agent stands is told in the thread of the turn it works on, and else in
    /// its channel's line, as what names no thread is - in its own context.
    #[test]
    fn where_it_stands_is_told_in_its_turns_thread_else_in_the_line() {
        let there = ThreadId::new();
        let body = AgentBody::detached().taking_part_also_in(there);
        let (own, told) = body.standing_in(ActorState::Planning, Some(there));
        assert!(matches!(told, ActorEvent::StateChanged(ActorState::Planning)));
        assert_eq!(own.event_context.thread_id, there, "in its turn's thread");
        assert_eq!(own.event_context.sender_id, body.id(), "its own");
        let (own, _) = body.standing_in(ActorState::Idle, None);
        assert_eq!(own.event_context.thread_id, ThreadId::line(body.runtime.channel_id()));
    }

    /// Issue 602: let go from the thread of its last turn, nothing of the thread it left comes back
    /// as its state is stored; a leave of a thread it takes part in again - one read back as it
    /// joins the channel again - leaves what it kept there as it was.
    #[tokio::test]
    async fn let_go_from_the_thread_of_its_last_turn_nothing_of_it_comes_back() {
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let body = AgentBody::detached();
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let name = "helper".to_string();
        let its_join = ActorEvent::ParticipantJoined {
            participant: body.id(),
            name: name.clone(),
            into_channel: false,
        };
        let until = Position::START;
        let its_leave = || ActorEvent::ParticipantLeft {
            participant: body.id(),
            name: name.clone(),
            until,
            out_of_channel: false,
        };
        let mut state = AgentChannelState::default();
        body.intake.take_in_said(&mut state, in_thread(there, its_join)).await;
        let work = Work::new(EventContext::default(), None, Classification::PUBLIC, TimeZone::UTC);
        state.begin_turn(there, work);
        body.store(&mut state).await;
        assert!(state.thread(there).is_some(), "its part of the thread of its turn");

        body.intake.take_in_said(&mut state, in_thread(there, its_leave())).await;
        body.store(&mut state).await;
        assert!(state.thread(there).is_none(), "nothing of the thread it left comes back");

        state.thread_mut(joined);
        body.intake.take_in_said(&mut state, in_thread(joined, its_leave())).await;
        assert!(state.thread(joined).is_some(), "a thread it takes part in keeps its part");
    }

    /// Issue 243: where the agent stands is told once, and again once it was published standing
    /// elsewhere meanwhile.
    #[test]
    fn where_it_stands_is_told_once_until_it_was_published_elsewhere() {
        let body = AgentBody::detached();
        let mut told = Told::default();
        let mut telling = Telling::default();
        told.tell(&body, ActorState::Idle, None, &mut telling);
        told.tell(&body, ActorState::Idle, None, &mut telling);
        assert_eq!(telling.events().count(), 1, "once");
        told.published(ActorState::Idle);
        told.tell(&body, ActorState::Idle, None, &mut telling);
        assert_eq!(telling.events().count(), 1, "as published");
        told.published(ActorState::Planning);
        told.tell(&body, ActorState::Idle, None, &mut telling);
        assert_eq!(telling.events().count(), 2, "published elsewhere meanwhile: told again");
    }
}
