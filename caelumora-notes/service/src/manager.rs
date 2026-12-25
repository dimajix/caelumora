//! `NotesManager`: the one keeper of agents' notes.
//!
//! It keeps the lifecycle of notes, hands out the writer of the notes of an agent in a channel in
//! this instance, one per agent and channel served (`NotesController`), and removes them with their
//! agent and with their channel.

use crate::controller::NotesController;
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_events::bus::EventBus;
use caelumora_notes_domain::note::{AgentNotes, AgentNotesId, NotesField};
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::convert::Infallible;
use std::fmt;
use std::future;
use std::sync::Arc;

/// The one keeper of agents' notes.
pub(crate) struct NotesManager {
    /// The notes made, and purged with their agents and their channels, each made announced.
    notes: Arc<Lifecycle<AgentNotes>>,
    /// Where a write is announced.
    events: Arc<EventBus>,
    /// The writers of the notes that are in use, by agent and channel.
    controllers: LiveRegistry<(AgentId, ChannelId), NotesController>,
    /// The agents, whose owners their notes belong to.
    agents: Arc<dyn EntityStore<Agent>>,
}

impl fmt::Debug for NotesManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotesManager").finish_non_exhaustive()
    }
}

impl NotesManager {
    /// The keeper of the notes `notes` holds, of the agents `agents` holds, announcing what it
    /// stores on `events`.
    pub fn new(
        notes: Lifecycle<AgentNotes>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> Self {
        Self {
            notes: Arc::new(notes),
            events,
            controllers: LiveRegistry::default(),
            agents: Arc::clone(agents),
        }
    }

    /// The writer of the notes of `agent` in `channel` in this instance: the one in use, or one
    /// made anew.
    ///
    /// It is handed out without reading ahead, since there are no notes before the first write.
    /// The store asks each read and write in the work's name.
    pub async fn controller(&self, agent: AgentId, channel: ChannelId) -> Arc<NotesController> {
        let made = || {
            let of = (agent, channel);
            let controller = NotesController::new(of, &self.notes, &self.agents, &self.events);
            future::ready(Ok::<_, Infallible>(controller))
        };
        let Ok(controller) = self.controllers.get_or_load((agent, channel), made).await;
        controller
    }

    /// The notes of `agent` in `channel` as they are stored, read in the system's name - empty ones
    /// of nobody while it notes nothing: for the views, which decided already whom they are read
    /// for - the channel's board, the private notes its owner reads through the channels, those an
    /// agent knows of its other channels -, and read the ledgers alone. Without keeping a writer,
    /// as a view reads a channel's state (`ChannelStates::read`).
    ///
    /// # Errors
    /// Whatever the store reports, but that there are none.
    pub async fn stored(&self, agent: AgentId, channel: ChannelId) -> StoreResult<AgentNotes> {
        let id = AgentNotesId::of(agent, channel);
        let stored = self.notes.store().get(&SecurityContext::system(), id).await.optional()?;
        Ok(stored.unwrap_or_else(|| AgentNotes::new(agent, channel, ActorId::None)))
    }

    /// Removes, in the system's name, the notes `filter` finds: all of them, no limit asked, also
    /// those a purge that failed before marked deleted already, so that it is tried again.
    async fn purge_all(&self, filter: Filter<NotesField>) -> StoreResult<()> {
        let system = SecurityContext::system();
        let query = Query::filtered(filter);
        let store = self.notes.store();
        for notes in store.list(&system, &query).await?.items {
            self.notes.purge_for_good(notes.id).await?;
        }
        for deleted in store.list_deleted(&system, &query).await?.items {
            self.notes.purge(&system, deleted.entity.id).await?;
        }
        Ok(())
    }
}

/// An agent's notes go with it: removed, in the system's name, in every channel, when the agent is
/// purged.
#[async_trait]
impl Dependent<Agent> for NotesManager {
    async fn purge(&self, agent: &Agent) -> StoreResult<()> {
        self.purge_all(Filter::eq(NotesField::Agent, agent.id)).await
    }
}

/// The notes noted in a channel go with it: removed, in the system's name, of every agent, when
/// the channel is purged with its session, or taken back as it is made.
#[async_trait]
impl Dependent<Channel> for NotesManager {
    async fn purge(&self, channel: &Channel) -> StoreResult<()> {
        self.purge_all(Filter::eq(NotesField::Channel, channel.id)).await
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_security::Policies;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStores, Persistence};

    /// The keeper of the notes `notes` holds, of the agents `agents` holds, announcing on `events`,
    /// by a lifecycle of its own.
    pub(crate) fn keeper(
        notes: &Arc<dyn EntityStore<AgentNotes>>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> NotesManager {
        let lifecycle = Lifecycle::permitting(notes, Arc::<EventBus>::clone(&events));
        NotesManager::new(lifecycle, agents, events)
    }

    /// The notes and the agents of one store under `policies`, with an agent of `owner` among them.
    pub(crate) async fn with_agent_of(
        owner: ActorId,
        policies: &Policies,
    ) -> (Arc<dyn EntityStore<AgentNotes>>, Arc<dyn EntityStore<Agent>>, AgentId) {
        let persistence = Persistence::in_memory(policies.clone());
        let stores = EntityStores::open(&persistence).unwrap();
        let agent = stored_agent(&stores, "helper", make_personality("plain"), owner).await;
        let notes = persistence.entity_store::<AgentNotes>().unwrap();
        (notes, stores.agents, agent.id)
    }

    /// The context of the work of `agent`, acting for `owner`.
    pub(crate) fn work_of(agent: AgentId, owner: ActorId) -> SecurityContext {
        SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner)
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{keeper, with_agent_of, work_of};
    use super::*;
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;
    use caelumora_notes_domain::note::{NoteId, NoteKind};
    use caelumora_security::Policies;

    /// The writer of an agent's notes in a channel is shared while it is in use, and made anew once
    /// nobody holds it, counting on from the numbers it reserved.
    #[tokio::test]
    async fn a_writer_nobody_holds_is_made_anew_and_counts_on() {
        let policies = Policies::permitting_all();
        let owner = ActorId::User(UserId::new());
        let (notes, agents, agent) = with_agent_of(owner, &policies).await;
        let manager = keeper(&notes, &agents, Arc::new(EventBus::new(&policies)));
        let channel = bare_channel(SessionId::new()).id;
        let context = work_of(agent, owner);
        let public = NoteKind::Public;

        let first = manager.controller(agent, channel).await;
        let again = manager.controller(agent, channel).await;
        assert!(Arc::ptr_eq(&first, &again), "shared while in use");
        let reserved = first.reserve_id(&context, public).await.unwrap();
        assert_eq!(reserved, NoteId(1), "the first number");
        let gone = Arc::downgrade(&first);
        drop((first, again));
        let anew = manager.controller(agent, channel).await;

        assert!(gone.upgrade().is_none(), "not kept once nobody holds it");
        let next = anew.reserve_id(&context, public).await.unwrap();
        assert_eq!(next, NoteId(2), "counts on");
    }
}
