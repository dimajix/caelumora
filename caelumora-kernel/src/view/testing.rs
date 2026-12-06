//! What the views' tests share: viewers, sessions stored with their channels, channels like
//! another, agents, and how what a channel shows is read in them.

use super::*;
use crate::channel::ChannelLoop;
use crate::session::testing::*;
use caelumora_api::reader::ChannelReader;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::{Agent, Personality, PersonalityKind};
use caelumora_domain::channel::testing::founded;
use caelumora_domain::channel::Channel;
use caelumora_domain::history::{HistoryEntry, HistoryPage};
use caelumora_domain::message::Message;
use caelumora_domain::session::Session;
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::Name;
use caelumora_store::testing::stored_agent;

/// All of the history `view` shows, as one page.
pub(super) async fn whole(view: &dyn ChannelReader) -> ViewResult<HistoryPage> {
    view.history_page_of(None, 10_000, None).await
}

/// The messages of `page`.
pub(super) fn messages(page: &HistoryPage) -> Vec<Message> {
    page.entries().filter_map(HistoryEntry::said).cloned().collect()
}

pub(super) fn as_user(id: UserId) -> Viewer {
    Viewer::new(SecurityContext::new(ActorId::User(id), Default::default(), Default::default()))
}

/// `session` with `channels`, stored as the kernel stores a brand-new one (`persist`), the
/// participants of each channel joined as its founders (`founded`): the session as stored, and
/// `channels` then as stored, too.
pub(super) async fn stored(kernel: &Kernel, session: Session, channels: &mut [Channel]) -> Session {
    let session = persist(kernel, &SecurityContext::system(), session, channels).await;
    for channel in channels.iter() {
        kernel.state_store().put(channel.id, &mut founded(channel)).await.unwrap();
    }
    session
}

/// Another channel like `template`, named `name`: an id of its own,
/// read by its own participants.
pub(super) fn like(template: &Channel, name: &str) -> Channel {
    let id = ChannelId::new();
    Channel {
        id,
        name: Name::new(name).unwrap(),
        security_attributes: Channel::attributes_of(id, template.security_attributes.owner_id),
        ..template.clone()
    }
}

pub(super) async fn an_agent_of(stores: &EntityStores, owner: ActorId) -> Agent {
    an_agent_of_kind(stores, owner, Default::default()).await
}

pub(super) async fn an_agent_of_kind(
    stores: &EntityStores,
    owner: ActorId,
    kind: PersonalityKind,
) -> Agent {
    stored_agent(stores, "Helper", Personality { kind, ..make_personality("plain") }, owner).await
}

/// The session of `channel` as `actor` reads it from there, at the channel's classification,
/// in its own name - as the work of an agent reads it (`AgentRuntime`, issue 163).
pub(super) async fn read_from(channel: &ChannelLoop, actor: ActorId) -> ViewResult<SessionView> {
    let session = channel.session_loop().expect("its session runs");
    let from = Place::of(&channel.channel(), session.privacy());
    let context = SecurityContext::new(actor, session.id(), channel.id());
    session.views(Viewer::from_place(context, from)).session(session.id()).await
}
