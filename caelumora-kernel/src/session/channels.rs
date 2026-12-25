//! The channels of a running session: finding them, adding and removing them as they run, and
//! holding those that do not run.

use super::{ChannelEntry, ChannelRun, Listed, SessionError, SessionLoop, Unavailable};
use crate::session::channel::{build_channel, ChannelError, ChannelLoop, Ending};
use anyhow::{Error, Result};
use caelumora_commons::error::describe_chain;
use caelumora_components::component_unavailable;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::{self, Channel, ChannelId};
use caelumora_domain::confidentiality::{Place, Reading};
use caelumora_domain::event::{Announcing, GlobalEvent};
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::session::Session;
use caelumora_domain::value::name::Name;
use caelumora_security::confidentiality::{channel_reading, ReadingBasis};
use caelumora_security::{Policies, SecurityContext};
use futures::future;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::warn;

/// Why `error` of building a channel's loop says the channel cannot run (`Unavailable`): its
/// components cannot be read (`component_unavailable`), or its history cannot
/// (`ChannelError::HistoryUnreadable`). Otherwise it is `error` itself, such as a store that
/// failed.
pub(crate) fn unavailable(error: Error) -> Result<Unavailable, Error> {
    let error = match error.downcast::<SessionError>() {
        Ok(SessionError::InvalidComponents(cause)) if component_unavailable(&cause) => {
            return Ok(Unavailable::Components(cause));
        }
        Ok(other) => return Err(other.into()),
        Err(error) => error,
    };
    match error.downcast::<ChannelError>() {
        Ok(ChannelError::HistoryUnreadable { cause, .. }) => Ok(Unavailable::History(cause)),
        Ok(other) => Err(other.into()),
        Err(error) => Err(error),
    }
}

/// Whether `context` reaches `channel`, of `session`, as a channel of a session is reached to act
/// in it (`SessionLoop::channel_for`): it may read it there as a whole (`channel_reading`) -
/// reached for a user alone, who reads by their clearance -, whether the session runs or not. Who
/// reads only what of it was released to them reads it through the views, and acts nowhere in it
/// (issue 655).
pub(crate) async fn reaches(
    policies: &Policies,
    context: &SecurityContext,
    session: &Session,
    channel: &Channel,
) -> bool {
    let at = Place::of(channel, SessionPrivacy::of(session));
    let attributes = &channel.security_attributes;
    channel_reading(policies, context, attributes, &at, ReadingBasis::of(None)).await
        == Some(Reading::Whole)
}

impl SessionLoop {
    /// The running channels, in the order of the session: those from its
    /// template first, then those created later, oldest first.
    pub fn channels(&self) -> Vec<Arc<ChannelLoop>> {
        self.session().channels.iter().filter_map(|c| self.channel(*c)).collect()
    }

    /// Every channel the session lists, in its order, with its loop if it
    /// runs or why it does not (issue 463).
    pub(crate) fn listed_channels(&self) -> Vec<Listed> {
        self.session().channels.iter().filter_map(|c| self.listed_channel(*c)).collect()
    }

    /// Whether every channel the session lists runs.
    ///
    /// # Errors
    /// `SessionError::ChannelUnavailable` for the first that does not.
    pub fn require_channels_running(&self) -> Result<()> {
        for (channel, run) in self.listed_channels() {
            self.running(channel.id, run)?;
        }
        Ok(())
    }

    /// The channel `channel_id` with its loop if it runs, or why it does not
    /// (issue 463); `None` if the session lists no such channel.
    pub(crate) fn listed_channel(&self, channel_id: ChannelId) -> Option<Listed> {
        self.channels.get(&channel_id).map(|entry| entry.listed())
    }

    /// Has every channel of the session follow whether its agents exist (issue 314), for
    /// `session::procedure::participant::Follow` and a session as it starts
    /// (`session::procedure::started`) - those of `only`, or every agent if `None`: a deleted one
    /// rests in them, a restored one runs again (`ChannelLoop::follow_agents`).
    pub(crate) async fn follow_agents(&self, only: Option<&HashSet<AgentId>>) {
        for channel in self.channels() {
            channel.follow_agents(only).await;
        }
    }

    /// Has every channel of the session take in that `participant` is called `name` now, as
    /// announced (`ChannelLoop::participant_renamed`, issue 585).
    pub(super) fn participant_renamed(&self, participant: ActorId, name: &Name) {
        for channel in self.channels() {
            channel.participant_renamed(participant, name);
        }
    }

    /// Has every channel of the session build the handles of its participants anew from the names
    /// of its actors (`ChannelLoop::rebuild_mentions`): for renames whose announcements were lost
    /// (issue 585).
    pub(super) fn rebuild_mentions(&self) {
        for channel in self.channels() {
            channel.rebuild_mentions();
        }
    }

    /// Ends the actors of every channel as `ending` says (`ChannelLoop::end_actors`), for a session
    /// that stops - they keep what they are in the middle of, to be resumed when it runs again - or
    /// is deleted, as when each of its channels is deleted (issue 377). All channels at once;
    /// returns once their actors have ended, or were aborted after `STOP_GRACE`.
    pub(super) async fn end_actors(&self, ending: Ending) {
        future::join_all(self.channels().iter().map(|channel| channel.end_actors(ending))).await;
    }

