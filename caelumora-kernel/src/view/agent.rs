//! An agent as a viewer reached it on its own, not as a participant of a channel
//! (issues 164, 227): one they may read (`GetAgent`), with what they may do
//! with it and the channels it takes part in that they may read.

use super::{ChannelView, EntityView, Views};
use async_trait::async_trait;
use caelumora_api::reader::{ViewError, ViewResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId, PersonalityKind};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::snapshot::AgentSnapshot;
use caelumora_domain::store::StoreResultExt;
use caelumora_domain::value::name::Name;
use caelumora_security::{AccessQuestions, SecurityContext, Verb};
use caelumora_store::EntityStore;

#[derive(Clone)]
pub struct AgentView {
    views: Views,
    agent: Agent,
}

#[async_trait]
impl EntityView for AgentView {
    type Entity = Agent;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<Agent>> {
        Ok(views.stores().agents.as_ref())
    }

    async fn of(views: Views, agent: Agent) -> Self {
        Self { views, agent }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    fn entity(&self) -> &Agent {
        &self.agent
    }
}

impl AgentView {
    pub fn id(&self) -> AgentId {
        self.agent.id
    }

    /// Its name, without the scope it lies in.
    pub fn name(&self) -> &Name {
        &self.agent.name.name
    }

    /// The handle it is `@`-mentioned by (`Name::handle`), or `None` if its name yields none - as
    /// a participant's (`ParticipantView::handle`).
    pub fn handle(&self) -> Option<String> {
        self.name().handle()
    }

    /// The name of its personality, without its scope, and whether it runs here or elsewhere - as
    /// a participant's (`ParticipantView::personality`) -, read in the kernel's name: what an agent
    /// is made of is no secret to whoever may read the agent. `None` if the personality is gone.
    ///
    /// # Errors
    /// `Failed` if its personality cannot be read.
    pub async fn personality(&self) -> ViewResult<Option<(String, PersonalityKind)>> {
        let personality = self
            .views
            .stores()
            .personalities
            .get(&SecurityContext::system(), self.agent.personality_id)
            .await
            .optional()
            .map_err(|e| {
                ViewError::failed(e, format!("reading the personality of agent {}", self.agent.id))
            })?;
        Ok(personality.map(|personality| (personality.name.to_string(), personality.kind)))
    }

    /// Whether the viewer may delete it (`DeleteAgent`).
    pub async fn may_delete(&self) -> bool {
        self.views
            .access_policy()
            .may::<Agent>(self.views.context(), Verb::Delete, &self.agent.security_attributes)
            .await
    }

    /// The channels it takes part in - resting in them included - that the viewer may read as a
    /// whole: of the sessions that have it among their participants and the viewer may read
    /// (`GetSession`), in the order the store lists them, of the channels whose documents list it
    /// those the viewer reaches as `SessionView::channels` does and that show it
    /// (`ChannelView::lists` - a channel read entry by entry shows no participants, issue 655), in
    /// the order of their session. Reading the agent grants nothing of where it takes part.
    ///
    /// # Errors
    /// `Failed` if the store cannot list the sessions.
    pub async fn channels(&self) -> ViewResult<Vec<ChannelView>> {
        let actor = ActorId::Agent(self.agent.id);
        let mut channels = Vec::new();
        for session in
            self.views.sessions_where(&Query::filtered(Filter::with_participant(actor))).await?
        {
            let listing = session.channels_where(|channel| channel.lists(actor)).await;
            channels.extend(listing.into_iter().filter(|channel| channel.lists(actor)));
        }
        Ok(channels)
    }

    /// The agent as the viewer sees it, its personality as `personality` reads it.
    ///
    /// # Errors
    /// `Failed` if its personality cannot be read; one that is gone is
    /// `None`.
    pub async fn snapshot(&self) -> ViewResult<AgentSnapshot> {
        let personality = self.personality().await?.map(|(name, _)| name);
        Ok(AgentSnapshot {
            id: self.agent.id,
            name: self.agent.name.to_string(),
            scope: self.views.scope_snapshot(&self.agent.name.scope).await,
            owner: self.agent.security_attributes.owner_id,
            personality_id: self.agent.personality_id,
            personality,
            can_change: self.may_change().await,
            can_delete: self.may_delete().await,
        })
    }
}
