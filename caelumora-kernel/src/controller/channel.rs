//! `ChannelController`: the one writer of a channel's document in this instance.

use super::check_restricting;
use super::document::LiveDocument;
use crate::group::keep_participants;
use crate::lifecycle::Lifecycle;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::{
    self, Channel, ChannelId, ChannelUpdateEvent, Participant, Said, ThreadId,
};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::{EventPublisher, GlobalEvent};
use caelumora_domain::group::Group;
use caelumora_domain::removal::Removal;
use caelumora_domain::security::Subject;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::value::name::Name;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStores;
use std::sync::Arc;
use tracing::error;

/// The one writer of a channel's document (issue 70): changes are stored first - where the
/// permission is checked, on the channel's own attributes - and only then taken over live and
/// announced.
#[derive(Debug)]
pub struct ChannelController {
    channel: LiveDocument<Channel>,
    /// The lifecycle of groups, by which the group of its participants follows them.
    groups: Lifecycle<Group>,
}

impl ChannelController {
    pub(crate) fn new(
        channel: Channel,
        event_publisher: Arc<dyn EventPublisher>,
        stores: &EntityStores,
    ) -> Self {
        Self {
            channel: LiveDocument::new(
                (channel.session_id, channel.id),
                channel,
                Arc::clone(&stores.channels),
                Arc::clone(&stores.groups),
                Arc::clone(&event_publisher),
            ),
            groups: Lifecycle::new(&stores.groups, event_publisher),
        }
    }

    /// Takes `channel` over as it now stands (`LiveDocument::take_over`): as the channel starts
    /// here, or is changed while it does not run (issue 658).
    pub(super) async fn take_over(&self, channel: Channel) {
        self.channel.take_over(channel).await;
    }