    /// The channel `channel_id` if it runs.
    pub fn channel(&self, channel_id: ChannelId) -> Option<Arc<ChannelLoop>> {
        self.channels.get(&channel_id).and_then(|entry| entry.running().map(Arc::clone))
    }

    /// The channel `channel_id`, if the user `context` acts for may read it, as
    /// `session::procedure::Open` opens a session: reached to act in it
    /// (`reaches`, issue 304), by `GetChannel` and their clearance for it as a whole - one they
    /// read only in part is not reached (issue 655).
    ///
    /// # Errors
    /// - `SessionError::ChannelNotFound` if there is no such channel, and
    ///   equally if `context` may not read it, so that channels cannot be
    ///   probed.
    /// - `SessionError::ChannelUnavailable` if they may read it, but it does
    ///   not run: its components cannot be read (issue 463).
    pub async fn channel_for(
        &self,
        context: &SecurityContext,
        channel_id: ChannelId,
    ) -> Result<Arc<ChannelLoop>> {
        let (_, run) = self
            .listed_channel_for(context, channel_id)
            .await
            .ok_or(SessionError::ChannelNotFound { session: self.id, channel: channel_id })?;
        self.running(channel_id, run)
    }

    /// The loop of the channel `channel_id` if `run` says it runs: for whoever reaches a channel of
    /// the session - who reads it (`channel_for`), who joins it (`session::procedure::in_session`),
    /// who requires every channel to run (`require_channels_running`).
    ///
    /// # Errors
    /// `SessionError::ChannelUnavailable` if it does not (issue 463).
    pub(crate) fn running(
        &self,
        channel_id: ChannelId,
        run: ChannelRun,
    ) -> Result<Arc<ChannelLoop>> {
        match run {
            ChannelRun::Running(channel_loop) => Ok(channel_loop),
            ChannelRun::Unavailable(cause) => Err(SessionError::ChannelUnavailable {
                session: self.id,
                channel: channel_id,
                cause,
            }
            .into()),
        }
    }

    /// The channel `channel_id` with whether it runs, if `context` may read
    /// it - asked as `channel_for` asks it; `None` if there is no such
    /// channel, and equally if `context` may not read it.
    pub(crate) async fn listed_channel_for(
        &self,
        context: &SecurityContext,
        channel_id: ChannelId,
    ) -> Option<Listed> {
        let (channel, run) = self.listed_channel(channel_id)?;
        reaches(&self.policies, context, &self.session(), &channel).await.then_some((channel, run))
    }

    /// The running channel named `name`.
    pub fn channel_named(&self, name: &str) -> Option<Arc<ChannelLoop>> {
        self.channels
            .iter()
            .filter_map(|entry| entry.running().map(Arc::clone))
            .find(|channel| channel.name() == name)
    }

    /// Stops channel `channel_id` and takes it out of the session's channels - as it is deleted,
    /// and for the compensation of creating or restoring it: its actors leave, given the time to
    /// end by themselves - whoever did not aborted after `STOP_GRACE` - before its task is aborted
    /// and waited for; they store their state on their way out, which stays. Announced
    /// as stopped where it was started; one whose task never started is never to run. One that does
    /// not run is only taken out of the session's channels: nobody builds it again
    /// meanwhile, as building it again (`session::procedure::channel::Start`) holds it as deleting
    /// it does.
    pub(crate) async fn remove_channel(&self, channel_id: ChannelId) {
        let Some((_, ChannelEntry::Running { channel: running, task })) =
            self.channels.remove(&channel_id)
        else {
            return;
        };
        running.end_actors(Ending::Leave).await;
        match task {
            Some(task) => {
                task.abort().await;
                let stopped =
                    GlobalEvent::custom::<Channel>(&(self.id, channel_id), channel::STOPPED, &());
                self.events.announce(stopped, &*running.channel());
            }
            None => running.never_to_run(),
        }
    }

    /// Builds `channel`, which the session lists, and has the session run it - in place of one it
    /// held as not running, if any -, as it opens, and as a procedure creates, restores
    /// or builds again a channel (`session::procedure::channel`); removed by `remove_channel`.
    ///
    /// # Errors
    /// Whatever building it reports - what of it cannot be read among it (`unavailable`); the
    /// session holds what it held then.
    pub(crate) async fn add_channel(
        self: &Arc<Self>,
        channel: &Channel,
    ) -> Result<Arc<ChannelLoop>> {
        let channel_loop = build_channel(self.channel_runtime(channel.clone()).await).await?;
        self.channels.insert(
            channel.id,
            ChannelEntry::Running { channel: Arc::clone(&channel_loop), task: None },
        );
        let _ = self.start_tx.send(channel.id);
        Ok(channel_loop)
    }

    /// Holds `channel`, which the session lists, as not running for `cause` (issues 463, 659) - as
    /// it opens, as building it again fails anew (`session::procedure::channel::Start`), and
    /// renewed as someone is let go from it
    /// (`session::procedure::participant::let_go_from_session`).
    pub(crate) fn hold_unavailable(&self, channel: Channel, cause: Arc<Unavailable>) {
        self.channels
            .insert(channel.id, ChannelEntry::Unavailable { channel: Arc::new(channel), cause });
    }

