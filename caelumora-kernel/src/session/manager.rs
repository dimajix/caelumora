//! `SessionManager`: the sessions of the process - the register of those that run here, which it
//! starts, holds against the other processes that share the stores and stops, and the lifecycles
//! of sessions and their channels, by which the procedures of a session make, delete, restore and
//! purge them (`procedure::session`, issue 593).

use super::{SessionError, SessionLoop};
use crate::behind::KeptBehind;
use crate::channel::Ending;
use crate::event::EventBus;
use crate::group::GroupManager;
use crate::kernel::Kernel;
use crate::lifecycle::Lifecycle;
use crate::procedure::ProcedureError;
use anyhow::Result;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::event::{Announcing, EventPublisher, GlobalEvent};
use caelumora_domain::group::GroupId;
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreResult, Stored};
use caelumora_security::{ActionType, Enforcement, Policies, SecurityContext};
use caelumora_store::sessions::{SessionHold, SessionLocks};
use caelumora_store::EntityStores;
use dashmap::DashMap;
use futures::future::{self, FutureExt};
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Weak};
use tokio::task::JoinHandle;

/// The sessions of the process: the register of those that run here, which it starts, finds, holds
/// against the other processes that share the stores and stops, and the lifecycles of sessions and
/// their channels.
pub(crate) struct SessionManager {
    /// The sessions that run here, each owned by the task it runs in, which holds its loop
    /// (`start`): found here as long as it runs (issue 601). Unlike the registers of the
    /// controllers, it prunes no entry whose loop is gone, which only the end of the runtime
    /// leaves: it is removed by `stop_running`, with its handle and its hold.
    sessions: DashMap<SessionId, Weak<SessionLoop>>,
    handles: DashMap<SessionId, JoinHandle<()>>,
    /// What holds a session for this process against the others that share the stores (issue
    /// 554), if any do; and the holds of the sessions that run here, let go as they stop.
    locks: Option<Arc<dyn SessionLocks>>,
    holds: DashMap<SessionId, SessionHold>,
    /// The kernel it starts its sessions in, which holds it - known weakly, made with it, as the
    /// kernel's `ProcedureExecutor` knows it (issue 601).
    kernel: Weak<Kernel>,
    /// The services it works with, given as it is made (issue 229).
    policies: Policies,
    events: Arc<EventBus>,
    /// What purges the group of the participants of a channel with it (issue 348).
    groups: Arc<GroupManager>,
    /// What the plugins keep behind a channel, removed as it is purged (issue 607).
    kept_behind: Vec<Arc<dyn KeptBehind<Channel>>>,
    /// The lifecycles of what it is the manager of, by which its sessions and their channels are
    /// made, deleted, restored and purged - by it, or by the procedures through it -, each change
    /// but a purge announced as it is stored (issue 593).
    session_lifecycle: Lifecycle<Session>,
    channel_lifecycle: Lifecycle<Channel>,
}

impl fmt::Debug for SessionManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionManager").finish_non_exhaustive()
    }
}

/// A session as [`SessionManager::find`] found it for a context that may
/// read it: running or not, each asked about alike.
#[expect(clippy::large_enum_variant, reason = "a value returned once and taken apart at once")]
pub(crate) enum Found {
    /// It runs: its loop.
    Running(Arc<SessionLoop>),
    /// It does not run: its document, from the store.
    Stored(Session),
}

impl Found {
    /// The session as it is now.
    pub(crate) fn session(&self) -> Session {
        match self {
            Found::Running(session_loop) => (*session_loop.session()).clone(),
            Found::Stored(session) => session.clone(),
        }
    }

    /// The session's attributes as they are now, without the rest of it.
    pub(crate) fn attributes(&self) -> SecurityAttributes {
        match self {
            Found::Running(session_loop) => session_loop.session().security_attributes.clone(),
            Found::Stored(session) => session.security_attributes.clone(),
        }
    }
}

impl SessionManager {
    /// The session manager of the kernel `kernel` - made with it, which holds it -, of the
    /// sessions and channels in `stores`, held against the other processes that share them by
    /// `locks`, if any do, asked by `policies` and announced on `events`, with the groups of their
    /// participants purged by `groups` and what the plugins keep behind a channel by `kept_behind`.
    pub(crate) fn new(
        kernel: Weak<Kernel>,
        stores: &EntityStores,
        locks: Option<Arc<dyn SessionLocks>>,
        policies: &Policies,
        events: Arc<EventBus>,
        groups: Arc<GroupManager>,
        kept_behind: Vec<Arc<dyn KeptBehind<Channel>>>,
    ) -> Self {
        let publisher: Arc<dyn EventPublisher> = Arc::<EventBus>::clone(&events);
        Self {
            sessions: DashMap::new(),
            handles: DashMap::new(),
            locks,
            holds: DashMap::new(),
            policies: policies.clone(),
            events,
            groups,
            kept_behind,
            session_lifecycle: Lifecycle::new(&stores.sessions, Arc::clone(&publisher)),
            channel_lifecycle: Lifecycle::new(&stores.channels, publisher),
            kernel,
        }
    }