    /// The channel as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub(crate) fn load(&self) -> Arc<Channel> {
        self.channel.load()
    }

    pub(crate) fn id(&self) -> ChannelId {
        self.channel.address().1
    }

    pub(crate) fn name(&self) -> Name {
        self.channel.load().name.clone()
    }

    /// The classification of the channel's contents (issue 133), as `update_classification` sets
    /// it.
    pub(crate) fn classification(&self) -> Classification {
        self.channel.load().classification.clone()
    }

    /// Renames the channel on behalf of `ctx` (`UpdateChannel`).
    ///
    /// # Errors
    /// `StoreError::Invalid` if `new_name` is no name, otherwise whatever
    /// the store reports, `StoreError::PermissionDenied` included; the
    /// channel is then unchanged.
    pub async fn update_name(&self, ctx: &SecurityContext, new_name: &str) -> StoreResult<()> {
        let event = ChannelUpdateEvent::NameChanged(new_name.to_string());
        self.update(ctx, &event).await
    }

    /// Reclassifies the channel on behalf of `ctx` (`UpdateChannel`; whether
    /// it may be reclassified at all is `procedure::channel::reclassify`'s to
    /// ask, issue 133).
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` included;
    /// the channel is then unchanged.
    pub(crate) async fn update_classification(
        &self,
        ctx: &SecurityContext,
        classification: Classification,
    ) -> StoreResult<()> {
        let event = ChannelUpdateEvent::ClassificationChanged(classification);
        self.update(ctx, &event).await
    }

    /// Has the channel's conversation held in `language` - or in none in
    /// particular - on behalf of `ctx` (`UpdateChannel`, issue 56). Its agents are told from their
    /// next turn on; nothing said before is translated.
    ///
    /// # Errors
    /// `StoreError::Invalid` if `language` is no language tag, otherwise
    /// whatever the store reports, `StoreError::PermissionDenied` included;
    /// the channel is then unchanged.
    pub async fn update_language(
        &self,
        ctx: &SecurityContext,
        language: Option<&str>,
    ) -> StoreResult<()> {
        let event = ChannelUpdateEvent::LanguageChanged(language.map(String::from));
        self.update(ctx, &event).await
    }

    /// Sets whether the channel uses the workspace of its session (issue
    /// 251) on behalf of `ctx` (`UpdateChannel`). It permits nothing the classifications refuse; it
    /// takes effect with the next use.
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied`
    /// included; the channel is then unchanged.
    pub async fn update_uses_workspace(
        &self,
        ctx: &SecurityContext,
        uses: bool,
    ) -> StoreResult<()> {
        self.update(ctx, &ChannelUpdateEvent::UsesWorkspaceChanged(uses)).await
    }

    /// Sets what the channel restricts of the tool calls made in it (issue
    /// 13) on behalf of `ctx` (`UpdateChannel`): `rules` replace those it
    /// had. They apply to the next call of any agent in it.
    ///
    /// # Errors
    /// `StoreError::Validation` if a rule does not only ask or deny
    /// (`ApprovalRule::check_restricting`), otherwise whatever the store
    /// reports; the channel is then unchanged.
    pub async fn update_approval_rules(
        &self,
        ctx: &SecurityContext,
        rules: Vec<ApprovalRule>,
    ) -> StoreResult<()> {
        check_restricting(&rules)?;
        self.update(ctx, &ChannelUpdateEvent::ApprovalRulesChanged(rules)).await
    }

    /// Adds `participant` to the channel on behalf of `ctx` (issue 46), as `Channel::take_in` takes
    /// one in - no longer a former participant, their invitation used up (issue 563). How much of
    /// the history it is given is the history's to record (`HistoryShared`, issue 417). Stored
    /// first (`UpdateChannel`), then the group of its participants follows, so that the newcomer
    /// may read it (issue 286), then taken over and announced (`channel::JOINED`) - only where they
    /// were not listed before, as a leave is announced only where they were (issue 564). Answers
    /// the channel as it was before, for [`Self::roll_back_participant_addition`].
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` included;
    /// the channel is then unchanged.
    pub(crate) async fn add_participant(
        &self,
        ctx: &SecurityContext,
        participant: Participant,
    ) -> StoreResult<Channel> {
        let mut writing = self.channel.write().await;
        let id = participant.actor_id();
        let ((before, joined), channel) = writing
            .change(ctx, |channel| {
                let before = channel.clone();
                let joined = channel.take_in(participant.clone());
                Ok((before, joined))
            })
            .await?;
        self.keep_participants(&channel).await;
        if let Some(event) = self.joined_or_left_event(id, true).filter(|_| joined) {
            writing.announce(event, &channel);
        }
        Ok(before)
    }

    /// Rolls back adding `participant` (`add_participant`), in the kernel's name - adding it was
    /// permitted -, as `before`, the channel as it was before, had them (`Channel::undo_take_in`):
    /// out of it again, a former participant again if they were one, their invitation given back;
    /// nothing if they were let go meanwhile. The group of its participants follows, and a leave
    /// is announced where the addition announced a join that changed who is listed. Unlike the
    /// other `roll_back_…` steps it answers what the store reports, for its caller to log, as the
    /// controller's other operations do.
    ///
    /// # Errors
    /// Whatever the store reports; the channel is then unchanged.
    pub(crate) async fn roll_back_participant_addition(
        &self,
        participant: ActorId,
        before: &Channel,
    ) -> StoreResult<()> {
        let mut writing = self.channel.write().await;
        let (left, channel) = writing
            .change(&SecurityContext::system(), |channel| {
                Ok(channel.undo_take_in(participant, before))
            })
            .await?;
        self.keep_participants(&channel).await;
        if let Some(event) = self.joined_or_left_event(participant, false).filter(|_| left) {
            writing.announce_also_to(event, &channel, [Subject::Actor(participant)]);
        }
        Ok(())
    }

    /// Removes `participant` from the channel on behalf of `ctx` (issue 46) and returns it: let go
    /// as `Channel::let_go` lets one go, kept as a former participant, removed by `by` now (issue
    /// 164): who removed them, which need not be `ctx`'s caller, in whose name it is stored. The
    /// announcement (`channel::LEFT`) is delivered to whoever was removed besides the participants
    /// (issue 23): they are no participant any more when it is delivered.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `participant` takes no part in the channel;
    /// whatever the store reports otherwise.
    pub(crate) async fn remove_participant(
        &self,
        ctx: &SecurityContext,
        participant: ActorId,
        by: ActorId,
    ) -> StoreResult<Participant> {
        let mut writing = self.channel.write().await;
        let (removed, channel) = writing
            .change(ctx, |channel| {
                channel.let_go(participant, Removal::now(by)).ok_or_else(|| StoreError::NotFound {
                    entity: "participant",
                    id: participant.to_string(),
                })
            })
            .await?;
        self.keep_participants(&channel).await;
        if let Some(event) = self.joined_or_left_event(participant, false) {
            writing.announce_also_to(event, &channel, [Subject::Actor(participant)]);
        }
        Ok(removed)
    }

    /// Says what the channel is for (issue 245) on behalf of `ctx`
    /// (`UpdateChannel`): `summary` and `briefing` replace what it said - a
    /// missing or empty one removes it. They reach its agents with their
    /// next turn.
    ///
    /// # Errors
    /// `StoreError::Invalid` if one does not fit (`Channel::describe`),
    /// otherwise whatever the store reports; the channel is then unchanged.
    pub async fn update_description(
        &self,
        ctx: &SecurityContext,
        summary: Option<&str>,
        briefing: Option<&str>,
    ) -> StoreResult<()> {
        self.update(
            ctx,
            &ChannelUpdateEvent::DescriptionChanged {
                summary: summary.map(String::from),
                briefing: briefing.map(String::from),
            },
        )
        .await
    }

    /// Announces that agent `agent` left the channel, or came back to it,
    /// without the document changing (issue 314): deleted, it rests in the
    /// channel as a former participant; restored, it takes part again. Announced
    /// as a leave or a join is, to whoever reads the channel.
    pub(crate) fn announce_resting(&self, agent: AgentId, resting: bool) {
        if let Some(event) = self.joined_or_left_event(ActorId::Agent(agent), !resting) {
            self.channel.announce(event);
        }
    }

    /// Announces that a message was said in the channel and is stored -
    /// `said`, with its thread (issues 404, 557): to whoever reads the
    /// channel, as it is classified - who would read the message in its
    /// history.
    pub(crate) fn announce_said(&self, said: &Said) {
        self.channel.announce(GlobalEvent::custom::<Channel>(
            self.channel.address(),
            channel::SAID,
            said,
        ));
    }

    /// Announces that what waits for the user `user` in the channel changed - `waiting_changed`,
    /// naming them (issue 594): to whoever reads the channel, which tells nothing of what waits.
    pub(crate) fn announce_waiting_changed(&self, user: ActorId) {
        self.channel.announce(GlobalEvent::custom::<Channel>(
            self.channel.address(),
            channel::WAITING_CHANGED,
            &user,
        ));
    }

    /// Announces that the delegation into `thread` was let go (issue 598,
    /// `channel::DELEGATION_LET_GO`): the thread in the change's data, to be closed with the agent
    /// it owns.
    pub(crate) fn announce_delegation_let_go(&self, thread: ThreadId) {
        self.channel.announce(GlobalEvent::custom::<Channel>(
            self.channel.address(),
            channel::DELEGATION_LET_GO,
            &thread,
        ));
    }

    /// The event announcing that `participant` joined or left.
    fn joined_or_left_event(&self, participant: ActorId, joined: bool) -> Option<GlobalEvent> {
        let name = if joined { channel::JOINED } else { channel::LEFT };
        match participant {
            ActorId::Agent(_) | ActorId::User(_) => {
                Some(GlobalEvent::custom::<Channel>(self.channel.address(), name, &participant))
            }
            _ => None,
        }
    }

    /// Lets the group of the participants of `channel` follow them, in the kernel's name (issue
    /// 286): the change of the participants was permitted and is stored. A failure is logged and
    /// corrected by the next change, which derives the group anew.
    async fn keep_participants(&self, channel: &Channel) {
        if let Err(e) = keep_participants(&self.groups, Group::of_channel(channel)).await {
            error!(channel = %channel.id, "The group of the channel's participants does not follow them: {e}");
        }
    }

    /// Applies `event` on behalf of `ctx` (`LiveDocument::update`): stored,
    /// taken over and announced - to who reached the channel as it was,
    /// too, so that who no longer does learns so (issue 312).
    ///
    /// # Errors
    /// `StoreError::Invalid` if what it says does not fit, otherwise
    /// whatever the store reports.
    async fn update(&self, ctx: &SecurityContext, event: &ChannelUpdateEvent) -> StoreResult<()> {
        self.channel.update(ctx, event).await.map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::is_forbidden;
    use crate::session::testing::{
        create, owned_kernel, running_session_of_a_user, spec, test_kernel,
    };
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_store::testing::record_users;

    /// Issue 564: a join is announced where who is listed changed, not for one added again - a
    /// listed agent whose actor did not run, or two takings-in of one participant racing. The
    /// channel's document is stored alone, without a session: the test is about what its
    /// controller stores and announces. The controller is made as the kernel makes it
    /// (`ControllerManager::channel_controller`), and what it announces read from the bus.
    #[tokio::test]
    async fn one_added_again_is_not_announced_again() {
        let kernel = test_kernel();
        let system = SecurityContext::system();
        let mut channel = make_channel(SessionId::new(), "main");
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let controller = kernel.controller_manager().channel_controller(channel).await;
        let bob = UserId::new();
        let mut events = kernel.event_bus().subscribe_all();

        controller.add_participant(&system, Participant::User(bob)).await.expect("added");
        controller.add_participant(&system, Participant::User(bob)).await.expect("added again");

        let joins = events
            .drain()
            .await
            .iter()
            .filter(|e| {
                let joined =
                    e.about::<Channel>().and_then(|(_, c)| c.data::<ActorId>(channel::JOINED));
                joined == Some(ActorId::User(bob))
            })
            .count();
        assert_eq!(joins, 1, "announced once");
        assert!(controller.load().lists(ActorId::User(bob)), "listed");
    }

    #[tokio::test]
    async fn a_channel_is_not_renamed_to_a_name_its_session_has() {
        // Kept by the store (issue 250): in another session the name is
        // free, which the store suite says.
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let side = session.create_channel(&ctx, spec("side", vec![])).await.unwrap();

        let refused =
            side.controller().update_name(&ctx, "Main").await.expect_err("the session has a main");
        assert!(matches!(refused, StoreError::NameTaken { entity: "channel" }), "{refused}");
        assert_eq!(side.name().as_str(), "side", "unchanged");
        assert_eq!(
            kernel.entity_stores().channels.get(&ctx, side.id()).await.unwrap().name.as_str(),
            "side",
            "also as stored"
        );
        side.controller().update_name(&ctx, "Side").await.expect("its own name, written otherwise");
        assert_eq!(side.name().as_str(), "Side");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn renaming_a_channel_is_stored_and_only_the_owner_may() {
        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let users = (make_user("alice"), make_user("bob"));
        let (alice, bob) = (ActorId::User(users.0.id), ActorId::User(users.1.id));
        let as_user = |actor| SecurityContext::new(actor, Default::default(), Default::default());
        let mut session = make_session("hers", users.0.id);
        session.participants = record_users(kernel.entity_stores(), &[&users.0, &users.1]).await;
        let running = create(&kernel, &as_user(alice), session).await.unwrap();
        let main = running.channel_named("main").unwrap();

        let refused = main
            .controller()
            .update_name(&as_user(bob), "bobs")
            .await
            .expect_err("a contributor may not");
        assert!(is_forbidden(&refused.into()), "refused");
        assert_eq!(main.name(), "main", "unchanged");

        main.controller().update_name(&as_user(alice), "lobby").await.expect("the owner may");
        assert_eq!(main.name(), "lobby");
        assert_eq!(
            stores.channels.get(&as_user(alice), main.id()).await.unwrap().name,
            "lobby",
            "stored, not only in memory"
        );
        kernel.stop_session(&SecurityContext::system(), running.id()).await.unwrap();
    }
}