    /// Has the session run `channel`, which it lists, as it opens
    /// (`add_channel`) - or holds it left out, with a warning, if what of it it is built from
    /// cannot be read (`unavailable`): its components (issue 463) - a bundle it names is gone, or
    /// no longer its owner's to read -, or its history (issue 659). The owner of a bundle, a third
    /// party, must not keep a session from opening, as the owner of an agent's personality must not
    /// keep its channel from starting; nor must one channel whose history is broken.
    ///
    /// # Errors
    /// Whatever else building it reports - a store that failed among it.
    pub(super) async fn add_listed_channel(self: &Arc<Self>, channel: Channel) -> Result<()> {
        let Err(error) = self.add_channel(&channel).await else { return Ok(()) };
        let cause = unavailable(error)?;
        let why = describe_chain(&cause);
        warn!(
            "Channel {} of session {} cannot be run and is left out: {}",
            channel.id, self.id, why
        );
        self.hold_unavailable(channel, Arc::new(cause));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::unavailable;
    use crate::error::is_forbidden;
    use crate::session::channel::testing::under_hold;
    use crate::session::channel::{ChannelError, ChannelLoop};
    use crate::session::moderator::broadcast_policy::BROADCAST_POLICY_KIND;
    use crate::session::moderator::random_policy::RANDOM_POLICY_KIND;
    use crate::session::testing::*;
    use crate::session::view::Viewer;
    use crate::session::ChannelRun;
    use crate::session::{ChannelSpec, SessionError, SessionLoop, Unavailable};
    use crate::testing::World;
    use anyhow::Error;
    use anyhow::Result;
    use caelumora_api::component::ComponentError;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::approval::ApprovalStrategy;
    use caelumora_domain::channel::moderation_components;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::{
        Channel, ChannelId, ChannelState, InternalActor, STARTED, STOPPED,
    };
    use caelumora_domain::command::HELP_KIND;
    use caelumora_domain::component::testing::make_bundle;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::group::GroupId;
    use caelumora_domain::lock::Key;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{Grant, Subject};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::Session;
    use caelumora_domain::snapshot::Detail;
    use caelumora_domain::store::state::State;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::store::Stored;
    use caelumora_domain::template::InternalActorTemplate;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::language::Language;
    use caelumora_domain::value::time_zone::TimeZone;
    use caelumora_security::SecurityContext;
    use caelumora_store::testing::record_users;
    use caelumora_store::StateWrite;
    use serde_json::Value;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::time;

    /// Only a bundle gone or not the owner's to read (issue 463), or a history that cannot be read
    /// (issue 659), leaves a channel out as its session opens; a store that failed among it, or any
    /// other error, keeps the session from opening.
    #[test]
    fn only_unreadable_components_or_history_leave_a_channel_out() {
        let built = |cause: StoreError| {
            Error::new(SessionError::InvalidComponents(ComponentError::Build {
                component: "policy".to_string(),
                kind: "ref".to_string(),
                cause: Box::new(ComponentError::Bundle {
                    name: "shared".to_string(),
                    cause: cause.into(),
                }),
            }))
        };
        let gone = StoreError::NotFound { entity: "component_bundle", id: "shared".to_string() };
        assert!(matches!(unavailable(built(gone)), Ok(Unavailable::Components(_))), "gone");
        let failed = || StoreError::Backend("unreachable".to_string());
        assert!(unavailable(built(failed())).is_err(), "the store failed");
        let broken = StoreError::Unreadable { what: "a node".to_string() };
        let history = ChannelError::HistoryUnreadable { channel: ChannelId::new(), cause: broken };
        let history = unavailable(Error::new(history));
        assert!(matches!(history, Ok(Unavailable::History(_))), "its history cannot be read");
        assert!(unavailable(Error::new(failed())).is_err(), "nor any other error");
    }

    /// Issue 659: a channel whose state cannot be read - what is kept of it broken - is left out as
    /// its session opens, held as one that cannot run, why shown as the channel is read; the
    /// session opens all the same. Whoever leaves the session leaves it too, its leave recorded
    /// once its history can be read; and a procedure that reaches it while the session does not
    /// run is answered that it does not run, as a running session answers.
    #[tokio::test]
    async fn a_channel_whose_history_cannot_be_read_is_left_out_as_its_session_opens() {
        use crate::session::channel::ThreadSpec;
        use crate::session::procedure::participant::LetGo;
        use crate::session::procedure::{channel, thread};
        use caelumora_domain::channel::{ThreadId, ThreadOrigin};
        use caelumora_domain::confidentiality::{Classification, Confidentiality};
        use caelumora_domain::message::MessageId;
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob, world.carol], &[], &[]).await;
        let (id, main) = (session.id(), session.channels()[0].id());
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        break_history(&world, main).await;

        let session = world.kernel.open_session(&alice, id).await.expect("it opens all the same");
        let run = session.listed_channel(main).map(|(_, run)| run);
        let Some(ChannelRun::Unavailable(cause)) = run else {
            panic!("held as one that cannot run")
        };
        assert!(matches!(*cause, Unavailable::History(_)), "for its history");
        let views = world.kernel.views(Viewer::new(alice.clone()));
        let read = views.channel(id, main).await.unwrap().snapshot(Detail::empty()).await;
        assert_eq!(read.unavailable.as_deref(), Some("its history cannot be read"), "why, shown");

