//! `InSession`: the step type of every procedure within a session (issues 636, 659) - one that
//! opens the session its caller reaches or changes what lies in it -, which reaches the session
//! for its caller, locks it and opens it for the procedure.

use super::{Compensation, Conflict, Key, Locks, Procedure};
use crate::kernel::Kernel;
use crate::session::{Found, SessionError, SessionLoop};
use async_trait::async_trait;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::Stored;
use caelumora_security::{AccessQuestions, ActionType, SecurityContext, JOIN};
use std::sync::Arc;

/// Locks session `id` to open it, as every procedure within a session does (`InSession`): shared
/// where it runs - which keeps it running -, exclusively where it is to be started.
///
/// # Errors
/// `Conflict` if it is held otherwise.
fn lock_to_open(kernel: &Kernel, locks: &mut Locks<'_>, id: SessionId) -> Result<(), Conflict> {
    let key = Key::Session(id);
    let runs = || kernel.session_manager().running(id).is_some();
    if runs() {
        locks.shared(key)?;
        if runs() {
            return Ok(());
        }
    }
    locks.exclusive(key)
}

/// A procedure within a session (issues 636, 659): one that opens the session its caller reaches
/// or changes what lies in it - a channel, a thread, someone taking part -, carried out as a
/// procedure. The session is read as the caller once, before anything is locked: one they do not
/// reach is neither locked nor held against the other processes, and answered as one that is not
/// there (`SessionError::NotFound`); one they reach is locked to be opened (`lock_to_open`), and
/// opened for the procedure as it is carried out, in the kernel's name (`open`) - starting it
/// follows from what was permitted.
#[async_trait]
pub trait InSession: Send + Sync + 'static {
    /// As `Procedure::Plan`.
    type Plan: Send;
    /// As `Procedure::Output`.
    type Output: Send + 'static;

    /// Who acts, on which session, and how they reach it.
    fn reach(&self) -> Reach<'_>;

    /// As `Procedure::enumerate`, below the session locked for it - `running` its loop if it runs
    /// here.
    async fn enumerate(
        &self,
        kernel: &Kernel,
        running: Option<&SessionLoop>,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict>;

    /// As `Procedure::carry_out`, in `session`, opened for it.
    async fn carry_out(
        self,
        plan: Self::Plan,
        kernel: &Kernel,
        session: Arc<SessionLoop>,
        log: &mut Compensation,
    ) -> Result<Self::Output, SessionError>;
}

/// Who acts on which session in a procedure within it, and how they reach it (`InSession`).
pub struct Reach<'a> {
    pub context: &'a SecurityContext,
    pub session: SessionId,
    pub by: Reaching,
}

/// How the caller of a procedure within a session reaches it (`InSession`).
#[derive(Debug, Clone, Copy)]
pub enum Reaching {
    /// They may read it.
    Reading,
    /// They may be taken into it: an entry of its access list lets them join it, or they may read
    /// it - who may join reads nothing of it before they did.
    Joining,
}

#[async_trait]
impl<P: InSession> Procedure for P {
    /// What `P` enumerated, or why its caller does not reach the session.
    type Plan = Result<P::Plan, SessionError>;
    type Output = P::Output;
    type Error = SessionError;

    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        let Reach { context, session, by } = self.reach();
        if let Err(error) = reached(kernel, context, session, by).await {
            return Ok(Err(error));
        }
        lock_to_open(kernel, locks, session)?;
        let running = kernel.session_manager().running(session);
        Ok(Ok(InSession::enumerate(self, kernel, running.as_deref(), locks).await?))
    }

    /// # Errors
    /// `SessionError::NotFound` if there is no such session or its caller does not reach it; as
    /// `open` and `P`.
    async fn carry_out(
        self,
        plan: Result<P::Plan, SessionError>,
        kernel: &Kernel,
        log: &mut Compensation,
    ) -> Result<P::Output, SessionError> {
        let plan = plan?;
        let id = self.reach().session;
        let session = open(kernel, &SecurityContext::system(), id).await?;
        InSession::carry_out(self, plan, kernel, session, log).await
    }
}

/// Whether `context` reaches session `id` as `by` asks, running or not.
///
/// # Errors
/// `SessionError::NotFound` if there is no such session or `context` does not reach it; whatever
/// reading it reports otherwise.
async fn reached(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
    by: Reaching,
) -> Result<(), SessionError> {
    match by {
        Reaching::Reading => {
            kernel.session_manager().find(context, id).await?;
            Ok(())
        }
        Reaching::Joining => {
            let system = SecurityContext::system();
            let found = kernel.session_manager().find(&system, id).await;
            let found = found.map_err(|_| SessionError::NotFound(id))?;
            let attributes = found.attributes();
            let access = kernel.access_policy();
            let reachable =
                access.check(context, ActionType::custom(Session::KIND, &JOIN, &attributes)).await
                    || access.may_read_session(context, &attributes).await;
            reachable.then_some(()).ok_or(SessionError::NotFound(id))
        }
    }
}

/// Session `id` for `context`, for a procedure that holds it as `lock_to_open` locks it -
/// exclusively where it does not run: the running one - whose channels left out as it started
/// whoever opens it has built again (`procedure::channel::Start`, issue 463) -, or loaded from the
/// store and started (`SessionManager::start`) - which announces it as `session::STARTED`, not as
/// created, as the session exists already -, its channels loaded in the kernel's name: starting a
/// session the caller may read follows from an action already permitted, and it must not fail
/// because the caller is not in one of its channels. An agent deleted or restored while its
/// channels were built the follower missed, as the session ran nowhere yet: its channels follow
/// their agents as it starts (`SessionLoop::follow_agents`).
///
/// # Errors
/// `SessionError::NotFound` if there is no such session or `context` may not read it; whatever
/// loading or starting it reports otherwise.
pub(crate) async fn open(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
) -> Result<Arc<SessionLoop>, SessionError> {
    let sessions = kernel.session_manager();
    let session = match sessions.find(context, id).await? {
        Found::Running(running) => return Ok(running),
        Found::Stored(session) => session,
    };
    let system = SecurityContext::system();
    let mut channels = Vec::with_capacity(session.channels.len());
    for channel in &session.channels {
        channels.push(kernel.entity_stores().channels.get(&system, *channel).await?);
    }
    let started = sessions.start(session, channels).await?;
    started.follow_agents(None).await;
    Ok(started)
}
