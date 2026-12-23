//! `ChannelController`: the one writer of a channel's document in this instance.

use crate::session::channel::ChannelError;
use crate::session::controller::check_restricting;
use crate::session::require_classification;
use anyhow::Result;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::{
    self, Channel, ChannelId, ChannelUpdateEvent, Participant, Said, ThreadId,
};
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::group::GroupId;
use caelumora_domain::removal::Removal;
use caelumora_domain::security::Subject;
use caelumora_domain::store::{StoreError, StoreResult};
use caelumora_domain::value::name::Name;
use caelumora_entity::document::LiveDocument;
use caelumora_entity::registry::LiveRegistry;
use caelumora_groups::ParticipantGroups;
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::{SecurityContext, RECLASSIFY};
use std::convert::Infallible;
use std::future;
use std::sync::Arc;

/// The one writer of a channel's document (issue 70): changes are stored first - where the
/// permission is checked, on the channel's own attributes, and where the change asks more than the
/// store does, asked by the controller before it (reclassifying it) - and only then taken over live
/// and announced.
#[derive(Debug)]
pub struct ChannelController {
    channel: LiveDocument<Channel>,
    /// Whether a classification the channel is given may be given at all (`require_classifiable`).
    /// Who may reclassify it is asked of its document.
    confidentiality: Arc<dyn ConfidentialityPolicy>,
    /// The groups of participants, which follow the channel's document, and which taking someone
    /// out of it takes them out of first (`ParticipantGroups::removing`, issue 679).
    participants: Arc<ParticipantGroups>,
}

impl ChannelController {
    /// The writer of the live `channel`, made by the lifecycle of channels, whose part
    /// `participants` is, asking `confidentiality` whether a classification may be given at all.
    ///
    /// It takes a participant out of `participants` before the document, as
    /// `SessionController::new` does.
    pub fn new(
        channel: LiveDocument<Channel>,
        confidentiality: Arc<dyn ConfidentialityPolicy>,
        participants: Arc<ParticipantGroups>,
    ) -> Self {
        Self { channel, confidentiality, participants }
    }

    /// The one controller of `channel` that `registry` holds, with `channel` taken over as it now
    /// stands, or the one `made` makes.
    ///
    /// The document is taken over apart from the registry, since that waits for a change under way,
    /// which the registry is not held for.
    pub async fn shared_in(
        registry: &LiveRegistry<ChannelId, Self>,
        channel: Channel,
        made: impl FnOnce() -> Self,
    ) -> Arc<Self> {
        let made = || future::ready(Ok::<_, Infallible>(made()));
        let Ok(controller) = registry.get_or_load(channel.id, made).await;
        controller.channel.take_over(channel).await;
        controller
    }