    /// Starts `session`, stored already, with `channels` here, for a procedure that holds it
    /// exclusively: its loop built, registered and run in a task of its own, and announced as
    /// `session::STARTED`; held by `hold` - the session held for this process where others share
    /// the stores (`hold`, issue 554) - as long as it runs.
    ///
    /// The task owns the loop, the register only finds it (issue 601): it holds it until it is
    /// stopped, also once its `run` failed or panicked - the session stays registered as running
    /// then, as `SessionLoop::run` says -, or until the runtime it runs in ends.
    ///
    /// # Errors
    /// `ProcedureError::Gone` once its kernel is gone, as the process ends; whatever building the
    /// loop fails with (`SessionLoop::new`).
    pub(crate) async fn start(
        &self,
        session: Session,
        channels: Vec<Channel>,
        hold: Option<SessionHold>,
    ) -> Result<Arc<SessionLoop>> {
        let id = session.id;
        let session_loop = SessionLoop::new(session, channels, self.kernel()?).await?;
        self.sessions.insert(id, Arc::downgrade(&session_loop));
        if let Some(hold) = hold {
            self.holds.insert(id, hold);
        }

        let loop_for_task = Arc::clone(&session_loop);
        let handle = tokio::spawn(async move {
            // A panic caught, so that the loop is not dropped with what unwinds.
            match AssertUnwindSafe(loop_for_task.run()).catch_unwind().await {
                Ok(Err(e)) => tracing::error!("Session loop for {} failed: {}", id, e),
                Err(_) => tracing::error!("Session loop for {} panicked", id),
            }
            // Held until it is stopped, which aborts this.
            future::pending::<()>().await;
        });
        self.handles.insert(id, handle);

        self.events.announce(
            GlobalEvent::custom::<Session>(&id, session::STARTED, &()),
            &*session_loop.session(),
        );
        Ok(session_loop)
    }

    /// Session `id` held for this process against the others that share the stores (issue 554),
    /// for what a procedure that holds it does with it: `None` where it needs no hold of its own -
    /// it runs here, held as long as it runs, or no other process shares the stores.
    ///
    /// # Errors
    /// `SessionError::RunsElsewhere` if another process holds it; whatever asking reports.
    pub(crate) fn hold(&self, id: SessionId) -> Result<Option<SessionHold>> {
        let Some(locks) = &self.locks else { return Ok(None) };
        if self.holds.contains_key(&id) {
            return Ok(None);
        }
        match locks.try_hold(id)? {
            Some(hold) => Ok(Some(hold)),
            None => Err(SessionError::RunsElsewhere(id).into()),
        }
    }

    /// Removes what holding session `id` keeps against the other processes, once it is purged,
    /// while the caller holds it; nothing where no other process shares the stores (issue 554).
    ///
    /// # Errors
    /// As `SessionLocks::forget`.
    pub(crate) fn forget(&self, id: SessionId) -> StoreResult<()> {
        self.locks.as_ref().map_or(Ok(()), |locks| locks.forget(id))
    }

    /// Session `id` as `context` may read it: its loop if it runs, its
    /// document from the store if not. A running session is asked about
    /// like a stored one - `GetSession` with its attributes - so that it
    /// being in memory is no way around the policy (issue 11).
    ///
    /// # Errors
    /// `SessionError::NotFound` if there is no such session or `context`
    /// may not read it, alike whether it runs.
    pub(crate) async fn find(&self, context: &SecurityContext, id: SessionId) -> Result<Found> {
        match self.running(id) {
            Some(session_loop) => {
                let attributes = session_loop.session().security_attributes.clone();
                self.policies
                    .access_policy()
                    .require(context, ActionType::get(Session::KIND, &attributes), |_| {
                        SessionError::NotFound(id)
                    })
                    .await?;
                Ok(Found::Running(session_loop))
            }
            None => {
                let stored = self.session_lifecycle.store().get(context, id).await;
                Ok(Found::Stored(stored.map_err(SessionError::from)?))
            }
        }
    }

    /// The sessions that run: not one whose task ended with the runtime it ran in.
    pub(crate) fn running_ids(&self) -> Vec<SessionId> {
        self.sessions
            .iter()
            .filter(|entry| entry.value().strong_count() > 0)
            .map(|entry| *entry.key())
            .collect()
    }

