//! The body of an agent in one channel (issue 355): what both kinds of agent are there alike - the
//! `AgentActor`, whose mind is a model run here, and the `ExternalAgentActor`, whose mind runs
//! elsewhere. Who the agent is in the channel and the runtime it asks the kernel through - which
//! builds in whose name it acts (issue 516) -, what it holds of the channel (its
//! `AgentChannelState`), how it takes in what it hears there (`intake`), the commands it carries
//! out itself (`commands`), and where its actor stands and which of its turns run or wait
//! (`RunControl`, issue 363). What the two minds do with it is their actors'.

use super::intake::TakenIn;
use super::run_control::RunControl;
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
use caelumora_api::runtime::ActorRuntime;
use caelumora_api::transport::{EventReceiver, EventSender};
use caelumora_domain::actor::{
    ActorDescription, ActorEvent, ActorId, ActorState, Envelope, RetryTarget,
};
use caelumora_domain::agent::{AgentChannelState, AgentId, HearsDuringTurn, RetryRefused};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::{Classification, Visibility};
use caelumora_domain::context::{KnowledgeRef, ModelProfile, PromptPart};
use caelumora_domain::transcript::TranscriptEntry;
use caelumora_domain::turn::TurnState;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::Name;
use caelumora_domain::work::{TurnId, Work};
use futures::future::BoxFuture;
use std::collections::BTreeSet;
use std::future::ready;
use std::sync::{self, Arc};
use tokio::sync::Mutex;
use tracing::{info, warn};

/// What an agent's actor does with a change of a message its transcript
/// did not take (issue 236; `AgentBody::take_in`), given its runtime to read
/// what lies beyond what its state holds (issue 380).
pub(super) type HandOver = for<'a> fn(
    &'a dyn ActorRuntime,
    &'a mut AgentChannelState,
    TranscriptEntry,
) -> BoxFuture<'a, ()>;

/// Hands over nothing: what an agent run here does, which gives its
/// transcript nowhere else.
fn hand_over_nothing<'a>(
    _: &'a dyn ActorRuntime,
    _: &'a mut AgentChannelState,
    _: TranscriptEntry,
) -> BoxFuture<'a, ()> {
    Box::pin(ready(()))
}

/// The agent's own join or leave of a thread (issue 602), as it takes it in: what changes the
/// threads it follows (`AgentBody::follow`) - a join with where it was recorded, the identity of
/// the membership it begins (issue 659).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OwnChange {
    Joined(ThreadId, Option<Position>),
    Left(ThreadId),
}

/// The body of one agent in one channel (issue 355): its runtime, its
/// components that hear and frame what it is given, its commands, and its
/// state in the channel.
#[derive(Debug)]
pub(super) struct AgentBody {
    /// What it asks the kernel through (issue 516): who the agent and its personality are as they
    /// are now - how it is introduced, who sees its reasoning (issue 406) -, its state in its
    /// channel, and what it asks of its channel and of the system services bound to its work.
    /// Its components stay as they were built from its personality.
    pub(super) runtime: Arc<dyn ActorRuntime>,
    /// What filters what reaches it (issue 196).
    pub(super) perceive_in_processors: Vec<ComponentImpl<dyn PerceiveInProcessor>>,
    /// What frames what its mind is given (issues 98, 204, 214): exactly one.
    context_provider: ComponentImpl<dyn ContextProvider>,
    /// What it does with a change its transcript did not take: nothing for
    /// an agent run here, which gives its transcript nowhere else; a notice
    /// for an external one (issue 236).
    pub(super) hand_over: HandOver,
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
    /// Where its actor stands and which of its turns run or wait, and for an external agent
    /// what `cancel`, `stop` and `end` asked of it (issue 363).
    pub(super) control: RunControl,
    /// The threads it follows, as far as it has taken in (issue 602): those its runtime named as it
    /// was built - what its state held of others it gives up as it starts, its membership there
    /// ended (issue 659) -, then changed as it takes in its own join or leave of a thread
    /// (`AgentBody::follow`). What reaches it of a thread goes on that thread's branch from
    /// its join on up to its leave, also what was delivered before its leave and waited to be
    /// taken in; the threads its runtime names change already as the channel announces them.
    followed: sync::Mutex<BTreeSet<ThreadId>>,
}

