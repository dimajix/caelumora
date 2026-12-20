//! `ChannelRuntime`: what a channel is built with (issues 360, 361), and the one source of the
//! runtimes of its participants.

use super::{Acting, ActingKind};
use super::{Kernel, ParticipantRuntime};
use crate::agent::AgentManager;
use crate::component::ComponentBuilder;
#[cfg(any(test, feature = "test-support"))]
use crate::event::EventBus;
use crate::session::actor::AgentKinds;
use crate::session::attachment::AttachmentManager;
use crate::session::channel::{
    ChannelController, ChannelLoop, ChannelStates, Participation, ResolvedParticipant,
};
use crate::session::command::CommandExecutor;
use crate::session::SessionController;
use crate::session::SessionLoop;
use crate::user::UserManager;
use arc_swap::ArcSwap;
use caelumora_api::component::Services;
use caelumora_domain::actor::ActorId;
#[cfg(any(test, feature = "test-support"))]
use caelumora_domain::channel::Channel;
use caelumora_domain::channel::ThreadId;
use caelumora_domain::prompt_catalogue::PromptCatalogue;
#[cfg(any(test, feature = "test-support"))]
use caelumora_domain::session::Session;
use caelumora_security::Policies;
use caelumora_store::history::HistoryStore;
#[cfg(any(test, feature = "test-support"))]
use caelumora_store::transcript::TranscriptStore;
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock, Weak};

/// What a channel runs with, made by its session (`SessionLoop::channel_runtime`) as the channel
/// is built: the process-wide services of the `Kernel` - among them the controllers of its
/// users and agents (issue 121) - the user commands of its session (issue 28), the session's
/// controller (issue 13) and its loop (issue 361), the channel's controller (issue 374) and a
/// handle to the channel's loop. It is the only source of `ParticipantRuntime`s, so every actor
/// lives in exactly one channel and shares its controllers, commands and handle.
#[derive(Debug, Clone)]
pub struct ChannelRuntime {
    pub(super) kernel: Arc<Kernel>,
    pub(super) command_executor: Arc<CommandExecutor>,
    /// The session the channel belongs to, live: what its agents' tool
    /// calls are guarded by (`ToolExecutor`). Held, not reached through
    /// `session_loop`: the guard must not lapse.
    session: Arc<SessionController>,
    /// The loop of that session, for the channel alone (`ChannelLoop::session_loop`) - never
    /// handed to the actors (issue 123). Weak, since the session owns its channels; dangling for a
    /// channel of no running session, in tests.
    session_loop: Weak<SessionLoop>,
    /// The channel, live: what the channel's loop is built from and holds,
    /// and what its actors read it by. Held, not reached through
    /// `channel_loop`, for the same reason as `session`.
    channel: Arc<ChannelController>,
    pub(super) channel_loop: ChannelHandle,
}

/// The loop of the channel its actors run in, reachable from what they are
/// built with once it exists: set by `ChannelLoop::new` as soon as the loop
/// does, after its actors were built. Weak, because the channel owns its
/// actors and they hold this handle: a strong reference would keep a stopped
/// channel alive forever.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChannelHandle(Arc<OnceLock<Weak<ChannelLoop>>>);

impl ChannelHandle {
    /// The channel, or `None` while it is still being built or once it is
    /// gone.
    pub(crate) fn get(&self) -> Option<Arc<ChannelLoop>> {
        self.0.get().and_then(Weak::upgrade)
    }
}

impl ChannelRuntime {
    /// A runtime for the channel `channel` holds, of the session `session` holds and
    /// `session_loop` runs, whose user commands are `command_executor`.
    pub(crate) fn new(
        kernel: Arc<Kernel>,
        command_executor: Arc<CommandExecutor>,
        session: Arc<SessionController>,
        channel: Arc<ChannelController>,
        session_loop: Weak<SessionLoop>,
    ) -> Self {
        Self {
            kernel,
            command_executor,
            session,
            session_loop,
            channel,
            channel_loop: ChannelHandle::default(),
        }
    }

