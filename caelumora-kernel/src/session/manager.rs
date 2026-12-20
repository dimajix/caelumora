//! `SessionManager`: the lifecycles of sessions and their channels, by which the procedures of a
//! session and of a channel make, delete, restore and purge them (`procedure::session`,
//! `procedure::channel`), with the sessions' own projects, which go with them.

use crate::project::OwnProject;
use caelumora_domain::channel::Channel;
use caelumora_domain::session::Session;
use caelumora_entity::lifecycle::Lifecycle;
use std::fmt;
use std::sync::Arc;

/// The lifecycles of sessions and their channels, and the own projects of sessions.
pub(crate) struct SessionManager {
    /// By which its sessions are made, deleted, restored and purged by the procedures, each change
    /// but a purge announced as it is stored (issue 593).
    session_lifecycle: Arc<Lifecycle<Session>>,
    /// Shared with the lifecycle of sessions, whose dependents their channels are, each purged with
    /// its own dependents.
    channel_lifecycle: Arc<Lifecycle<Channel>>,
    /// The finder of the sessions' own projects, a dependent part of the lifecycle of sessions.
    own_projects: Arc<OwnProject>,
}

impl fmt::Debug for SessionManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionManager").finish_non_exhaustive()
    }
}

impl SessionManager {
    /// The manager of the sessions and channels `session_lifecycle` and `channel_lifecycle` keep,
    /// and of the sessions' own projects `own_projects` finds.
    pub fn new(
        session_lifecycle: Arc<Lifecycle<Session>>,
        channel_lifecycle: Arc<Lifecycle<Channel>>,
        own_projects: Arc<OwnProject>,
    ) -> Self {
        Self { session_lifecycle, channel_lifecycle, own_projects }
    }

    /// The lifecycle of its sessions: each made, deleted, restored and purged by the procedures of
    /// a session through it, and announced as it is (`procedure::session`).
    pub fn session_lifecycle(&self) -> &Arc<Lifecycle<Session>> {
        &self.session_lifecycle
    }

    /// The lifecycle of the channels of its sessions: each made, deleted and restored by the
    /// procedures of a channel through it, and announced as it is (`procedure::channel`), and
    /// purged with its session (`procedure::session`).
    pub fn channel_lifecycle(&self) -> &Arc<Lifecycle<Channel>> {
        &self.channel_lifecycle
    }

    /// The own projects of its sessions: where a procedure finds the own project of a session, as
    /// the lifecycle of sessions finds it as its dependent part, and has a new one made for a
    /// session whose own was lifted.
    pub fn own_projects(&self) -> &Arc<OwnProject> {
        &self.own_projects
    }
}
