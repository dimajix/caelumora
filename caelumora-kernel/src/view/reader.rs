//! How the views serve the readers of the API (issue 516): each reader is the part of a view an
//! agent's work reads through (`caelumora_api::reader`).

use super::{ChannelView, ParticipantView, SessionView};
use async_trait::async_trait;
use caelumora_api::content::ByteStream;
use caelumora_api::reader::ViewResult;
use caelumora_api::reader::{ChannelReader, ParticipantReader, SessionReader};
use caelumora_domain::actor::{ActorDescription, ActorId};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::{Classification, Place};
use caelumora_domain::content::{ContentId, ContentRef};
use caelumora_domain::history::{HistoryField, HistoryPage};
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::project::ProjectId;
use caelumora_domain::query::Filter;
use caelumora_domain::session::SessionId;
use caelumora_domain::value::language::Language;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::text::{Briefing, Summary};

#[async_trait]
impl SessionReader for SessionView {
    fn id(&self) -> SessionId {
        SessionView::id(self)
    }

    fn name(&self) -> &Name {
        SessionView::name(self)
    }

    fn project(&self) -> ProjectId {
        SessionView::project(self)
    }

    fn summary(&self) -> Option<&Summary> {
        SessionView::summary(self)
    }

    fn briefing(&self) -> Option<&Briefing> {
        SessionView::briefing(self)
    }

    fn place(&self) -> Option<&Place> {
        self.views().viewer().place()
    }

    async fn channel(&self, id: ChannelId) -> ViewResult<Box<dyn ChannelReader>> {
        Ok(Box::new(SessionView::channel(self, id).await?))
    }

    async fn channel_named(&self, name: &str) -> ViewResult<Box<dyn ChannelReader>> {
        Ok(Box::new(SessionView::channel_named(self, name).await?))
    }

    async fn channels(&self) -> Vec<Box<dyn ChannelReader>> {
        let channels = SessionView::channels(self).await;
        channels.into_iter().map(|channel| Box::new(channel) as Box<dyn ChannelReader>).collect()
    }

    async fn privacy_of(&self, id: SessionId) -> ViewResult<Option<SessionPrivacy>> {
        self.views().privacy_of(id).await
    }
}

#[async_trait]
impl ChannelReader for ChannelView {
    fn id(&self) -> ChannelId {
        ChannelView::id(self)
    }

    fn name(&self) -> &Name {
        ChannelView::name(self)
    }

    fn classification(&self) -> &Classification {
        ChannelView::classification(self)
    }

    fn summary(&self) -> Option<&Summary> {
        ChannelView::summary(self)
    }

    fn briefing(&self) -> Option<&Briefing> {
        ChannelView::briefing(self)
    }

    fn effective_language(&self) -> Option<&Language> {
        ChannelView::effective_language(self)
    }

    fn session(&self) -> &dyn SessionReader {
        ChannelView::session(self)
    }

    async fn participants(&self) -> Vec<Box<dyn ParticipantReader>> {
        let participants = ChannelView::participants(self).await;
        participants
            .into_iter()
            .map(|participant| Box::new(participant) as Box<dyn ParticipantReader>)
            .collect()
    }

    async fn participant(&self, actor: ActorId) -> ViewResult<Box<dyn ParticipantReader>> {
        Ok(Box::new(ChannelView::participant(self, actor).await?))
    }

    async fn visible_from(&self) -> ViewResult<Position> {
        ChannelView::visible_from(self).await
    }

    async fn history_page_of(
        &self,
        before: Option<Position>,
        limit: usize,
        filter: Option<Filter<HistoryField>>,
    ) -> ViewResult<HistoryPage> {
        ChannelView::history_page_of(self, before, limit, filter).await
    }

    async fn message(&self, id: MessageId) -> ViewResult<Message> {
        ChannelView::message(self, id).await
    }

    async fn attachment(&self, message: MessageId, id: ContentId) -> ViewResult<ContentRef> {
        ChannelView::attachment(self, message, id).await
    }

    async fn attachment_content(
        &self,
        message: MessageId,
        id: ContentId,
    ) -> ViewResult<(ContentRef, u64, ByteStream)> {
        ChannelView::attachment_content(self, message, id).await
    }
}

#[async_trait]
impl ParticipantReader for ParticipantView {
    fn id(&self) -> ActorId {
        ParticipantView::id(self)
    }

    fn name(&self) -> Option<&Name> {
        ParticipantView::name(self)
    }

    async fn describe(&self) -> ViewResult<Option<ActorDescription>> {
        ParticipantView::describe(self).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::view::testing::*;
    use caelumora_api::reader::SessionReader;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::user::testing::make_user;
    use caelumora_security::SecurityContext;
    use caelumora_store::testing::record_users;
    use std::sync::Arc;

    #[tokio::test]
    async fn a_reader_knows_the_privacy_of_its_session_and_looks_up_others() {
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::privacy::PrivacyConfig;

        let kernel = owned_kernel(Default::default());

        let (alice, carol) = (make_user("alice"), make_user("carol"));
        let (alice_id, carol_id) = (ActorId::User(alice.id), ActorId::User(carol.id));
        let alice_ctx = SecurityContext::new(alice_id, Default::default(), Default::default());

        let mut hers = make_session("hers", alice.id);
        hers.participants = record_users(kernel.entity_stores(), &[&alice]).await;
        hers.privacy = PrivacyConfig::SameOwner;
        let hers = create(&kernel, &alice_ctx, hers).await.unwrap();
        let theirs = make_session("theirs", carol.id);
        persist(
            &kernel,
            &SecurityContext::new(carol_id, Default::default(), Default::default()),
            theirs.clone(),
            &mut [main_channel(&theirs)],
        )
        .await;

        let channel = Arc::clone(&hers.channels()[0]);
        let session = read_from(&channel, alice_id).await.expect("hers to read");
        let stranger = ActorId::Agent(AgentId::new());
        assert!(
            read_from(&channel, stranger).await.is_err(),
            "reached by who may read it alone (issue 304)"
        );

        let own = &session.place().expect("read from its channel").session;
        assert_eq!((own.policy, own.owner), (PrivacyConfig::SameOwner, alice_id));
        assert_eq!(own.people, [alice.id].into_iter().collect(), "its users and its owner");
        let other = session.privacy_of(theirs.id).await.unwrap().expect("stored, running or not");
        assert_eq!(
            (other.policy, other.owner),
            (PrivacyConfig::Private, carol_id),
            "even a session the reader may not read"
        );
        assert!(session.privacy_of(SessionId::new()).await.unwrap().is_none(), "one that is gone");
        kernel.stop_session(&SecurityContext::system(), hers.id()).await.unwrap();
    }
}