    /// The channel as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<Channel> {
        self.channel.load()
    }

    pub fn id(&self) -> ChannelId {
        self.channel.address().1
    }

    pub fn name(&self) -> Name {
        self.channel.load().name.clone()
    }

    /// The classification of the channel's contents (issue 133), as `set_classification` sets it.
    pub fn classification(&self) -> Classification {
        self.channel.load().classification.clone()
    }

    /// Renames the channel on behalf of `ctx` (`UpdateChannel`, asked by the store), as every kind
    /// is renamed (`Writing::rename`, issue 638).
    ///
    /// # Errors
    /// `StoreError::Invalid` if the name is no name, `NameTaken` if another of its kind has it in
    /// its scope, otherwise whatever the store reports, `PermissionDenied` included; it is then
    /// unchanged.
    pub async fn set_name(&self, ctx: &SecurityContext, new_name: &str) -> StoreResult<()> {
        self.channel.write(ctx).await.rename(new_name).await
    }

    /// Nothing if the channel, as it stands, may be reclassified as `classification` on behalf of
    /// `ctx` (issue 133): asked as `ReclassifyChannel` - its owner's -, the classification one that
    /// can be given at all. For whoever must know it ahead - reclassifying it asks its
    /// participants' clearance after it (`session::procedure::channel::reclassify`) -, and asked
    /// again as it is stored (`set_classification`). Answers `anyhow`, as the channel's questions
    /// do (`channel::require_opening`), since the channel's errors and the session's meet in it.
    ///
    /// # Errors
    /// `ChannelError::Forbidden` if `ctx` may not reclassify it,
    /// `SessionError::ClassificationRefused` if `classification` names compartments that are not
    /// configured, as creating a channel refuses it (`session::require_classification`).
    pub(crate) async fn require_reclassifying(
        &self,
        ctx: &SecurityContext,
        classification: &Classification,
    ) -> Result<()> {
        self.asked_reclassifying(&self.load(), ctx, classification).await
    }

    /// Reclassifies the channel on behalf of `ctx` (issue 133): asked as `require_reclassifying`
    /// asks, under the lock of its writing, then stored (`UpdateChannel`, asked by the store) and
    /// announced. Whether its participants are cleared for it is the caller's to have asked, as it
    /// concerns them (`session::procedure::channel::reclassify`).
    ///
    /// # Errors
    /// As `require_reclassifying`; whatever the store reports, `StoreError::PermissionDenied`
    /// included. The channel is then unchanged.
    pub(crate) async fn set_classification(
        &self,
        ctx: &SecurityContext,
        classification: Classification,
    ) -> Result<()> {
        let mut writing = self.channel.write(ctx).await;
        self.asked_reclassifying(&writing.current(), ctx, &classification).await?;
        let event = ChannelUpdateEvent::ClassificationChanged(classification);
        let channel = writing.apply(&event).await?;
        writing.announce_update(&event, &channel);
        Ok(())
    }

    /// What `require_reclassifying` asks, of `channel` as it stands.
    async fn asked_reclassifying(
        &self,
        channel: &Channel,
        ctx: &SecurityContext,
        classification: &Classification,
    ) -> Result<()> {
        let id = channel.id;
        let forbidden =
            |refused| ChannelError::Forbidden { action: "reclassifying", channel: id, refused };
        self.channel.require(ctx, &RECLASSIFY, channel, forbidden).await?;
        require_classification(self.confidentiality.as_ref(), classification)
    }

    /// Has the channel's conversation held in `language` - or in none in
    /// particular - on behalf of `ctx` (`UpdateChannel`, issue 56). Its agents are told from their
    /// next turn on; nothing said before is translated.
    ///
    /// # Errors
    /// `StoreError::Invalid` if `language` is no language tag, otherwise
    /// whatever the store reports, `StoreError::PermissionDenied` included;
    /// the channel is then unchanged.
    pub async fn set_language(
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
    pub async fn set_uses_workspace(&self, ctx: &SecurityContext, uses: bool) -> StoreResult<()> {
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
    pub async fn set_approval_rules(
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
    /// the channel as it was before, for [`Self::roll_back_participant_addition`]. Whether they may
    /// be taken in - their admission, a join by their own act (`JOIN`) - is the caller's to have
    /// asked (`session::procedure::participant`), which stores one who joins in the kernel's name.
    ///
    /// # Errors
    /// Whatever the store reports, `StoreError::PermissionDenied` included;
    /// the channel is then unchanged.
    pub(crate) async fn add_participant(
        &self,
        ctx: &SecurityContext,
        participant: Participant,
    ) -> StoreResult<Channel> {
        let mut writing = self.channel.write(ctx).await;
        let id = participant.actor_id();
        let ((before, joined), channel) = writing
            .change(|channel| {
                let before = channel.clone();
                let joined = channel.take_in(participant.clone());
                Ok((before, joined))
            })
            .await?;
        if let Some(event) = self.joined_or_left_event(id, true).filter(|_| joined) {
            writing.announce(event, &channel);
        }
        Ok(before)
    }

    /// Rolls back adding `participant` (`add_participant`), in the kernel's name - adding it was
    /// permitted -, as `before`, the channel as it was before, had them (`Channel::undo_take_in`):
    /// out of it again, a former participant again if they were one, their invitation given back;
    /// nothing if they were let go meanwhile. Taken out of the group of its participants first
    /// where they were not listed before, as one removed is (`ParticipantGroups::removing`, issue
    /// 679), and a leave is announced where the addition announced a join that changed who is
    /// listed. Unlike the other `roll_back_…` steps it answers what the store reports, for its
    /// caller to log, as the controller's other operations do.
    ///
    /// # Errors
    /// What writing the group or the store reports; the channel is then unchanged.
    pub(crate) async fn roll_back_participant_addition(
        &self,
        participant: ActorId,
        before: &Channel,
    ) -> StoreResult<()> {
        let system = SecurityContext::system();
        let mut writing = self.channel.write(&system).await;
        let rolling_back = writing.change(|channel| Ok(channel.undo_take_in(participant, before)));
        let (left, channel) = if before.lists(participant) {
            rolling_back.await?
        } else {
            let group = GroupId::of_channel(self.id());
            self.participants.removing(group, participant, rolling_back).await?
        };
        if let Some(event) = self.joined_or_left_event(participant, false).filter(|_| left) {
            writing.announce_also_to(event, &channel, [Subject::Actor(participant)]);
        }
        Ok(())
    }

    /// Removes `participant` from the channel on behalf of `ctx` (issue 46) and returns it: let go
    /// as `Channel::let_go` lets one go, kept as a former participant, removed by `by` now (issue
    /// 164): who removed them, which need not be `ctx`'s caller, in whose name it is stored. Taken
    /// out of the group of its participants first (`ParticipantGroups::removing`, issue 679), so
    /// that a group that cannot be written refuses it. The announcement (`channel::LEFT`) is
    /// delivered to whoever was removed besides the participants (issue 23): they are no
    /// participant any more when it is delivered. Whether they may be removed (`UpdateChannel`) or
    /// leave by their own act (`LeaveChannel`) is the caller's to have asked
    /// (`session::procedure::participant`) - before, as the group lets them go before the store
    /// asks -, which stores one who leaves in the kernel's name.
    ///
    /// # Errors
    /// `StoreError::NotFound` if `participant` takes no part in the channel; what writing the group
    /// or the store reports otherwise. The channel is then unchanged.
    pub(crate) async fn remove_participant(
        &self,
        ctx: &SecurityContext,
        participant: ActorId,
        by: ActorId,
    ) -> StoreResult<Participant> {
        let mut writing = self.channel.write(ctx).await;
        let letting_go = writing.change(|channel| {
            channel.let_go(participant, Removal::now(by)).ok_or_else(|| StoreError::NotFound {
                entity: "participant",
                id: participant.to_string(),
            })
        });
        let group = GroupId::of_channel(self.id());
        let (removed, channel) = self.participants.removing(group, participant, letting_go).await?;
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
    /// `StoreError::Invalid` if one does not fit (`Channel::set_purpose`),
    /// otherwise whatever the store reports; the channel is then unchanged.
    pub async fn set_purpose(
        &self,
        ctx: &SecurityContext,
        summary: Option<&str>,
        briefing: Option<&str>,
    ) -> StoreResult<()> {
        self.update(
            ctx,
            &ChannelUpdateEvent::PurposeChanged {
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
    use crate::session::SessionError;
    use caelumora_domain::channel::testing::{bare_channel, make_channel};
    use caelumora_domain::group::Group;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_entity::lifecycle::Lifecycle;
    use caelumora_groups::testing::FailingGroups;
    use caelumora_groups::GroupManager;
    use caelumora_security::ActionType;
    use caelumora_security::Policies;
    use caelumora_security::Verb;
    use caelumora_store::testing::record_users;
    use caelumora_store::{EntityStore, EntityStores, Persistence};
    use std::sync::atomic::Ordering;

    /// Issue 564: a join is announced where who is listed changed, not for one added again - a
    /// listed agent whose actor did not run, or two takings-in of one participant racing. The
    /// channel's document is stored alone, without a session: the test is about what its
    /// controller stores and announces. The controller is made as the kernel makes it
    /// (`SessionManager::channel_controller`), and what it announces read from the bus.
    #[tokio::test]
    async fn one_added_again_is_not_announced_again() {
        let kernel = test_kernel();
        let system = SecurityContext::system();
        let mut channel = make_channel(SessionId::new(), "main");
        kernel.entity_stores().channels.create(&system, &mut channel).await.unwrap();
        let controller = kernel.session_manager().channel_controller(channel).await;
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
            side.controller().set_name(&ctx, "Main").await.expect_err("the session has a main");
        assert!(matches!(refused, StoreError::NameTaken { entity: "channel" }), "{refused}");
        assert_eq!(side.name().as_str(), "side", "unchanged");
        assert_eq!(
            kernel.entity_stores().channels.get(&ctx, side.id()).await.unwrap().name.as_str(),
            "side",
            "also as stored"
        );
        side.controller().set_name(&ctx, "Side").await.expect("its own name, written otherwise");
        assert_eq!(side.name().as_str(), "Side");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn renaming_a_channel_is_stored_and_only_the_owner_may() {
        let kernel = owned_kernel(Default::default());

        let stores = kernel.entity_stores();
        let users = (make_user("alice"), make_user("bob"));
        let (alice, bob) = (ActorId::User(users.0.id), ActorId::User(users.1.id));
        let as_user = |actor| SecurityContext::new(actor);
        let mut session = make_session("hers", users.0.id);
        session.participants = record_users(kernel.entity_stores(), &[&users.0, &users.1]).await;
        let running = create(&kernel, &as_user(alice), session).await.unwrap();
        let main = running.channel_named("main").unwrap();

        let refused = main
            .controller()
            .set_name(&as_user(bob), "bobs")
            .await
            .expect_err("a contributor may not");
        assert!(is_forbidden(&refused.into()), "refused");
        assert_eq!(main.name(), "main", "unchanged");

        main.controller().set_name(&as_user(alice), "lobby").await.expect("the owner may");
        assert_eq!(main.name(), "lobby");
        assert_eq!(
            stores.channels.get(&as_user(alice), main.id()).await.unwrap().name,
            "lobby",
            "stored, not only in memory"
        );
        kernel.stop_session(&SecurityContext::system(), running.id()).await.unwrap();
    }

    /// Issue 659: the channel's controller asks reclassifying of whoever reclassifies it, beside
    /// what the store asks as it stores - under a policy that lets anyone change the channel but
    /// nobody reclassify it, it is refused, also without the procedure that asks it ahead.
    #[tokio::test]
    async fn the_controller_asks_reclassifying_a_channel_itself() {
        use crate::session::channel::testing::Policy;
        use crate::testing::TestKernel;
        use caelumora_domain::confidentiality::{Compartment, Confidentiality};
        use caelumora_security::Policies;
        use caelumora_store::Persistence;
        let refusing = Policy(|action| {
            !matches!(
                action,
                ActionType::Entity { verb: Verb::Custom(verb), .. } if *verb == RECLASSIFY
            )
        });
        let store = Persistence::in_memory(Policies::by_default_rules(Arc::new(refusing)));
        let kernel = TestKernel { store, ..Default::default() }.build();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let main = Arc::clone(&session.channels()[0]);
        main.controller().set_name(&ctx, "lobby").await.expect("changed as the store allows");

        let public = Classification::general(Confidentiality::Public);
        let reclassifying = main.controller().set_classification(&ctx, public.clone());
        let refused = reclassifying.await.expect_err("not reclassified");
        assert!(
            matches!(refused.downcast_ref(), Some(ChannelError::Forbidden { .. })),
            "{refused}"
        );
        assert_ne!(main.classification(), public, "unchanged");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();

        // Allowed, but to a classification that cannot be given: refused by the controller too.
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let main = Arc::clone(&session.channels()[0]);
        let unknown = [Compartment::new("nowhere")];
        let unconfigured = Classification::new(Confidentiality::Internal, unknown).unwrap();
        let reclassifying = main.controller().set_classification(&ctx, unconfigured);
        let refused = reclassifying.await.expect_err("no such compartment");
        assert!(
            matches!(refused.downcast_ref(), Some(SessionError::ClassificationRefused(_))),
            "{refused}"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// One removed from a channel is let go from its group first, as from a session's: a group that
    /// cannot be written refuses the removal, and a rollback of taking someone in lets go from the
    /// group only whom it takes out.
    #[tokio::test]
    async fn a_channel_lets_go_from_its_group_first() {
        let stores =
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all())).unwrap();
        let failing = Arc::new(FailingGroups::on(&stores.groups));
        let groups: Arc<dyn EntityStore<Group>> = Arc::<FailingGroups>::clone(&failing);
        let system = SecurityContext::system();
        // The channel's document alone: what is tested is how its controller stores a change.
        let mut channel = bare_channel(SessionId::new());
        stores.channels.create(&system, &mut channel).await.unwrap();
        let policies = Policies::permitting_all();
        let named = Arc::new(GroupManager::permitting(&stores, Arc::new(())));
        let participants = Arc::new(ParticipantGroups::permitting(&groups, Arc::new(())));
        let channels =
            Lifecycle::permitting(&stores.channels, Arc::new(()))
                .with_part(Arc::<ParticipantGroups>::clone(&participants));
        let document = channels.live(channel.clone(), named);
        let confidentiality = Arc::clone(policies.confidentiality());
        let controller = ChannelController::new(document, confidentiality, participants);
        let bob = ActorId::User(UserId::new());
        controller.add_participant(&system, Participant::of(bob).unwrap()).await.unwrap();
        let listed_before = controller.add_participant(&system, Participant::of(bob).unwrap());
        let listed_before = listed_before.await.unwrap();

        controller.roll_back_participant_addition(bob, &listed_before).await.unwrap();
        failing.writes_fail.store(true, Ordering::SeqCst);
        let refused = controller.remove_participant(&system, bob, bob).await;
        failing.writes_fail.store(false, Ordering::SeqCst);

        let group = stores.groups.get(&system, GroupId::of_channel(channel.id)).await.unwrap();
        assert!(refused.is_err(), "the group not written, nor is the removal");
        let stored = stores.channels.get(&system, channel.id).await.unwrap();
        assert!(stored.lists(bob) && group.has_member(bob), "bob stays, in both");
    }
}
