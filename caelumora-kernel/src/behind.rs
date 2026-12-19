//! What is kept behind the kernel's kinds, by the kernel or a plugin (issues 518, 607, 639). The
//! kernel's own keepers are each a `KeptBehind` of the entity machinery's
//! (`caelumora_entity::behind`): the state store behind agents and channels, the lifecycle of
//! channels behind sessions. A plugin may keep something behind the kinds `KeepsBehind` names,
//! whose `Lifecycle` holds the kernel's own keepers first, then what the plugins registered
//! (`KernelBuilder::keeps_behind`).

use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::Agent;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::query::Query;
use caelumora_domain::scope::LiesIn;
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreResult, Stored};
use caelumora_entity::behind::KeptBehind;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;
use caelumora_store::{Deleted, StateStore};
use std::sync::Arc;

/// A kind of the kernel's that a plugin may keep something behind (`KernelBuilder::keeps_behind`):
/// one whose `Lifecycle` the builder makes once the plugins registered, so that what they keep
/// reaches it - agents and channels.
pub trait KeepsBehind: Stored {}

impl KeepsBehind for Agent {}

impl KeepsBehind for Channel {}

/// The state store, as what it keeps behind agents - their states in every channel - and behind
/// channels - their state, with what their actors keep in it.
pub(crate) struct States(pub(crate) Arc<dyn StateStore>);

#[async_trait]
impl KeptBehind<Agent> for States {
    async fn remove_behind(&self, agent: &Agent) -> StoreResult<()> {
        self.0.delete_held_by(ActorId::Agent(agent.id)).await
    }
}

#[async_trait]
impl KeptBehind<Channel> for States {
    async fn remove_behind(&self, channel: &Channel) -> StoreResult<()> {
        self.0.delete_channel(channel.id).await
    }
}

/// The channels of a session, as what lies behind it (issues 164, 639), by the lifecycle of
/// channels: hidden with it as it is deleted - a channel is reached only through its session -,
/// and purged with it, each with what is kept behind it and the group of its participants: those
/// it lists and those deleted from it before.
pub(crate) struct SessionChannels(pub(crate) Arc<Lifecycle<Channel>>);

#[async_trait]
impl KeptBehind<Session> for SessionChannels {
    async fn remove_behind(&self, session: &Session) -> StoreResult<()> {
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
