//! The dependents of the kernel's kinds, the kernel's own.
//!
//! Each is a `Dependent` of the entity machinery's (`caelumora_entity::dependent`). The kernel's
//! own are:
//!
//! - the state store, a dependent of channels;
//! - the lifecycle of channels, a dependent of sessions.
//!
//! The lifecycle of channels purges the dependents of channels the plugins of the microkernel
//! provide after the kernel's own.

use async_trait::async_trait;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::query::Query;
use caelumora_domain::scope::Holding;
use caelumora_domain::session::Session;
use caelumora_domain::store::StoreResult;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;
use caelumora_store::{Deleted, StateStore};
use std::sync::Arc;

/// The state store, as a dependent of channels: it keeps a channel's state with what its actors
/// keep in it.
pub(crate) struct States(pub(crate) Arc<dyn StateStore>);

#[async_trait]
impl Dependent<Channel> for States {
    async fn purge(&self, channel: &Channel) -> StoreResult<()> {
        self.0.delete_channel(channel.id).await
    }
}

/// The channels of a session, as a dependent of it, by the lifecycle of channels.
///
/// They are hidden with the session as it is deleted, since a channel is reached only through its
/// session. They are purged with it, each with its own dependents and the group of its
/// participants: those it lists and those deleted from it before.
pub(crate) struct SessionChannels(pub(crate) Arc<Lifecycle<Channel>>);

#[async_trait]
impl Dependent<Session> for SessionChannels {
    async fn purge(&self, session: &Session) -> StoreResult<()> {
        let system = SecurityContext::system();
        let of_it = Query::filtered(Channel::lying_in(session));
        let deleted = self.0.store().list_deleted(&system, &of_it).await?.items;
        let deleted = deleted.into_iter().map(|Deleted { entity, .. }| entity.id);
        let channels: Vec<ChannelId> = session.channels.iter().copied().chain(deleted).collect();
        for channel in channels {
            self.0.purge_for_good(channel).await?;
        }
        Ok(())
    }
}