impl AgentBody {
    /// The body of the agent of `runtime` in its channel, as its personality makes it, and the
    /// components it was built with - those `facets` asks for (issue 337), with the components of
    /// `defaults` as the defaults of the singles they provide - for its actor to take its own from.
    /// Its state in the channel is made fit to run from by `resume`, as its actor resumes, and its
    /// run control stands where that state says. It hands nothing over (`handing_over`).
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
        let control = RunControl::resuming(&state);
        let followed = sync::Mutex::new(runtime.threads());
        let body = Self {
            runtime,
            perceive_in_processors,
            context_provider,
            hand_over: hand_over_nothing,
            commands,
            profile,
            built_from: components.components(),
            state: Mutex::new(state),
            control,
            followed,
        };
        Ok((body, components))
    }

    /// This body, handing a change its transcript did not take to
    /// `hand_over` (issue 236).
    pub(super) fn handing_over(self, hand_over: HandOver) -> Self {
        Self { hand_over, ..self }
    }

    /// The agent's id.
    pub(super) fn agent_id(&self) -> AgentId {
        self.runtime.agent().id
    }

    /// The agent as an actor.
    pub(super) fn id(&self) -> ActorId {
        ActorId::Agent(self.agent_id())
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

    /// Who sees its reasoning at least (issues 61, 133), as its
    /// personality says now (issue 406).
    pub(super) fn reasoning_visibility(&self) -> Visibility {
        self.runtime.personality().reasoning_visibility
    }

    /// Whose messages it takes in between the steps of a turn (issue 431),
    /// as its personality says now.
    pub(super) fn hears_during_turn(&self) -> HearsDuringTurn {
        self.runtime.personality().hears_during_turn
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

    /// Begins a turn of `work` in `thread` of `state` (`AgentChannelState::begin_turn`), as the
    /// turn that runs (`RunControl::begin_turn`), whose part its steps work with (`under_way`).
    pub(super) fn begin_turn(
        &self,
        state: &mut AgentChannelState,
        thread: ThreadId,
        work: Work,
    ) -> TurnId {
        let turn_id = state.begin_turn(thread, work);
        self.control.begin_turn(thread, turn_id);
        turn_id
    }

    /// The turn under way in `state`, in the thread of the turn that runs or ran last
    /// (`RunControl::thread`), for a step of it. Without one - a step of a turn is stored with the
    /// turn (`TurnState::standing`) - the step fails as a turn's step does.
    pub(super) fn turn_under_way<'s>(
        &self,
        state: &'s mut AgentChannelState,
    ) -> Result<TurnUnderWay<'s>> {
        let thread = self.control.thread();
        thread.and_then(|thread| self.turn(state, thread)).ok_or_else(|| {
            anyhow!("Agent {} has no turn under way in {:?}", self.id(), self.control.state())
        })
    }

    /// The channel's classification as it is now, if `work` - begun under another - may no longer
    /// flow into it (`ActorRuntime::may_publish`, in the work's name, as its tools' results are
    /// admitted): once the channel was lowered below the classification the work began with
    /// (issues 141, 212); `None` while it flows.
    pub(super) fn lowered(&self, work: &Work) -> Option<Classification> {
        let channel = self.runtime.channel_classification();
        let flows = self.runtime.may_publish(work.initiator(), &work.classification, &channel);
        (!flows).then_some(channel)
    }

    /// The working state of the turn under way in `state`, in the thread of the turn that runs or
    /// ran last (`RunControl::thread`); `None` between turns.
    pub(super) fn under_way<'s>(&self, state: &'s AgentChannelState) -> Option<&'s TurnState> {
        state.turn(self.control.thread()?)
    }

    /// Whether `envelope` happens in a thread the agent does not follow (issue 602): of a thread
    /// (`Envelope::thread`), not of the whole channel, and not its own join of it, which it begins
    /// to follow (`own_change`). What reaches it so - late, after it was let go from the thread,
    /// or by name, read again from the history as it was before the channel admitted a nudge, a
    /// request to answer again or a command only of one taking part (issue 602) - it does not take
    /// in: everything it takes in goes on the branch of the thread it happens in.
    pub(super) fn is_unfollowed(&self, envelope: &Envelope) -> bool {
        let joins = matches!(self.own_change(envelope), Some(OwnChange::Joined(..)));
        let followed = |thread| self.lock_followed().contains(&thread);
        !joins && envelope.thread().is_some_and(|thread| !followed(thread))
    }

    /// The agent's own join or leave of a thread that `envelope` announces (issue 602): what
    /// changes the threads it follows (`follow`).
    pub(super) fn own_change(&self, envelope: &Envelope) -> Option<OwnChange> {
        let thread = envelope.context.thread_id;
        let (participant, change) = match envelope.event {
            ActorEvent::ParticipantJoined { participant, .. } => {
                (participant, OwnChange::Joined(thread, envelope.context.position))
            }
            ActorEvent::ParticipantLeft { participant, .. } => {
                (participant, OwnChange::Left(thread))
            }
            _ => return None,
        };
        (participant == self.id()).then_some(change)
    }

    /// The thread the agent leaves by `change`, if it leaves one (issue 602): one it left and no
    /// longer takes part in (`ActorRuntime::threads`). A leave of the channel ends its actor, and
    /// one read back as it joins the channel again, of a thread it takes part in again, leaves
    /// nothing.
    pub(super) fn leaves(&self, change: Option<OwnChange>) -> Option<ThreadId> {
        match change {
            Some(OwnChange::Left(thread)) => {
                (!self.runtime.threads().contains(&thread)).then_some(thread)
            }
            _ => None,
        }
    }

    /// Follows its own join or leave of a thread, `change`, in `state` and in the threads it
    /// follows (issue 602): its branch of a thread it joined forks as its branch of the thread that
    /// one hangs at stood at its message (`ActorRuntime::origin_of`,
    /// `AgentChannelState::join_thread`), its part there belonging to the membership the join began
    /// (issue 659), and its part and its branch of a thread it leaves go (`leaves`,
    /// `AgentChannelState::leave_thread`), what it kept there for when it joins again.
    pub(super) fn follow(&self, state: &mut AgentChannelState, change: OwnChange) {
        match change {
            OwnChange::Joined(thread, membership) => {
                state.join_thread(thread, self.runtime.origin_of(thread), membership);
                self.lock_followed().insert(thread);
            }
            OwnChange::Left(_) => {
                if let Some(thread) = self.leaves(Some(change)) {
                    self.lock_followed().remove(&thread);
                    state.leave_thread(thread);
                }
            }
        }
    }

    fn lock_followed(&self) -> sync::MutexGuard<'_, BTreeSet<ThreadId>> {
        self.followed.lock().unwrap_or_else(sync::PoisonError::into_inner)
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

    /// The situation of `work` on the branch of `thread`, as the agent's components read it, with
    /// the tools it was offered as its `state` in the channel keeps them - for work that is no turn
    /// of `state`, as an external agent's answer is.
    pub(super) fn situation<'a>(
        &'a self,
        work: &'a Work,
        thread: ThreadId,
        state: &'a AgentChannelState,
    ) -> Situation<'a> {
        Situation::new(work, thread, state.tool_sets(work), &*self.runtime)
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

    /// Stores its `state` in the channel, with whether its actor sleeps, its own as a whole (issue
    /// 602); where a turn stands it keeps itself (`TurnState::standing`). A failure is logged: the
    /// actor carries on with the state in memory.
    pub(super) async fn store(&self, state: &mut AgentChannelState) {
        state.asleep = self.control.state() == ActorState::Sleeping;
        if let Err(e) = self.runtime.store_channel_state(state).await {
            warn!(
                "Agent {} cannot store its state in channel {}: {:#}",
                self.agent_id(),
                self.runtime.channel_id(),
                e
            );
        }
    }

    /// Tells the users where its actor stands, if it moved since it last
    /// told them (issue 243).
    pub(super) async fn announce_state(&self, output: &dyn EventSender) {
        if let Some(now) = self.control.unannounced() {
            self.announce(now, output).await;
        }
    }

    /// Takes in `received` and everything queued behind it (`take_in`), and carries out every
    /// command where it came in it (issue 269), then takes in the rest - what an external agent
    /// does; an agent run here carries a command out as a step of its machine. An awake agent is
    /// shown carrying it out meanwhile, and is idle again after - told with its actor's next step;
    /// a sleeping one carries it out asleep (issue 299): moved, it would be neither woken by
    /// `/wakeup` nor left out by the moderator. Returns what was taken in, without the commands.
    pub(super) async fn hear(
        &self,
        state: &mut AgentChannelState,
        received: Envelope,
        rx: &mut Box<dyn EventReceiver>,
        output: &dyn EventSender,
    ) -> TakenIn {
        let mut taken = self.take_in(state, received, rx).await;
        while let Some(command) = taken.command.take() {
            let awake = self.control.state() == ActorState::Idle;
            if awake {
                self.control.go_to(ActorState::CarryingOutCommand);
                self.announce_state(output).await;
            }
            self.carry_out(state, &command, output).await;
            if awake {
                self.control.go_to(ActorState::Idle);
            }
            let Some(next) = self.next_between_turns(rx).await else { break };
            taken = taken.then(self.take_in(state, next, rx).await);
        }
        taken
    }

    /// The next envelope `rx` holds already between turns, without waiting - what goes on with
    /// the batch a command ended (issue 269) -; `None` if nothing is to be taken now
    /// (`between_turns`).
    pub(super) async fn next_between_turns(
        &self,
        rx: &mut Box<dyn EventReceiver>,
    ) -> Option<Envelope> {
        let waiting = self.control.waiting_threads();
        rx.try_recv_if(&|envelope: &Envelope| self.between_turns(envelope, &waiting)).await
    }

    /// Tells the users that its actor stands at `state` (issue 243) - in its own context (`own`):
    /// a step of the turn it runs, in the turn's thread, else in its channel's line, as the channel
    /// names what is of no thread - waiting for a person while a turn set aside waits among it
    /// (issue 602) -: the state is the agent's, not a turn's. Not sent is only logged.
    pub(super) async fn announce(&self, state: ActorState, output: &dyn EventSender) {
        let changed = ActorEvent::StateChanged(state);
        let running = state.in_turn() && self.control.state() == state;
        let in_turn = self.control.thread().filter(|_| running);
        let thread = in_turn.unwrap_or_else(|| ThreadId::line(self.runtime.channel_id()));
        if let Err(e) = self.own(thread).send(changed, output).await {
            warn!("{:#}", e);
        }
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

#[cfg(test)]
mod testing {
    use super::*;
    use crate::prompt::external_context::ExternalContextProvider;
    use crate::testing::{agent_runtime, detached_actor_runtime, detached_participant};
    use caelumora_domain::agent::Personality;
    use caelumora_kernel::kernel::AgentRuntime;

    /// What the tests make of an agent's body past its own API.
    impl AgentBody {
        /// The body of an agent in a channel outside a session, perceiving
        /// through `processors`: for tests of what it takes in.
        pub(in crate::actor) fn detached(
            processors: Vec<ComponentImpl<dyn PerceiveInProcessor>>,
        ) -> Self {
            Self {
                runtime: detached_actor_runtime(AgentId::new()),
                perceive_in_processors: processors,
                context_provider: ComponentImpl {
                    id: "context".to_string(),
                    fail_policy: Default::default(),
                    facet: Arc::new(ExternalContextProvider { prompt_providers: Vec::new() }),
                },
                hand_over: hand_over_nothing,
                commands: CommandSet::empty(),
                profile: ModelProfile::default(),
                built_from: ComponentConfig::default(),
                state: Mutex::new(AgentChannelState::default()),
                control: RunControl::new(ActorState::Idle, None),
                followed: sync::Mutex::new(BTreeSet::new()),
            }
            .following_its_threads()
        }

        /// This body, following the threads its runtime names.
        fn following_its_threads(self) -> Self {
            let followed = sync::Mutex::new(self.runtime.threads());
            Self { followed, ..self }
        }

        /// This body, of a personality that hears between the steps of a
        /// turn as `hears` says (issue 431).
        pub(in crate::actor) fn hearing(self, hears: HearsDuringTurn) -> Self {
            let personality = Personality {
                hears_during_turn: hears,
                ..Personality::clone(&self.runtime.personality())
            };
            let runtime = detached_participant(self.agent_id());
            let runtime = AgentRuntime::in_test(runtime).with_personality(personality);
            Self { runtime: Arc::new(runtime), ..self }
        }

        /// This body, carrying out `commands` (issue 269).
        pub(in crate::actor) fn commanding(self, commands: Vec<Arc<dyn AgentCommand>>) -> Self {
            let commands = CommandSet::of("the test", commands).expect("no two collide");
            Self { commands, ..self }
        }

        /// This body, its agent taking part in `thread` as well as in its line (issue 602), with a
        /// runtime of its own: what `hearing` gave it before is gone.
        pub(in crate::actor) fn taking_part_also_in(self, thread: ThreadId) -> Self {
            let runtime = detached_participant(self.agent_id()).taking_part_also_in(thread);
            Self { runtime: agent_runtime(runtime), ..self }.following_its_threads()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::EventContext;
    use caelumora_domain::chain::Position;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::message::testing::make_message;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::value::time_zone::TimeZone;
    use caelumora_kernel::transport::InMemoryEventSender;
    use chrono::Utc;
    use tokio::sync::mpsc;

    /// Issue 602: what happens in a thread the agent does not follow it does not take in - but its
    /// own join of the thread, and what happens in the whole channel.
    #[test]
    fn what_happens_in_a_thread_it_does_not_follow_is_not_for_it() {
        let (line, there, elsewhere) = (ThreadId::default(), ThreadId::new(), ThreadId::new());
        let body = AgentBody::detached(Vec::new()).taking_part_also_in(there);
        let in_thread = |thread_id, event| {
            Envelope::new(EventContext { thread_id, ..EventContext::default() }, event)
        };
        let said = || ActorEvent::CompleteMessageGenerated(make_message(MessageId::new()));
        assert!(!body.is_unfollowed(&in_thread(line, said())), "its line");
        assert!(!body.is_unfollowed(&in_thread(there, said())), "a further thread of its");
        assert!(body.is_unfollowed(&in_thread(elsewhere, said())), "one it takes no part in");
        let name = "helper".to_string();
        let its_join =
            ActorEvent::ParticipantJoined { participant: body.id(), name, into_channel: false };
        assert!(!body.is_unfollowed(&in_thread(elsewhere, its_join)), "but its join of it");
        let revoked = ActorEvent::MessageRevoked { message: MessageId::new(), at: Utc::now() };
        assert!(!body.is_unfollowed(&in_thread(elsewhere, revoked)), "and the whole channel's");
    }

    /// Issue 602: what the agent recorded is told in the thread of the branch it was recorded on,
    /// what was recorded on one branch after another in one span.
    #[tokio::test]
    async fn what_it_recorded_is_told_in_the_thread_of_its_branch() {
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let body = AgentBody::detached(Vec::new()).taking_part_also_in(there);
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

    /// Issue 602: an agent's state is stored with whether its actor sleeps, its own as a whole,
    /// and nothing of a thread is begun for it; where a turn stands the turn keeps itself
    /// (`TurnState::standing`).
    #[tokio::test]
    async fn whether_it_sleeps_is_stored_its_own_as_a_whole() {
        let there = ThreadId::new();
        let body = AgentBody::detached(Vec::new()).taking_part_also_in(there);
        let mut state = AgentChannelState::default();
        body.control.go_to(ActorState::Sleeping);
        body.store(&mut state).await;
        assert!(state.asleep && state.threads.is_empty(), "asleep, of no thread");

        let work = Work::new(EventContext::default(), None, Classification::PUBLIC, TimeZone::UTC);
        body.begin_turn(&mut state, there, work);
        body.control.go_to(ActorState::Planning);
        body.store(&mut state).await;
        assert!(!state.asleep, "awake in a turn");
    }

    /// Issue 602: where its actor stands is announced in the thread of its turn while it is in one,
    /// and else in its channel's line, as what names no thread is.
    #[tokio::test]
    async fn where_it_stands_is_announced_in_its_turns_thread_else_in_the_line() {
        let there = ThreadId::new();
        let body = AgentBody::detached(Vec::new()).taking_part_also_in(there);
        let mut state = AgentChannelState::default();
        let work = Work::new(EventContext::default(), None, Classification::PUBLIC, TimeZone::UTC);
        body.begin_turn(&mut state, there, work);
        let (tx, mut rx) = mpsc::channel(8);
        let output = InMemoryEventSender::new(tx);
        body.control.go_to(ActorState::Planning);
        body.announce(ActorState::Planning, &output).await;
        body.control.go_to(ActorState::Idle);
        body.announce(ActorState::Idle, &output).await;

        let line = ThreadId::line(body.runtime.channel_id());
        let mut told = Vec::new();
        while let Ok(envelope) = rx.try_recv() {
            told.push(envelope.context.thread_id);
        }
        assert_eq!(told, [there, line], "in its turn's thread, then in the line");
    }

    /// Issue 602: an agent that went to sleep after a turn in a thread other than its line resumes
    /// asleep, as it stood - not as any thread's part says.
    #[tokio::test]
    async fn asleep_after_a_turn_in_another_thread_it_resumes_asleep() {
        let there = ThreadId::new();
        let body = AgentBody::detached(Vec::new()).taking_part_also_in(there);
        let mut state = AgentChannelState::default();
        let work = Work::new(EventContext::default(), None, Classification::PUBLIC, TimeZone::UTC);
        body.begin_turn(&mut state, there, work);
        body.control.go_to(ActorState::Planning);
        body.store(&mut state).await;
        // The turn ended, and the agent went to sleep.
        state.thread_mut(there).turn = None;
        body.control.go_to(ActorState::Sleeping);
        body.store(&mut state).await;

        assert_eq!(RunControl::resuming(&state).state(), ActorState::Sleeping, "asleep again");
    }

    /// Issue 602: let go from the thread of its last turn, nothing of the thread it left comes back
    /// as its state is stored; a leave of a thread it takes part in again - one read back as it
    /// joins the channel again - leaves what it kept there as it was.
    #[tokio::test]
    async fn let_go_from_the_thread_of_its_last_turn_nothing_of_it_comes_back() {
        let (joined, there) = (ThreadId::default(), ThreadId::new());
        let body = AgentBody::detached(Vec::new());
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
        body.take_in_said(&mut state, in_thread(there, its_join)).await;
        let work = Work::new(EventContext::default(), None, Classification::PUBLIC, TimeZone::UTC);
        body.begin_turn(&mut state, there, work);
        body.store(&mut state).await;
        assert!(state.thread(there).is_some(), "its part of the thread of its turn");

        body.take_in_said(&mut state, in_thread(there, its_leave())).await;
        body.store(&mut state).await;
        assert!(state.thread(there).is_none(), "nothing of the thread it left comes back");

        state.thread_mut(joined);
        body.take_in_said(&mut state, in_thread(joined, its_leave())).await;
        assert!(state.thread(joined).is_some(), "a thread it takes part in keeps its part");
    }
}
