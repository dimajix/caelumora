//! `AgentRuntime`: the kernel's implementation of the interface it gives the actor of an agent
//! (`caelumora_api::runtime::ActorRuntime`, issue 516).

use super::work::AgentWork;
use super::{Kernel, ParticipantRuntime};
use crate::component::BuildContext;
use crate::controller::{AgentController, LivePersonality};
use async_trait::async_trait;
use caelumora_api::component::ComponentContainer;
use caelumora_api::component::ComponentResult;
use caelumora_api::error::AttachmentResult;
use caelumora_api::runtime::{ActorRuntime, WorkRuntime};
use caelumora_domain::actor::{ActorId, EventId};
use caelumora_domain::agent::{Agent, AgentChannelState, Personality};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{ChannelId, ChannelState, ThreadId, ThreadOrigin};
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::ModelProfile;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::prompt_catalogue::PromptCatalogue;
use caelumora_domain::session::SessionId;
use caelumora_domain::store::StoreResult;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::time_zone::TimeZone;
use caelumora_domain::work::Work;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::Arc;

/// The `ActorRuntime` of an agent in its channel (issue 516): its participant's runtime, which
/// builds the context it acts in, with the session's controller of the agent and the instance's of
/// its personality. What only an agent asks of the kernel it answers itself; what every participant
/// needs it asks of its participant's runtime; what a piece of the agent's work asks, the work
/// bound as an `AgentWork` answers (issue 644).
#[derive(Debug)]
pub struct AgentRuntime {
    /// The kernel of the process, whose services it answers by - held, as its channel's runtime
    /// holds it.
    kernel: Arc<Kernel>,
    participant: ParticipantRuntime,
    agent: Arc<AgentController>,
    personality: Arc<LivePersonality>,
}

impl AgentRuntime {
    /// The runtime of the agent `agent` holds, of the personality `personality` holds, taking
    /// part in its channel as `participant`.
    pub(crate) fn new(
        participant: ParticipantRuntime,
        agent: Arc<AgentController>,
        personality: Arc<LivePersonality>,
    ) -> Self {
        let kernel = Arc::clone(participant.kernel());
        Self { kernel, participant, agent, personality }
    }
}

/// What the tests make of an agent's runtime past its own API: one of a participant's runtime,
/// of the personality they give it.
#[cfg(any(test, feature = "test-support"))]
impl AgentRuntime {
    /// The runtime of the agent that `participant` is the runtime of - in a test: of the agent as
    /// its channel resolved it where it takes part (`participant_runtime_in`), else of an agent
    /// "agent" of a plain personality, of the id of its actor.
    ///
    /// # Panics
    /// If `participant` is no agent's: the kernel makes the runtime of an agent alone.
    pub fn in_test(participant: ParticipantRuntime) -> Self {
        use super::ActingKind;
        use crate::channel::ResolvedKind;
        let (agent, personality) = match &participant.acting.0 {
            ActingKind::Participant { participant: resolved, .. } => match resolved.kind() {
                ResolvedKind::Agent(agent, personality) => {
                    (Arc::clone(agent), Arc::clone(personality))
                }
                ResolvedKind::User(_) | ResolvedKind::Approver(_) | ResolvedKind::Delegate(_) => {
                    panic!("{} takes part as no agent", participant.actor)
                }
            },
            ActingKind::Itself { .. } | ActingKind::Given(_) => Self::made_up(&participant),
        };
        let kernel = Arc::clone(participant.kernel());
        Self { kernel, participant, agent, personality }
    }

    /// This runtime, of an agent of `personality` - in a test of what a personality decides.
    pub fn with_personality(self, personality: Personality) -> Self {
        Self { personality: Arc::new(LivePersonality::new(personality)), ..self }
    }

    /// The controllers of an agent "agent" of the id of `participant`'s actor, of a plain
    /// personality, owned by a user of its own.
    ///
    /// # Panics
    /// If `participant`'s actor is no agent.
    #[expect(clippy::expect_used, reason = "test code: what fails here fails the test")]
    fn made_up(participant: &ParticipantRuntime) -> (Arc<AgentController>, Arc<LivePersonality>) {
        use crate::group::GroupManager;
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::scope::Scope;
        use caelumora_domain::user::UserId;
        use caelumora_domain::value::name::ScopedName;
        use caelumora_entity::document::LiveDocument;
        let id = participant.actor.as_agent_id().expect("the runtime of an agent");
        let personality = make_personality("plain");
        let name =
            ScopedName::new("agent", Scope::GlobalScope).expect("a test's name of an agent is one");
        let owner = ActorId::User(UserId::new());
        let agent = Agent { id, ..Agent::new(name, personality.id, owner) };
        let kernel = participant.kernel();
        let policy = Arc::clone(kernel.access_policy());
        let store = Arc::clone(&kernel.entity_stores().agents);
        let groups = Arc::<GroupManager>::clone(kernel.group_manager());
        let agent = LiveDocument::new(agent, store, groups, policy, Arc::new(()));
        let agent = AgentController::new(agent, None);
        (Arc::new(agent), Arc::new(LivePersonality::new(personality)))
    }
}