    /// Stops session `id` if it runs, for a procedure that holds it exclusively. Its actors are
    /// ended first as `ending` says - told to stop, to be resumed when it runs again, or to leave
    /// for good (`SessionLoop::end_actors`) - and given `STOP_GRACE` to end by themselves, whoever
    /// did not aborted then, before the session's task is aborted (issue 377); once it has ended,
    /// and every channel's task is aborted with it, every channel it started is announced stopped,
    /// then the session (issue 593), and its hold for this process is let go. Nobody finds it
    /// running meanwhile. What runs in its channels besides - the commands - is the caller's to
    /// end.
    pub(crate) async fn stop_running(
        &self,
        id: SessionId,
        ending: Ending,
    ) -> Option<Arc<SessionLoop>> {
        let handle = self.handles.remove(&id).map(|(_, handle)| handle);
        let removed = self.sessions.remove(&id).and_then(|(_, s)| s.upgrade());
        if let Some(session_loop) = &removed {
            session_loop.end_actors(ending).await;
        }
        if let Some(handle) = handle {
            handle.abort();
            // Ended, so that no channel starts after it is announced stopped.
            let _ = handle.await;
        }
        self.holds.remove(&id);
        if let Some(session_loop) = &removed {
            session_loop.announce_channels_stopped();
            let session = session_loop.session();
            self.events
                .announce(GlobalEvent::custom::<Session>(&id, session::STOPPED, &()), &*session);
        }
        removed
    }

    /// Removes the document of channel `id` for good, with what the plugins keep behind it
    /// (`KeptBehind`, issue 607) and the group of its participants, in the kernel's name - marked
    /// deleted first if it is not: a channel of a session being purged, which is hidden with the
    /// session, or one whose creation failed -, since only what was deleted is purged (issue 164).
    /// What the plugins keep goes first, the first that fails ending it, so that the next purge
    /// finds the channel again. Announces nothing. `false` if there was none.
    ///
    /// # Errors
    /// Whatever the store or a plugin reports.
    pub(crate) async fn purge_channel(&self, id: ChannelId) -> StoreResult<bool> {
        for member in &self.kept_behind {
            member.remove_behind(id).await?;
        }
        self.groups.purge_participants(GroupId::of_channel(id)).await?;
        self.channel_lifecycle.purge_for_good(id).await
    }

    /// The kernel it starts its sessions in - for an undo that repeats procedures, and so holds it
    /// (`procedure::session::record_creation`).
    ///
    /// # Errors
    /// `ProcedureError::Gone` once it is gone, as the process ends.
    pub(crate) fn kernel(&self) -> Result<Arc<Kernel>, ProcedureError> {
        self.kernel.upgrade().ok_or(ProcedureError::Gone)
    }

    /// The lifecycle of its sessions: each made, deleted, restored and purged by the procedures of
    /// a session through it, and announced as it is (`procedure::session`).
    pub(crate) fn session_lifecycle(&self) -> &Lifecycle<Session> {
        &self.session_lifecycle
    }

    /// The lifecycle of the channels of its sessions: each made, deleted and restored by the
    /// procedures of a channel through it, and announced as it is (`procedure::channel`).
    pub(crate) fn channel_lifecycle(&self) -> &Lifecycle<Channel> {
        &self.channel_lifecycle
    }

    /// The loop of session `id`, if it runs: not if its task ended with the runtime it ran in.
    pub(crate) fn running(&self, id: SessionId) -> Option<Arc<SessionLoop>> {
        self.sessions.get(&id).and_then(|entry| entry.upgrade())
    }
}

#[cfg(test)]
mod tests {
    use crate::channel::Ending;
    use crate::session::testing::{running_session_of_a_user, test_kernel};
    use std::sync::Arc;
    use tokio::runtime::Runtime;

    /// Issue 601: the task of a running session owns it, the register only finds it - a session
    /// whose task ended with the runtime it ran in is found running no longer, nor listed among
    /// the running ones; stopping it finds no loop to stop.
    #[test]
    fn a_session_whose_task_ended_is_not_found_running() {
        let runtime = Runtime::new().expect("a runtime");
        let kernel = runtime.block_on(async { test_kernel() });
        let manager = kernel.session_manager();
        let id = runtime.block_on(async {
            let (session, _, _) = running_session_of_a_user(&kernel).await;
            assert!(manager.running(session.id()).is_some(), "found while it runs");
            session.id()
        });

        drop(runtime);
        assert!(manager.running(id).is_none(), "not found once its task ended");
        assert!(manager.running_ids().is_empty(), "not listed once its task ended");
        let stopping = manager.stop_running(id, Ending::Stop);
        let stopped = Runtime::new().expect("a runtime").block_on(stopping);
        assert!(stopped.is_none(), "no loop to stop");
    }

    /// Issue 601: the kernel holds its session manager, and a running session holds the kernel -
    /// no cycle: once the runtime that runs its sessions ends, nothing keeps the kernel.
    #[test]
    fn a_kernel_whose_sessions_run_is_let_go_once_their_runtime_ends() {
        let runtime = Runtime::new().expect("a runtime");
        let kernel = runtime.block_on(async {
            let kernel = test_kernel();
            running_session_of_a_user(&kernel).await;
            Arc::downgrade(&kernel)
        });

        drop(runtime);
        assert!(kernel.upgrade().is_none(), "let go with its sessions");
    }
}
