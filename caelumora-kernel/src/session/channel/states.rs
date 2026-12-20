//! `ChannelStates`: the states of the channels in this instance, written by one controller each.

use crate::session::channel::{ChannelController, ChannelStateController};
use caelumora_domain::channel::{ChannelId, ChannelState};
use caelumora_domain::store::StoreResult;
use caelumora_entity::registry::LiveRegistry;
use caelumora_store::StateStore;
use std::fmt;
use std::sync::Arc;

/// The states of the channels in this instance, written by one controller each.
///
/// A controller is held by whoever runs the channel or writes its state, and loaded anew once
/// nobody does. Nobody else in this instance changes a channel's state, so the controllers follow
/// no change announced.
pub(crate) struct ChannelStates {
    store: Arc<dyn StateStore>,
    controllers: LiveRegistry<ChannelId, ChannelStateController>,
}

impl fmt::Debug for ChannelStates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelStates").finish_non_exhaustive()
    }
}

impl ChannelStates {
    /// The states `store` keeps.
    pub fn new(store: Arc<dyn StateStore>) -> Self {
        Self { store, controllers: LiveRegistry::default() }
    }

    /// The controller of the state of the channel whose document `channel` holds: the one that
    /// lives, or one loaded, once however many ask at the same time.
    ///
    /// It announces through `channel`, the instance's one controller of the document
    /// (`SessionManager::channel_controller`).
    ///
    /// # Errors
    /// Whatever the store reports.
    pub async fn controller(
        &self,
        channel: &Arc<ChannelController>,
    ) -> StoreResult<Arc<ChannelStateController>> {
        let load = || ChannelStateController::load(Arc::clone(&self.store), Arc::clone(channel));
        self.controllers.get_or_load(channel.id(), load).await
    }

    /// What `read` reads of the state of channel `id`, whether the channel runs or not.
    ///
    /// It is read of the controller that lives, else as the document is stored, without its
    /// history (`StateStore::get_document`); a channel without a state has a new one. Keeps no
    /// controller and writes nothing.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub async fn read<R>(
        &self,
        id: ChannelId,
        read: impl FnOnce(&ChannelState) -> R,
    ) -> StoreResult<R> {
        if let Some(live) = self.controllers.live(&id).await {
            return Ok(live.read(read).await);
        }
        let stored = self.store.get_document::<ChannelState>(id).await?;
        Ok(read(&stored.unwrap_or_else(|| ChannelState::new(id))))
    }
}