        let his = ActorId::User(world.bob);
        session.leave(&World::as_user(world.bob), his).await.expect("bob leaves the session");
        let (held, run) = session.listed_channel(main).expect("listed");
        assert!(!held.lists(his), "and its channel, held as it is");
        assert!(matches!(run, ChannelRun::Unavailable(_)), "still held");

        world.kernel.stop_session(&alice, id).await.unwrap();
        let origin = ThreadOrigin { thread: ThreadId::line(main), message: MessageId::new() };
        let opening = thread::Open::new(&alice, id, main, ThreadSpec::new(origin));
        let refused = world.kernel.procedures().run(opening).await.expect_err("it does not run");
        assert!(
            matches!(
                refused.untyped().downcast_ref(),
                Some(SessionError::ChannelUnavailable { .. })
            ),
            "answered as a running session answers"
        );
        let carol = World::as_user(world.carol);
        let hers = ActorId::User(world.carol);
        let from_main = LetGo::leaving(&carol, id, hers, Some(main));
        let refused = world.kernel.procedures().run(from_main).await.expect_err("from it alone");
        let refused = refused.untyped();
        let unavailable =
            matches!(refused.downcast_ref(), Some(SessionError::ChannelUnavailable { .. }));
        assert!(unavailable, "not let go from it alone: {refused}");
        let leaving = LetGo::leaving(&carol, id, hers, None);
        world.kernel.procedures().run(leaving).await.expect("carol leaves the session");
        let channels = &world.kernel.entity_stores().channels;
        let stored = channels.get(&SecurityContext::system(), main).await.unwrap();
        assert!(!stored.lists(hers), "and its channel's document");