    /// The runtime of the participant `resolved`, taking part in `threads` - shared with the
    /// channel, which changes them (issues 557, 602) -, in the channel this runtime is for: acting
    /// in the participant's context as the controllers hold it now (issue 516).
    pub(crate) fn participant_runtime(
        &self,
        resolved: &ResolvedParticipant,
        threads: &Arc<ArcSwap<BTreeSet<ThreadId>>>,
    ) -> ParticipantRuntime {
        let participant = resolved.clone();
        let channel = Arc::clone(self.channel_controller());
        let acting = Acting(ActingKind::Participant { participant, channel });
        self.runtime_acting(resolved.actor_id(), acting, Arc::clone(threads))
    }

    fn runtime_acting(
        &self,
        actor: ActorId,
        acting: Acting,
        threads: Arc<ArcSwap<BTreeSet<ThreadId>>>,
    ) -> ParticipantRuntime {
        ParticipantRuntime {
            runtime: self.clone(),
            actor,
            session_id: self.session.id(),
            channel_id: self.channel.id(),
            threads,
            acting,
        }
    }

    /// Makes `channel` reachable from the runtimes of its actors. Called once
    /// by `ChannelLoop::new`, as soon as the channel exists.
    pub(crate) fn attach(&self, channel: &Arc<ChannelLoop>) {
        let _ = self.channel_loop.0.set(Arc::downgrade(channel));
    }

    /// The controller of the channel's session.
    pub(crate) fn session_controller(&self) -> &Arc<SessionController> {
        &self.session
    }

    /// The controller of the channel (issue 374).
    pub(crate) fn channel_controller(&self) -> &Arc<ChannelController> {
        &self.channel
    }

    /// The loop of the channel this runtime is for, once it exists and while
    /// it does: what its actors' inboxes read its history through (issue
    /// 223).
    pub(crate) fn channel_loop(&self) -> Option<Arc<ChannelLoop>> {
        self.channel_loop.get()
    }

    /// The loop of the channel's session, for the channel (`ChannelLoop::session_loop`); `None`
    /// once the session is gone, or for a channel of none, in tests.
    pub(crate) fn session_loop(&self) -> Option<Arc<SessionLoop>> {
        self.session_loop.upgrade()
    }
}

/// What the tests of a channel of no session take from its runtime: the kernel, by whose executor
/// they change the channel under a hold of their own, as its procedures would
/// (`ChannelLoop::remove_participant`, issue 593).
#[cfg(any(test, feature = "test-support"))]
impl ChannelRuntime {
    pub(crate) fn kernel(&self) -> &Arc<Kernel> {
        &self.kernel
    }
}

/// What a channel is built with (`ChannelLoop::new`), each read once there into what the channel
/// holds or builds (issue 360): the runtime it is given offers the services by name rather than
/// handing out the `Kernel` behind it (issue 191), and `ChannelLoop::new` takes no service
/// beside it.
impl ChannelRuntime {
    pub(crate) fn policies(&self) -> &Policies {
        self.kernel.policies()
    }

    pub(crate) fn services(&self) -> &Services {
        self.kernel.services()
    }

    pub(crate) fn component_builder(&self) -> &Arc<ComponentBuilder> {
        self.kernel.component_builder()
    }

    pub(crate) fn command_executor(&self) -> &Arc<CommandExecutor> {
        &self.command_executor
    }

    pub(crate) fn agent_kinds(&self) -> &Arc<AgentKinds> {
        self.kernel.agent_kinds()
    }

    pub(crate) fn history_store(&self) -> &Arc<dyn HistoryStore> {
        self.kernel.history_store()
    }

    /// The states of the channels of this instance, the channel's among them.
    #[expect(private_interfaces, reason = "the states of channels are written by the kernel alone")]
    pub fn channel_states(&self) -> &ChannelStates {
        self.kernel.channel_states()
    }

    /// The agents of this instance, whose manager hands out their controllers.
    pub fn agent_manager(&self) -> &Arc<AgentManager> {
        self.kernel.agent_manager()
    }

    /// The users of this instance, whose manager hands out their controllers.
    pub fn user_manager(&self) -> &Arc<UserManager> {
        self.kernel.user_manager()
    }

    pub(crate) fn participation(&self) -> &Arc<Participation> {
        self.kernel.participation()
    }

    pub(crate) fn attachment_manager(&self) -> &Arc<AttachmentManager> {
        self.kernel.attachment_manager()
    }

