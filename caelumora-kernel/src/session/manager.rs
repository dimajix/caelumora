//! `SessionManager`: the lifecycles of sessions and their channels, by which the procedures of a
//! session and of a channel make, delete, restore and purge them (`procedure::session`,
//! `procedure::channel`, issues 593, 639).

use caelumora_domain::channel::Channel;
use caelumora_domain::session::Session;
use caelumora_entity::lifecycle::Lifecycle;
use std::fmt;
use std::sync::Arc;

/// The lifecycles of sessions and their channels, as the `ProjectManager` keeps the projects'.
pub(crate) struct SessionManager {
    /// By which its sessions are made, deleted, restored and purged by the procedures, each change
    /// but a purge announced as it is stored (issue 593).
    session_lifecycle: Arc<Lifecycle<Session>>,
    /// Shared with the lifecycle of sessions, behind which their channels lie, each purged with
    /// what is kept behind it (issue 607).
    channel_lifecycle: Arc<Lifecycle<Channel>>,
}

impl fmt::Debug for SessionManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionManager").finish_non_exhaustive()
    }
}

impl SessionManager {
    /// The manager of the sessions and channels `session_lifecycle` and `channel_lifecycle` keep.
    pub(crate) fn new(
        session_lifecycle: Arc<Lifecycle<Session>>,
        channel_lifecycle: Arc<Lifecycle<Channel>>,
    ) -> Self {
        Self { session_lifecycle, channel_lifecycle }
    }

    /// The lifecycle of its sessions: each made, deleted, restored and purged by the procedures of
    /// a session through it, and announced as it is (`procedure::session`).
    pub(crate) fn session_lifecycle(&self) -> &Arc<Lifecycle<Session>> {
        &self.session_lifecycle
    }

    /// The lifecycle of the channels of its sessions: each made, deleted and restored by the
    /// procedures of a channel through it, and announced as it is (`procedure::channel`), and
    /// purged with its session (`procedure::session`).
    pub(crate) fn channel_lifecycle(&self) -> &Arc<Lifecycle<Channel>> {
        &self.channel_lifecycle
    }
}