#[async_trait]
impl ActorRuntime for AgentRuntime {
    fn actor_id(&self) -> ActorId {
        self.participant.actor
    }

    fn session_id(&self) -> SessionId {
        self.participant.session_id
    }

    fn channel_id(&self) -> ChannelId {
        self.participant.channel_id
    }

    fn threads(&self) -> BTreeSet<ThreadId> {
        self.participant.threads()
    }

    fn origin_of(&self, thread: ThreadId) -> Option<ThreadOrigin> {
        self.participant.origin_of(thread)
    }

    fn agent(&self) -> Arc<Agent> {
        self.agent.load()
    }

    fn personality(&self) -> Arc<Personality> {
        self.personality.load()
    }

    fn channel_classification(&self) -> Classification {
        self.participant.channel().classification.clone()
    }

    fn session_time_zone(&self) -> TimeZone {
        self.participant.session_controller().load().effective_time_zone()
    }

    async fn load_channel_state(&self) -> StoreResult<AgentChannelState> {
        let (agent, channel) = (self.agent.id(), self.participant.channel_id);
        self.kernel.state_store().get((agent, channel)).await.map(Option::unwrap_or_default)
    }

    async fn store_channel_state(&self, state: &mut AgentChannelState) -> StoreResult<()> {
        let (agent, channel) = (self.agent.id(), self.participant.channel_id);
        self.kernel.state_store().put((agent, channel), state).await?;
        state.keep_window();
        Ok(())
    }

    async fn memberships(&self) -> StoreResult<BTreeMap<ThreadId, Position>> {
        let (channel, actor) = (self.participant.channel_id, self.participant.actor);
        let memberships = |state: &ChannelState| state.attendance().memberships(actor);
        self.kernel.controller_manager().read_channel_state(channel, memberships).await
    }

    async fn transcript_message(&self, id: MessageId) -> StoreResult<Option<Message>> {
        let (agent, channel) = (self.agent.id(), self.participant.channel_id);
        self.kernel.transcript_store().message(agent, channel, id).await
    }

    async fn load_attachments(
        &self,
        messages: &mut [Message],
        profile: &ModelProfile,
    ) -> AttachmentResult<Vec<Classification>> {
        let channel = self.participant.channel_id;
        self.kernel.attachment_manager().load(channel, messages, profile).await
    }

    fn prompts(&self) -> &Arc<PromptCatalogue> {
        self.kernel.prompts()
    }

    async fn build_components(
        &self,
        config: &ComponentConfig,
        defaults: &ComponentConfig,
        facets: &[TypeKey],
    ) -> ComponentResult<ComponentContainer> {
        let builder = self.kernel.component_builder();
        // In the agent's own name, as the kernel holds it at each call (issues 321, 520).
        let acting = self.participant.acting.clone();
        let context = BuildContext::acting_as(acting, self.kernel.services().clone());
        builder.build_with_defaults(config, defaults, facets, &context).await
    }

    fn work(&self, work: &Work) -> Arc<dyn WorkRuntime> {
        let participant = self.participant.clone();
        let answers = work.event_context.correlation_id;
        let classification = work.classification.clone();
        Arc::new(AgentWork::new(participant, work.initiator(), classification, answers))
    }

    fn own_work(&self) -> Arc<dyn WorkRuntime> {
        let participant = self.participant.clone();
        let classification = self.channel_classification();
        // Its own work answers nothing: no call of it is a person's.
        let answers = EventId::default();
        Arc::new(AgentWork::new(participant, self.participant.actor, classification, answers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::ChannelRuntime;
    use crate::session::testing::test_kernel;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::session::testing::bare_session;

    /// What an agent keeps in its channel it keeps under its own id, and reads back; another
    /// agent of the channel reads its own.
    #[tokio::test]
    async fn an_agent_s_runtime_keeps_its_state_in_its_channel() {
        let session = bare_session(SessionId::new());
        let channel = bare_channel(session.id);
        let channel = ChannelRuntime::outside_a_session(test_kernel(), session, channel);
        let agent_in_channel = |channel: &ChannelRuntime| {
            let participant = channel.new_participant_runtime(ActorId::Agent(AgentId::new()));
            AgentRuntime::in_test(participant)
        };
        let its = agent_in_channel(&channel);
        let mut asleep = AgentChannelState { asleep: true, ..AgentChannelState::default() };

        its.store_channel_state(&mut asleep).await.expect("its own state in its channel");
        let loaded = its.load_channel_state().await.expect("and back");
        assert!(loaded.asleep, "as it was stored");
        let other = agent_in_channel(&channel).load_channel_state().await.expect("its own");
        assert!(!other.asleep, "not the first agent's");
    }
}