    /// The texts given to models (issue 57): what a delegate tells of what came of a brief (issue
    /// 557), and what the views of a test read.
    pub(crate) fn prompts(&self) -> &Arc<PromptCatalogue> {
        self.kernel.prompts()
    }
}

/// What the tests do with a channel's runtime past its own API: make one outside a session, and
/// the runtime of a participant in it, and read the session's controller and the stores the views
/// of a test read.
#[cfg(any(test, feature = "test-support"))]
impl ChannelRuntime {
    /// A runtime for `channel` of `session`, which is not running - in tests: it has no loop and
    /// no user commands (the domain's `session::testing::bare_session` and
    /// `channel::testing::bare_channel` for ones that hold nothing but their ids). Its controllers
    /// are its own, not the instance's (`SessionManager::channel_controller`), which are had
    /// asynchronously: so it stays synchronous, as the many helpers of the agents' tests that make
    /// one are (issue 658). Nobody else writes a channel outside a session; started again, it
    /// keeps its controller (`restarted`).
    pub fn outside_a_session(kernel: Arc<Kernel>, session: Session, channel: Channel) -> Self {
        use crate::group::{GroupManager, ParticipantGroups};
        use caelumora_entity::document::LiveDocument;
        use caelumora_entity::lifecycle::Lifecycle;
        let command_executor = Arc::new(CommandExecutor::empty(Arc::clone(kernel.access_policy())));
        let stores = kernel.entity_stores();
        let event_bus = kernel.event_bus();
        let groups = kernel.group_manager();
        let events = Arc::<EventBus>::clone(event_bus);
        let policies = kernel.policies();
        let policy = Arc::clone(policies.access_policy());
        let named = Arc::<GroupManager>::clone(groups);
        let store = Arc::clone(&stores.sessions);
        let session = LiveDocument::new(session, store, named, policy, events);
        let lifecycle = Lifecycle::permitting(&stores.groups, Arc::<EventBus>::clone(event_bus));
        let participants = Arc::new(ParticipantGroups::new(&Arc::new(lifecycle)));
        let session = SessionController::new(session, Arc::clone(&participants));
        let events = Arc::<EventBus>::clone(event_bus);
        let policy = Arc::clone(policies.access_policy());
        let named = Arc::<GroupManager>::clone(groups);
        let store = Arc::clone(&stores.channels);
        let channel = LiveDocument::new(channel, store, named, policy, events);
        let channel = ChannelController::new(channel, policies.clone(), participants);
        Self::new(kernel, command_executor, Arc::new(session), Arc::new(channel), Weak::new())
    }

    /// The controller of the channel's session, as its actors read it (`session_controller`): what
    /// a test changes of the session where the channel runs without its session's loop, as
    /// `ChannelLoop::session_controller_of` hands it out.
    pub fn session_controller_of(&self) -> Arc<SessionController> {
        Arc::clone(&self.session)
    }

    /// The runtime of the same channel built again, as after a restart - in tests: the same
    /// services, commands, session and channel's controller, as the instance keeps one per
    /// channel, and no loop attached yet.
    pub fn restarted(&self) -> Self {
        Self::new(
            Arc::clone(&self.kernel),
            Arc::clone(&self.command_executor),
            Arc::clone(&self.session),
            Arc::clone(&self.channel),
            Weak::clone(&self.session_loop),
        )
    }

    /// The runtime of `actor` in the channel this runtime is for, for a test: one that takes part
    /// in nothing, acting in its own name without roles (issue 516). The channel makes its actors'
    /// runtimes of their participants (`participant_runtime`).
    pub fn new_participant_runtime(&self, actor: ActorId) -> ParticipantRuntime {
        let acting = Acting(ActingKind::Itself { actor });
        let line = ThreadId::line(self.channel.id());
        let threads = Arc::new(ArcSwap::from_pointee(BTreeSet::from([line])));
        self.runtime_acting(actor, acting, threads)
    }

    /// Where the transcripts of the agents' contexts are kept, for the tests' views.
    pub(crate) fn transcript_store(&self) -> &Arc<dyn TranscriptStore> {
        self.kernel.transcript_store()
    }
}
