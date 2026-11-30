//! How the controllers this instance shares follow the changes made elsewhere (issues 121, 502):
//! announced on the event bus, or read anew where their announcements were lost.

use super::registry::LiveRegistry;
use async_trait::async_trait;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::store::{NoEntity, StoreResult, Stored, Updatable};
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tracing::warn;

/// The id of the document a `SharedController` holds.
pub(super) type IdOf<C> = <<C as SharedController>::Document as Stored>::Id;

/// A controller this instance shares among all that use it - of an agent, a user, a workspace or
/// a project -, which follows the changes of its document made elsewhere. A personality is shared
/// too, but follows nothing: no change of one is announced, and it is read anew whenever it is
/// asked for (`ControllerManager::live_personality`).
#[async_trait]
pub(super) trait SharedController: Send + Sync + 'static {
    /// The kind of document it holds.
    type Document: Updatable<Within = NoEntity>;

    /// The id of the document whose change `event` announces, if it is one this kind follows: by
    /// default an update of its document.
    fn changed(event: &GlobalEvent) -> Option<IdOf<Self>> {
        event
            .about::<Self::Document>()
            .filter(|(_, change)| {
                change.update::<<Self::Document as Updatable>::Update>().is_some()
            })
            .map(|(id, _)| id)
    }

    /// The id of the document it holds.
    fn id(&self) -> IdOf<Self>;

    /// Takes over the change `event` announces, made elsewhere and already stored there.
    ///
    /// # Errors
    /// Whatever the store reports where the document is read anew; it is then unchanged.
    async fn follow(&self, event: &GlobalEvent) -> StoreResult<()>;

    /// Reads the document anew as stored, for changes whose announcements were lost (issue 502).
    ///
    /// # Errors
    /// Whatever the store reports; it is then unchanged.
    async fn catch_up(&self) -> StoreResult<()>;
}

/// The live registry of a kind of shared controller, as the follower asks it.
#[async_trait]
pub(super) trait Follows: Send + Sync {
    /// Has the live controller `event` is about take it over, if one lives.
    async fn take(&self, event: &GlobalEvent);

    /// Has every live controller read anew as stored. One that cannot be read is logged and stays
    /// as it was.
    async fn catch_up(&self);
}

#[async_trait]
impl<C: SharedController> Follows for LiveRegistry<IdOf<C>, C> {
    async fn take(&self, event: &GlobalEvent) {
        let Some(id) = C::changed(event) else { return };
        // Taken over without holding the registry.
        if let Some(controller) = self.live(&id).await {
            if let Err(e) = controller.follow(event).await {
                let kind = <C::Document as Stored>::KIND;
                warn!(%kind, %id, "A change made elsewhere could not be taken over: {e}");
            }
        }
    }

    async fn catch_up(&self) {
        for controller in self.all_live().await {
            if let Err(e) = controller.catch_up().await {
                let kind = <C::Document as Stored>::KIND;
                warn!(%kind, id = %controller.id(), "It could not be read again: {e}");
            }
        }
    }
}

/// Follows `events` for the live controllers of `registries` in a task of its own: each event is
/// taken into the live controller it is about, if one lives; events it fell behind on are made up
/// for by reading every live controller anew (issue 502).
pub(super) fn follow(mut events: Receiver<Arc<GlobalEvent>>, registries: Vec<Arc<dyn Follows>>) {
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    for registry in &registries {
                        registry.take(&event).await;
                    }
                }
                Err(RecvError::Lagged(lost)) => {
                    warn!("The controllers lost {lost} events and are read again");
                    for registry in &registries {
                        registry.catch_up().await;
                    }
                }
                Err(RecvError::Closed) => return,
            }
        }
    });
}
