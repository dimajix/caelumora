//! `SessionManager`: the lifecycles of sessions and their channels, by which the procedures of a
//! session and of a channel make, delete, restore and purge them (`session::procedure`,
//! `session::procedure::channel`), the sessions' own projects, which go with them, and the one
//! controller of each session and channel in this instance.

use crate::session::channel::ChannelController;
use crate::session::SessionController;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::session::{Session, SessionId};
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_groups::ParticipantGroups;
use caelumora_projects::OwnProject;
use caelumora_security::confidentiality::ConfidentialityPolicy;
use std::fmt;
use std::sync::Arc;

/// The lifecycles of sessions and their channels, the own projects of sessions, and the one
/// controller of each session and channel in this instance.
///
/// A controller is held by whoever runs or changes its document, and made anew once nobody does. It
/// follows no change announced: where the session runs, it is the one writer of its document.
pub(crate) struct SessionManager {
    /// By which its sessions are made, deleted, restored and purged by the procedures, each change
    /// but a purge announced as it is stored (issue 593).
    session_lifecycle: Arc<Lifecycle<Session>>,
    /// Shared with the lifecycle of sessions, whose dependents their channels are, each purged with
    /// its own dependents.
    channel_lifecycle: Arc<Lifecycle<Channel>>,
    /// The finder of the sessions' own projects, a dependent part of the lifecycle of sessions.
    own_projects: Arc<OwnProject>,
    /// The groups of the participants, a part of the lifecycles of sessions and channels, which the
    /// controllers take a participant out of first.
    participants: Arc<ParticipantGroups>,
    /// The groups the access lists of the documents name.
    groups: Arc<dyn NamedGroups>,
    /// Asked by a channel's controller whether a classification may be given at all.
    confidentiality: Arc<dyn ConfidentialityPolicy>,
    sessions: LiveRegistry<SessionId, SessionController>,
    channels: LiveRegistry<ChannelId, ChannelController>,
}

impl fmt::Debug for SessionManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionManager").finish_non_exhaustive()
    }
}

impl SessionManager {
    /// The manager of the sessions and channels `session_lifecycle` and `channel_lifecycle` keep,
    /// and of the sessions' own projects `own_projects` finds.
    ///
    /// The groups of their participants follow them as a part of the lifecycles; the controllers
    /// take a participant out of `participants` first. `groups` tells of the groups the access
    /// lists name. What changes is announced and asked as the lifecycles announce and ask.
    /// `confidentiality` is asked whether a channel's classification may be given at all.
    pub fn new(
        session_lifecycle: Arc<Lifecycle<Session>>,
        channel_lifecycle: Arc<Lifecycle<Channel>>,
        own_projects: Arc<OwnProject>,
        participants: Arc<ParticipantGroups>,
        groups: Arc<dyn NamedGroups>,
        confidentiality: Arc<dyn ConfidentialityPolicy>,
    ) -> Self {
        Self {
            session_lifecycle,
            channel_lifecycle,
            own_projects,
            participants,
            groups,
            confidentiality,
            sessions: LiveRegistry::default(),
            channels: LiveRegistry::default(),
        }
    }

    /// The lifecycle of its sessions: each made, deleted, restored and purged by the procedures of
    /// a session through it, and announced as it is (`session::procedure`).
    pub fn session_lifecycle(&self) -> &Arc<Lifecycle<Session>> {
        &self.session_lifecycle
    }

    /// The lifecycle of the channels of its sessions: each made, deleted and restored by the
    /// procedures of a channel through it, and announced as it is (`session::procedure::channel`),
    /// and purged with its session (`session::procedure`).
    pub fn channel_lifecycle(&self) -> &Arc<Lifecycle<Channel>> {
        &self.channel_lifecycle
    }

    /// The own projects of its sessions: where a procedure finds the own project of a session, as
    /// the lifecycle of sessions finds it as its dependent part, and has a new one made for a
    /// session whose own was lifted.
    pub fn own_projects(&self) -> &Arc<OwnProject> {
        &self.own_projects
    }

    /// The controller of `session` in this instance, as the session starts here, or is changed
    /// while it does not run.
    ///
    /// It is the one that lives, held by a loop of an earlier run, say, with `session` taken over
    /// as it now stands, or one made of it.
    pub async fn session_controller(&self, session: Session) -> Arc<SessionController> {
        let made = || {
            let document = self.session_lifecycle.live(session.clone(), Arc::clone(&self.groups));
            SessionController::new(document, Arc::clone(&self.participants))
        };
        SessionController::shared_in(&self.sessions, session.clone(), made).await
    }

    /// The controller of `channel` in this instance, as `session_controller` gives a session's.
    pub async fn channel_controller(&self, channel: Channel) -> Arc<ChannelController> {
        let made = || {
            let document = self.channel_lifecycle.live(channel.clone(), Arc::clone(&self.groups));
            let participants = Arc::clone(&self.participants);
            let confidentiality = Arc::clone(&self.confidentiality);
            ChannelController::new(document, confidentiality, participants)
        };
        ChannelController::shared_in(&self.channels, channel.clone(), made).await
    }
}

/// What tests do with the sessions past the kernel: build the controllers of a session outside it.
#[cfg(any(test, feature = "test-support"))]
impl SessionManager {
    /// The groups of the participants, the part of the lifecycles of sessions and channels that
    /// follows their documents.
    pub fn participants(&self) -> &Arc<ParticipantGroups> {
        &self.participants
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestKernel;
    use caelumora_domain::channel::testing::make_channel;
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::value::name::Name;
    use caelumora_security::SecurityContext;

    /// A session and a channel have one controller in the instance while it is used, which takes
    /// over the document whoever asks for it gives, but not a copy older than its own; and a new
    /// one once nobody uses it.
    #[tokio::test]
    async fn a_session_and_a_channel_have_one_controller_in_the_instance_while_it_is_used() {
        let kernel = TestKernel::default().build();
        let (manager, stores) = (kernel.session_manager(), kernel.entity_stores());
        let session = bare_session(SessionId::new());
        assert!(
            Arc::ptr_eq(
                &manager.session_controller(session.clone()).await,
                &manager.session_controller(session).await
            ),
            "one session controller"
        );
        let system = SecurityContext::system();
        let mut channel = make_channel(SessionId::new(), "main");
        stores.channels.create(&system, &mut channel).await.unwrap();
        let earlier = manager.channel_controller(channel.clone()).await;
        let mut renamed = Channel { name: Name::new("renamed").unwrap(), ..channel.clone() };
        stores.channels.update(&system, &mut renamed).await.unwrap();

        let now = manager.channel_controller(renamed).await;
        assert!(Arc::ptr_eq(&earlier, &now), "one channel controller");
        assert_eq!(now.name().to_string(), "renamed", "with the document given");
        drop(manager.channel_controller(channel.clone()).await);
        assert_eq!(now.name().to_string(), "renamed", "an older copy sets nothing back");

        // Nobody uses it any more: the next one is made of what is given.
        drop((earlier, now));
        assert_eq!(manager.channel_controller(channel).await.name().to_string(), "main");
    }
}
