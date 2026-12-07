//! `NotesManager`: the one keeper of agents' notes (issue 607) - it keeps the lifecycle of notes,
//! hands out the writer of the notes of an agent in a channel in this instance, one per agent and
//! channel served (`NotesController`, issue 677), and removes them with their agent and with their
//! channel.

use crate::controller::NotesController;
use crate::note::{AgentNotes, AgentNotesId, NotesField};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_kernel::behind::KeptBehind;
use caelumora_kernel::event::EventBus;
use caelumora_kernel::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use tokio::sync::Mutex;

/// The one keeper of agents' notes.
pub(crate) struct NotesManager {
    /// The notes made, and purged with their agents and their channels, each made announced.
    notes: Arc<Lifecycle<AgentNotes>>,
    /// Where a commit is announced.
    events: Arc<EventBus>,
    /// The writers of the notes of each agent in each channel served since the process started,
    /// which hold their numbers and their locks, by agent and channel - so that those of an agent
    /// or a channel removed go with it, whether it noted anything or not.
    controllers: Mutex<HashMap<(AgentId, ChannelId), Arc<NotesController>>>,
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
    pub(crate) fn new(
        notes: Lifecycle<AgentNotes>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> Self {
        Self {
            notes: Arc::new(notes),
            events,
            controllers: Mutex::new(HashMap::new()),
            agents: Arc::clone(agents),
        }
    }

    /// The writer of the notes of `agent` in `channel` in this instance, made once it is first
    /// asked for and kept, as it holds the numbers handed out and the lock of its commits. Handed
    /// out without reading ahead - there are no notes before the first commit -, each read and
    /// write asked by the store in the work's name.
    pub(crate) async fn controller(
        &self,
        agent: AgentId,
        channel: ChannelId,
    ) -> Arc<NotesController> {
        let mut controllers = self.controllers.lock().await;
        let controller = controllers.entry((agent, channel)).or_insert_with(|| {
            Arc::new(NotesController::new(
                (agent, channel),
                &self.notes,
                &self.agents,
                &self.events,
            ))
        });
        Arc::clone(controller)
    }

    /// The notes of `agent` in `channel` as they are stored, read in the kernel's name - empty ones
    /// of nobody while it notes nothing: for the views, which decided already whom they are read
    /// for - the channel's board, the private notes its owner reads through the channels, those an
    /// agent knows of its other channels -, and read the chains alone. Without keeping a writer,
    /// as a view reads a channel's state (`ControllerManager::read_channel_state`).
    ///
    /// # Errors
    /// Whatever the store reports, but that there are none.
    pub(crate) async fn stored(
        &self,
        agent: AgentId,
        channel: ChannelId,
    ) -> StoreResult<AgentNotes> {
        let id = AgentNotesId::of(agent, channel);
        let stored = self.notes.store().get(&SecurityContext::system(), id).await.optional()?;
        Ok(stored.unwrap_or_else(|| AgentNotes::new(agent, channel, ActorId::None)))
    }

    /// Removes, in the kernel's name, the notes `filter` finds - all of them, no limit asked -,
    /// also those a purge that failed before marked deleted already, so that it is tried again -,
    /// and the writers kept of the agents and channels `keep` keeps not, whether they noted
    /// anything or not.
    async fn purge_all(
        &self,
        filter: Filter<NotesField>,
        keep: impl Fn(&(AgentId, ChannelId)) -> bool,
    ) -> StoreResult<()> {
        self.controllers.lock().await.retain(|of, _| keep(of));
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

/// An agent's notes go with it: removed, in the kernel's name, in every channel, when the agent is
/// purged.
#[async_trait]
impl KeptBehind<Agent> for NotesManager {
    async fn remove_behind(&self, agent: &Agent) -> StoreResult<()> {
        self.purge_all(Filter::eq(NotesField::Agent, agent.id), |(of, _)| *of != agent.id).await
    }
}

/// The notes noted in a channel go with it: removed, in the kernel's name, of every agent, when
/// the channel is purged with its session, or taken back as it is made.
#[async_trait]
impl KeptBehind<Channel> for NotesManager {
    async fn remove_behind(&self, channel: &Channel) -> StoreResult<()> {
        let filter = Filter::eq(NotesField::Channel, channel.id);
        self.purge_all(filter, |(_, of)| *of != channel.id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::session::SessionId;
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};

    /// Issue 677: the writer of an agent's notes in a channel goes with the channel, also where the
    /// agent noted nothing there - kept until then, as it holds the numbers handed out.
    #[tokio::test]
    async fn the_writer_of_notes_goes_with_its_channel_though_nothing_was_noted() {
        let policies = Policies::permitting_all();
        let persistence = Persistence::in_memory();
        let stores = EntityStores::open(&persistence, &policies).unwrap();
        let notes = persistence.entity_store::<AgentNotes>(&policies).unwrap();
        let events = Arc::new(EventBus::new(&policies));
        let lifecycle = Lifecycle::permitting(&notes, Arc::<EventBus>::clone(&events));
        let manager = NotesManager::new(lifecycle, &stores.agents, events);
        let (agent, channel) = (AgentId::new(), bare_channel(SessionId::new()));

        let first = manager.controller(agent, channel.id).await;
        let again = manager.controller(agent, channel.id).await;
        manager.remove_behind(&channel).await.unwrap();
        let after = manager.controller(agent, channel.id).await;

        assert!(Arc::ptr_eq(&first, &again), "kept while the channel is there");
        assert!(!Arc::ptr_eq(&first, &after), "gone with it");
    }
}
