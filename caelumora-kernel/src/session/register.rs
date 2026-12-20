//! `SessionRegister`: the sessions that run in this process, which it starts, leases against the
//! other processes that share the stores and stops, and where a session is found - running here,
//! or stored (issues 554, 601, 639).

use super::{SessionError, SessionLeases, SessionLoop};
use crate::event::EventBus;
use crate::kernel::Kernel;
use crate::procedure::ProcedureError;
use crate::session::channel::Ending;
use anyhow::Result;
use caelumora_domain::channel::Channel;
use caelumora_domain::event::{Announcing, GlobalEvent};
use caelumora_domain::security::SecurityAttributes;
use caelumora_domain::session;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::Stored;
use caelumora_security::{ActionType, Enforcement, Policies, SecurityContext};
use caelumora_store::sessions::{SessionLease, SessionLocks};
use caelumora_store::EntityStore;
use dashmap::DashMap;
use futures::future::{self, FutureExt};
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Weak};
use tokio::task::JoinHandle;

/// The sessions that run in this process, which it starts, leases against the other processes that
/// share the stores and stops; it finds a session where it is - running here, or stored.
pub(crate) struct SessionRegister {
    /// The sessions that run here, each owned by the task it runs in, which holds its loop
    /// (`start`): found here as long as it runs (issue 601). Unlike the registers of the
    /// controllers, it prunes no entry whose loop is gone, which only the end of the runtime
    /// leaves: it is removed by `stop_running`, with its handle and its lease.
    sessions: DashMap<SessionId, Weak<SessionLoop>>,
    handles: DashMap<SessionId, JoinHandle<()>>,
    /// The leases of this process on sessions against the others that share the stores (issue
    /// 554), if any do - shared with the procedures that lock them (issue 659) -; and those the
    /// sessions that run here keep, let go as they stop.
    leases: SessionLeases,
    running_leases: DashMap<SessionId, Arc<SessionLease>>,
    /// The kernel it starts its sessions in, which holds it - known weakly, made with it, as the
    /// kernel's `ProcedureExecutor` knows it (issue 601).
    kernel: Weak<Kernel>,
    /// The services it works with, given as it is made (issue 229).
    policies: Policies,
    events: Arc<EventBus>,
    /// Where a session is found that does not run here.
    stored: Arc<dyn EntityStore<Session>>,
}

impl fmt::Debug for SessionRegister {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionRegister").finish_non_exhaustive()
    }
}

/// A session as [`SessionRegister::find`] found it for a context that may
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

impl SessionRegister {
    /// The register of the kernel `kernel` - made with it, which holds it -, of the sessions
    /// `stored` keeps, leased against the other processes that share them by `locks`, if any do,
    /// asked by `policies` and announced on `events`.
    pub(crate) fn new(
        kernel: Weak<Kernel>,
        locks: Option<Arc<dyn SessionLocks>>,
        policies: &Policies,
        events: Arc<EventBus>,
        stored: Arc<dyn EntityStore<Session>>,
    ) -> Self {
        Self {
            sessions: DashMap::new(),
            handles: DashMap::new(),
            leases: SessionLeases::new(locks),
            running_leases: DashMap::new(),
            policies: policies.clone(),
            events,
            stored,
            kernel,
        }
    }

    /// Starts `session`, stored already, with `channels` here, for a procedure that holds it
    /// exclusively: its loop built, registered and run in a task of its own, and announced as
    /// `session::STARTED`; held for this process where others share the stores (issue 554) as long
    /// as it runs - by the lease the procedure's locks keep (`SessionLeases`, issue 659).
    ///
    /// The task owns the loop, the register only finds it (issue 601): it holds it until it is
    /// stopped, also once its `run` failed or panicked - the session stays registered as running
    /// then, as `SessionLoop::run` says -, or until the runtime it runs in ends.
    ///
    /// # Errors
    /// `ProcedureError::Gone` once its kernel is gone, as the process ends;
    /// `ProcedureError::RunsElsewhere` if another process holds it, which a procedure that locked
    /// it rules out; whatever building the loop fails with (`SessionLoop::new`).
    pub(crate) async fn start(
        &self,
        session: Session,
        channels: Vec<Channel>,
    ) -> Result<Arc<SessionLoop>> {
        let id = session.id;
        let lease = self.leases.lease(id)?;
        let session_loop = SessionLoop::new(session, channels, self.kernel()?).await?;
        self.sessions.insert(id, Arc::downgrade(&session_loop));
        if let Some(lease) = lease {
            self.running_leases.insert(id, lease);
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

    /// The leases of this process on sessions against the others that share the stores (issue
    /// 554), which the procedures' locks share with the sessions that run here (issue 659).
    pub(crate) fn leases(&self) -> &SessionLeases {
        &self.leases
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
                let stored = self.stored.get(context, id).await;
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
    /// then the session (issue 593), and its lease for this process released. Nobody finds it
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
        if let Some((_, lease)) = self.running_leases.remove(&id) {
            self.leases.release([lease]);
        }
        if let Some(session_loop) = &removed {
            session_loop.announce_channels_stopped();
            let session = session_loop.session();
            self.events
                .announce(GlobalEvent::custom::<Session>(&id, session::STOPPED, &()), &*session);
        }
        removed
    }

    /// The kernel it starts its sessions in - for an undo that repeats procedures, and so holds it
    /// (`session::procedure::record_creation`).
    ///
    /// # Errors
    /// `ProcedureError::Gone` once it is gone, as the process ends.
    pub(crate) fn kernel(&self) -> Result<Arc<Kernel>, ProcedureError> {
        self.kernel.upgrade().ok_or(ProcedureError::Gone)
    }

    /// The loop of session `id`, if it runs: not if its task ended with the runtime it ran in.
    pub(crate) fn running(&self, id: SessionId) -> Option<Arc<SessionLoop>> {
        self.sessions.get(&id).and_then(|entry| entry.upgrade())
    }
}

#[cfg(test)]
mod tests {
    use crate::session::channel::Ending;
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
        let register = kernel.session_register();
        let id = runtime.block_on(async {
            let (session, _, _) = running_session_of_a_user(&kernel).await;
            assert!(register.running(session.id()).is_some(), "found while it runs");
            session.id()
        });

        drop(runtime);
        assert!(register.running(id).is_none(), "not found once its task ended");
        assert!(register.running_ids().is_empty(), "not listed once its task ended");
        let stopping = register.stop_running(id, Ending::Stop);
        let stopped = Runtime::new().expect("a runtime").block_on(stopping);
        assert!(stopped.is_none(), "no loop to stop");
    }

    /// Issue 601: the kernel holds its register of sessions, and a running session holds the
    /// kernel - no cycle: once the runtime that runs its sessions ends, nothing keeps the kernel.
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