        let internal = Classification::general(Confidentiality::Internal);
        let reclassifying = channel::Reclassify::new(&alice, id, main, internal);
        let refused = world.kernel.procedures().run(reclassifying).await.expect_err("taken over");
        let refused = refused.untyped();
        let unavailable =
            matches!(refused.downcast_ref(), Some(SessionError::ChannelUnavailable { .. }));
        assert!(unavailable, "not reclassified: {refused}");
        let deleting = channel::Delete::new(&alice, id, main);
        let deleted = world.kernel.procedures().run(deleting).await.expect("nothing taken over");
        assert!(deleted, "deleted all the same, as a running session deletes it");
        let sessions = &world.kernel.entity_stores().sessions;
        let listed = sessions.get(&alice, id).await.unwrap().channels.contains(&main);
        assert!(!listed, "no longer listed");
        assert!(channels.get_deleted(&alice, main).await.is_ok(), "marked deleted");
        assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
    }

    /// Issue 659: a channel whose history cannot be read is restored in a session that does not
    /// run, as it is deleted: whom the session let go meanwhile is taken out of its document alone,
    /// and it is held as one that cannot run as the session opens.
    #[tokio::test]
    async fn a_channel_whose_history_cannot_be_read_is_restored_in_a_session_that_does_not_run() {
        use crate::session::procedure::channel;
        use crate::session::procedure::participant::LetGo;
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, main) = (session.id(), session.channels()[0].id());
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        break_history(&world, main).await;
        let procedures = world.kernel.procedures();
        let deleting = channel::Delete::new(&alice, id, main);
        assert!(procedures.run(deleting).await.expect("deleted"));
        let his = ActorId::User(world.bob);
        let leaving = LetGo::leaving(&World::as_user(world.bob), id, his, None);
        procedures.run(leaving).await.expect("bob leaves the session meanwhile");

        let restoring = channel::Restore::new(&alice, id, main);
        procedures.run(restoring).await.expect("restored as it was deleted");
        let channels = &world.kernel.entity_stores().channels;
        let restored = channels.get(&SecurityContext::system(), main).await.unwrap();
        assert!(!restored.lists(his), "bob let go from its document");
        assert!(!world.kernel.stop_session(&alice, id).await.unwrap(), "not started");
        let session = world.kernel.open_session(&alice, id).await.unwrap();
        let run = session.listed_channel(main).map(|(_, run)| run);
        assert!(matches!(run, Some(ChannelRun::Unavailable(_))), "held as one that cannot run");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Issue 659: in a session that runs, restoring a channel whose history cannot be read is
    /// refused as it is taken over, before anything of it is stored, as building it would refuse
    /// it: it stays deleted, listing whom the session let go meanwhile.
    #[tokio::test]
    async fn a_channel_whose_history_cannot_be_read_is_not_restored_in_a_session_that_runs() {
        use crate::session::procedure::channel;
        use crate::session::procedure::participant::LetGo;
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let (id, main) = (session.id(), session.channels()[0].id());
        let procedures = world.kernel.procedures();
        assert!(procedures.run(channel::Delete::new(&alice, id, main)).await.expect("deleted"));
        break_history(&world, main).await;
        let his = ActorId::User(world.bob);
        let leaving = LetGo::leaving(&World::as_user(world.bob), id, his, None);
        procedures.run(leaving).await.expect("bob leaves the session meanwhile");

        let restoring = channel::Restore::new(&alice, id, main);
        let refused = procedures.run(restoring).await.expect_err("its history cannot be read");
        assert!(matches!(refused, SessionError::ChannelUnavailable { .. }), "{refused}");
        let channels = &world.kernel.entity_stores().channels;
        let deleted = channels.get_deleted(&alice, main).await.expect("still deleted");
        assert!(deleted.entity.lists(his), "nothing of it stored");
        assert!(session.listed_channel(main).is_none(), "not listed");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// Breaks what is kept of the state of `channel` in `world`: its document no channel's state,
    /// as a store damaged outside the kernel leaves it.
    async fn break_history(world: &World, channel: ChannelId) {
        let broken = StateWrite {
            document: Value::from("no channel's state"),
            changes: Value::Null,
            under_way: false,
            kept: Vec::new(),
            chains: Vec::new(),
            folded: Vec::new(),
        };
        let states = world.kernel.state_store();
        states.write(ChannelState::KIND, channel.into(), broken).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_created_in_a_running_session_is_stored_announced_and_runs() {
        let kernel = test_kernel();
        let (session, ctx, other) = running_session_of_a_user(&kernel).await;
        let mut rx = kernel.event_bus().subscribe_all();

        let with_approver = ChannelSpec {
            internal_actors: vec![InternalActorTemplate::Approver {
                strategy: ApprovalStrategy::Majority,
            }],
            ..spec("side", vec![other])
        };
        let channel =
            session.create_channel(&ctx, with_approver).await.expect("the channel is created");

        assert_eq!(channel.name(), "side");
        let participants = channel.participant_ids();
        assert_eq!(
            participants.iter().filter(|id| matches!(id, ActorId::User(_))).count(),
            2,
            "the creator and the other user: {participants:?}"
        );
        let Some(InternalActor::Approver(approver)) =
            channel.channel().internal_actors.first().cloned()
        else {
            panic!("the approver it names")
        };
        assert_eq!(approver.strategy, ApprovalStrategy::Majority, "deciding as named");
        assert!(
            channel.runs(ActorId::Approver(approver.id))
                && !participants.contains(&ActorId::Approver(approver.id)),
            "its actor runs, no participant (issue 420)"
        );
        let bare = session.create_channel(&ctx, spec("bare", vec![])).await.expect("created");
        assert!(
            bare.channel().internal_actors.is_empty(),
            "one that names no approver has none: no fallback"
        );
        assert!(session.channel(channel.id()).is_some());
        let names: Vec<String> = session.channels().iter().map(|c| c.name().to_string()).collect();
        assert_eq!(names, ["main", "side", "bare"], "in the order of the session");

        let stored = kernel.entity_stores().sessions.get(&ctx, session.id()).await.unwrap();
        assert!(stored.channels.contains(&channel.id()), "the session lists the channel");
        let document = kernel
            .entity_stores()
            .channels
            .get(&ctx, channel.id())
            .await
            .expect("stored as a document of its own");
        assert_eq!(document.name, "side");

        // `run` starts it asynchronously.
        time::sleep(Duration::from_millis(50)).await;
        let events = rx.drain().await;
        let created = events.iter().position(|e| {
            matches!(
                e.about::<Channel>(),
                Some(((_, cid), EntityChange::Created)) if cid == channel.id()
            )
        });
        let started = events.iter().position(|e| {
            matches!(
                e.about::<Channel>(),
                Some(((_, cid), EntityChange::Custom { name: STARTED, .. })) if cid == channel.id()
            )
        });
        assert!(
            created.is_some() && started.is_some() && created < started,
            "created, then started: {events:?}"
        );

        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_is_held_in_the_language_asked_for_and_in_none_otherwise() {
        use caelumora_domain::user::UserProfile;
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let language = |tag: &str| Some(Language::new(tag).unwrap());

        let owner = ctx.initiator_id.as_user_id().unwrap();
        let mut profile = UserProfile::new(owner, None);
        profile.preferred_language = language("de");
        kernel.entity_stores().user_profiles.create(&ctx, &mut profile).await.unwrap();
        let unsaid = session.create_channel(&ctx, spec("unsaid", vec![])).await.unwrap();
        assert_eq!(
            unsaid.channel().language,
            None,
            "not the one the creator prefers: that is the frontend's to offer (issue 331)"
        );
        let asked = session
            .create_channel(
                &ctx,
                ChannelSpec { language: Some("en".to_string()), ..spec("asked", vec![]) },
            )
            .await
            .unwrap();
        assert_eq!(asked.channel().language, language("en"), "the one asked for");

        asked.controller().set_language(&ctx, None).await.expect("the owner changes it");
        assert_eq!(asked.channel().language, None);
        let stored = kernel.entity_stores().channels.get(&ctx, asked.id()).await.unwrap();
        assert_eq!(stored.language, None, "stored, not only in memory");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_without_a_language_of_its_own_follows_its_sessions() {
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let language = |tag: &str| Some(Language::new(tag).unwrap());
        let following = session.create_channel(&ctx, spec("following", vec![])).await.unwrap();
        let own = session
            .create_channel(
                &ctx,
                ChannelSpec { language: Some("fr".to_string()), ..spec("own", vec![]) },
            )
            .await
            .unwrap();
        let held_in = async |channel: &ChannelLoop| {
            let view = kernel
                .views(Viewer::new(ctx.clone()))
                .channel(session.id(), channel.id())
                .await
                .unwrap();
            let snapshot = view.snapshot(Detail::empty()).await;
            assert_eq!(
                snapshot.effective_language.as_ref(),
                view.effective_language(),
                "the snapshot shows it as the view answers it"
            );
            (snapshot.language, snapshot.effective_language)
        };
        assert_eq!(held_in(&following).await, (None, None), "neither holds one");

        session.controller().set_language(&ctx, Some("de")).await.expect("the owner changes it");
        assert_eq!(
            held_in(&following).await,
            (None, language("de")),
            "the session's, as it is now"
        );
        assert_eq!(
            held_in(&own).await,
            (language("fr"), language("fr")),
            "its own before the session's"
        );
        let stored = kernel.entity_stores().sessions.get(&ctx, session.id()).await.unwrap();
        assert_eq!(stored.language, language("de"), "stored, not only in memory");
        assert!(
            session.controller().set_language(&ctx, Some("no language")).await.is_err(),
            "no language tag"
        );

        session.controller().set_language(&ctx, None).await.expect("taken back");
        assert_eq!(held_in(&following).await, (None, None));
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_session_is_held_in_the_time_zone_its_owner_chooses_and_in_utc_otherwise() {
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let berlin = TimeZone::new("Europe/Berlin").unwrap();
        let shown = async || {
            kernel
                .views(Viewer::new(ctx.clone()))
                .session(session.id())
                .await
                .unwrap()
                .snapshot(Detail::empty())
                .await
                .time_zone
        };
        assert_eq!(
            (session.session().effective_time_zone(), shown().await),
            (TimeZone::UTC, None),
            "UTC where it names none (issue 424)"
        );

        session
            .controller()
            .set_time_zone(&ctx, Some("Europe/Berlin"))
            .await
            .expect("the owner changes it");
        assert_eq!(
            (session.session().effective_time_zone(), shown().await),
            (berlin, Some(berlin))
        );
        let stored = kernel.entity_stores().sessions.get(&ctx, session.id()).await.unwrap();
        assert_eq!(stored.time_zone, Some(berlin), "stored, not only in memory");
        assert!(
            session.controller().set_time_zone(&ctx, Some("Europe/Atlantis")).await.is_err(),
            "no time zone"
        );
        session.controller().set_time_zone(&ctx, None).await.expect("taken back");
        assert_eq!(session.session().effective_time_zone(), TimeZone::UTC);
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_uses_the_workspace_unless_its_creator_says_otherwise() {
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;

        let unsaid = session.create_channel(&ctx, spec("unsaid", vec![])).await.unwrap();
        assert!(unsaid.channel().uses_workspace, "by default");
        let without = session
            .create_channel(&ctx, ChannelSpec { uses_workspace: false, ..spec("without", vec![]) })
            .await
            .unwrap();
        assert!(!without.channel().uses_workspace, "as its creator says");
        let stored = kernel.entity_stores().channels.get(&ctx, without.id()).await.unwrap();
        assert!(!stored.uses_workspace, "stored, not only in memory");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_that_cannot_be_is_refused_before_anything_is_stored() {
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let stranger = ActorId::User(UserId::new());

        let taken = session
            .create_channel(&ctx, spec("MAIN", vec![]))
            .await
            .expect_err("its name is taken");
        assert!(
            matches!(
                taken.downcast_ref::<StoreError>(),
                Some(StoreError::NameTaken { entity: "channel" })
            ),
            "by the store, as names are compared: {taken}"
        );
        let refusal = |result: Result<Arc<ChannelLoop>>| {
            result.expect_err("refused").downcast::<SessionError>().expect("a SessionError")
        };
        assert!(matches!(
            refusal(session.create_channel(&ctx, spec("x", vec![stranger])).await),
            SessionError::NotAParticipant { .. }
        ));
        let unknown = ChannelSpec {
            components: moderation_components(None, Some("nobody")),
            ..spec("x", vec![])
        };
        assert!(matches!(
            refusal(session.create_channel(&ctx, unknown).await),
            SessionError::InvalidComponents(_)
        ));
        let two = make_components(&[("one", BROADCAST_POLICY_KIND), ("two", RANDOM_POLICY_KIND)]);
        assert!(
            matches!(
                refusal(
                    session
                        .create_channel(&ctx, ChannelSpec { components: two, ..spec("x", vec![]) })
                        .await
                ),
                SessionError::InvalidComponents(_)
            ),
            "a channel has one policy"
        );
        let command = make_components(&[("help", HELP_KIND)]);
        assert!(
            matches!(
                refusal(
                    session
                        .create_channel(
                            &ctx,
                            ChannelSpec { components: command, ..spec("x", vec![]) },
                        )
                        .await
                ),
                SessionError::InvalidComponents(_)
            ),
            "a channel takes no component it does not ask for, a command of the session (issue 337)"
        );

        assert_eq!(session.channels().len(), 1);
        assert_eq!(
            kernel.entity_stores().sessions.get(&ctx, session.id()).await.unwrap().channels.len(),
            1
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_deleted_channel_is_stopped_announced_and_kept_until_it_is_restored() {
        use caelumora_domain::agent::{AgentChannelState, AgentId};
        let kernel = test_kernel();
        let (session, ctx, _) = running_session_of_a_user(&kernel).await;
        let channel = session.create_channel(&ctx, spec("side", vec![])).await.unwrap();
        let id = channel.id();
        let agent = AgentId::new();
        kernel.state_store().put((agent, id), &mut AgentChannelState::default()).await.unwrap();
        time::sleep(Duration::from_millis(50)).await;
        let mut rx = kernel.event_bus().subscribe_all();

        assert!(session.delete_channel(&ctx, id).await.expect("the owner deletes it"));

        assert!(session.channel(id).is_none());
        assert!(!kernel
            .entity_stores()
            .sessions
            .get(&ctx, session.id())
            .await
            .unwrap()
            .channels
            .contains(&id));
        assert!(kernel.entity_stores().channels.get(&ctx, id).await.is_err(), "not there");
        assert!(
            kernel.entity_stores().channels.get_deleted(&ctx, id).await.is_ok(),
            "but kept, marked (issue 164)"
        );
        let kept = kernel.state_store().get::<ChannelState>(id).await.unwrap();
        assert!(kept.is_some(), "with its state");
        let events = rx.drain().await;
        let stopped = events.iter().position(|e| {
            matches!(
                e.about::<Channel>(),
                Some(((_, cid), EntityChange::Custom { name: STOPPED, .. })) if cid == id
            )
        });
        let deleted = events.iter().position(|e| {
            matches!(e.about::<Channel>(), Some(((_, cid), EntityChange::Deleted)) if cid == id)
        });
        assert!(
            stopped.is_some() && deleted.is_some() && deleted < stopped,
            "deleted as it is marked, then stopped (issue 593): {events:?}"
        );

        assert!(!session.delete_channel(&ctx, id).await.unwrap(), "gone (issue 513)");

        // Restored: listed and running again, from the state it kept.
        let taken = session.create_channel(&ctx, spec("side", vec![])).await.unwrap();
        let refused = session.restore_channel(&ctx, id).await.expect_err("its name is taken");
        assert!(
            matches!(
                refused.downcast_ref::<StoreError>(),
                Some(StoreError::NameTaken { entity: "channel" })
            ),
            "{refused}"
        );
        assert!(session.delete_channel(&ctx, taken.id()).await.unwrap(), "deleted");
        session.restore_channel(&ctx, id).await.expect("restored");
        assert!(session.channel(id).is_some());
        assert!(
            kernel
                .entity_stores()
                .sessions
                .get(&ctx, session.id())
                .await
                .unwrap()
                .channels
                .contains(&id),
            "listed again"
        );
        assert!(
            rx.drain().await.iter().any(|e| matches!(
                e.about::<Channel>(),
                Some(((_, cid), EntityChange::Restored)) if cid == id
            )),
            "and announced"
        );
        assert!(kernel.state_store().get::<ChannelState>(id).await.unwrap().is_some());
        let again = session.restore_channel(&ctx, id).await.expect_err("not deleted");
        assert!(
            matches!(
                again.downcast_ref::<SessionError>(),
                Some(SessionError::ChannelNotFound { .. })
            ),
            "{again}"
        );
        assert!(session.delete_channel(&ctx, id).await.unwrap(), "deleted");

        // The last channel may go too; the session keeps running without.
        let main = session.channel_named("main").unwrap().id();
        assert!(session.delete_channel(&ctx, main).await.expect("the last channel may be deleted"));
        assert!(session.channels().is_empty());
        session.create_channel(&ctx, spec("again", vec![])).await.expect("and a new one created");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_deleted_before_the_session_runs_is_never_started() {
        let kernel = test_kernel();
        let ctx = SecurityContext::default();
        let session = make_session("waiting", UserId::new());
        let channel_id = session.channels[0];
        let mut channels = [main_channel(&session)];
        let session = persist(&kernel, &ctx, session, &mut channels).await;
        let session_loop =
            SessionLoop::new(session.clone(), channels.to_vec(), Arc::clone(&kernel))
                .await
                .unwrap();
        let mut rx = kernel.event_bus().subscribe_all();

        // Queued to be started, but stopped and taken out before `run` gets to it, as deleting it
        // does (`session::procedure::channel::Delete`), here by its building block, as the loop
        // runs in no manager that a procedure would reach it by.
        let stopping = Arc::clone(&session_loop);
        let key = Key::Channel(session.id, channel_id);
        under_hold(kernel.procedures(), key, async move {
            stopping.remove_channel(channel_id).await;
            Ok(())
        })
        .await
        .unwrap();
        let running = tokio::spawn({
            let session_loop = Arc::clone(&session_loop);
            async move { session_loop.run().await }
        });
        time::sleep(Duration::from_millis(50)).await;

        let events = rx.drain().await;
        let about = |wanted: fn(&EntityChange) -> bool| {
            events.iter().any(|e| {
                matches!(
                    e.about::<Channel>(),
                    Some(((_, id), change)) if id == channel_id && wanted(change)
                )
            })
        };
        assert!(session_loop.channel(channel_id).is_none(), "taken out of the session's channels");
        assert!(
            !about(|change| matches!(change, EntityChange::Custom { name: STARTED, .. })),
            "never started: {events:?}"
        );
        assert!(
            !about(|change| matches!(change, EntityChange::Custom { name: STOPPED, .. })),
            "so never stopped: {events:?}"
        );
        running.abort();
    }

    #[tokio::test]
    async fn only_who_may_change_the_session_creates_or_deletes_its_channels() {
        let kernel = owned_kernel(Default::default());

        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let as_user = |id: UserId| SecurityContext::new(ActorId::User(id));
        let (alice_ctx, bob_ctx) = (as_user(alice.id), as_user(bob.id));
        let mut session = make_session("hers", alice.id);
        session.security_attributes = session
            .security_attributes
            .clone()
            .granting(Subject::Actor(ActorId::User(bob.id)), Grant::Read);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        let session = create(&kernel, &alice_ctx, session).await.unwrap();
        let main = session.channel_named("main").unwrap().id();

        let refused = session
            .create_channel(&bob_ctx, spec("bobs", vec![]))
            .await
            .expect_err("a contributor may not");
        assert!(is_forbidden(&refused), "{refused}");
        let refused =
            session.delete_channel(&bob_ctx, main).await.expect_err("a contributor may not");
        assert!(is_forbidden(&refused), "{refused}");
        assert!(session.channel(main).is_some(), "a refused deletion leaves the channel");

        session.create_channel(&alice_ctx, spec("hers", vec![])).await.expect("the owner may");
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_channel_its_viewer_may_not_read_is_not_there_for_them() {
        let kernel = owned_kernel(Default::default());
        let (alice, bob) = (make_user("alice"), make_user("bob"));
        let as_user = |id: UserId| SecurityContext::new(ActorId::User(id));
        let mut session = make_session("hers", alice.id);
        session.security_attributes = session
            .security_attributes
            .clone()
            .granting(Subject::Actor(ActorId::User(bob.id)), Grant::Read);
        session.participants = record_users(kernel.entity_stores(), &[&alice, &bob]).await;
        let session = create(&kernel, &as_user(alice.id), session).await.unwrap();
        // Alice's alone: bob takes part in the session, not in this channel.
        let hers = session.create_channel(&as_user(alice.id), spec("hers", vec![])).await.unwrap();

        let hidden =
            session.channel_for(&as_user(bob.id), hers.id()).await.expect_err("not bob's to read");
        assert!(
            matches!(
                hidden.downcast_ref::<SessionError>(),
                Some(SessionError::ChannelNotFound { .. })
            ),
            "absent, not refused: {hidden}"
        );
        assert!(
            !session.delete_channel(&as_user(bob.id), hers.id()).await.unwrap(),
            "nor there for bob to delete (issue 513)"
        );
        assert!(session.channel(hers.id()).is_some(), "and kept");
        assert!(
            session.channel_for(&as_user(alice.id), hers.id()).await.is_ok(),
            "the owner reads it"
        );
        kernel.stop_session(&SecurityContext::system(), session.id()).await.unwrap();
    }

    /// Issue 469: a channel that cannot be listed in its session again once its group came back
    /// stays deleted with its group, both marked as they were, and tried again, comes back with
    /// its group and what lay in its scope.
    #[tokio::test]
    async fn a_channel_whose_restoring_failed_comes_back_whole_when_tried_again() {
        let (kernel, passing) = failing_kernel(Session::KIND);
        let stores = kernel.entity_stores().clone();
        let (ctx, system) = (SecurityContext::default(), SecurityContext::system());
        let session = create(&kernel, &ctx, make_session("restored", UserId::new())).await.unwrap();
        let side = session.create_channel(&ctx, spec("side", vec![])).await.unwrap().id();
        let scope = Scope::ChannelScope { session_id: session.id(), channel_id: side };
        let mut bundle = make_bundle("tools", &scope);
        stores.component_bundles.create(&system, &mut bundle).await.unwrap();
        assert!(session.delete_channel(&ctx, side).await.unwrap(), "deleted");
        let mark = stores.channels.get_deleted(&system, side).await.unwrap().removal;

        passing.store(0, Ordering::SeqCst);
        session.restore_channel(&ctx, side).await.expect_err("the session cannot list it again");
        assert_eq!(
            stores.channels.get_deleted(&system, side).await.unwrap().removal,
            mark,
            "it stays deleted, marked as it was"
        );
        assert_eq!(
            stores.groups.get_deleted(&system, GroupId::of_channel(side)).await.unwrap().removal,
            mark,
            "with its group"
        );

        passing.store(usize::MAX, Ordering::SeqCst);
        session.restore_channel(&ctx, side).await.expect("restored when tried again");
        assert!(
            stores.groups.get(&system, GroupId::of_channel(side)).await.is_ok(),
            "with its group"
        );
        assert!(
            stores.component_bundles.get(&system, bundle.id).await.is_ok(),
            "and what lay in its scope"
        );
    }
}
