//! `InSession`: the step type of every procedure within a session (issues 636, 659) - one that
//! opens the session its caller reaches, or changes it or what lies in it -, which reaches the
//! session for its caller, locks it and finds it for the procedure, running or stored
//! (`SessionAt`), and a channel of it (`ChannelAt`). `SessionAt` and `ChannelAt` decide and record
//! nothing of their own: what a change asks is the procedure's, what it records the controllers'.

use crate::kernel::Kernel;
use crate::session::channel::{ChannelController, ChannelLoop, ChannelStateController};
use crate::session::{reaches, Found, SessionController, SessionError, SessionLoop, Unavailable};
use async_trait::async_trait;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::lock::Key;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, StoreResultExt};
use caelumora_domain::workspace::WorkspaceId;
use caelumora_entity::compensation::{as_one, Compensated, CompensationLog};
use caelumora_locks::{Conflict, Locked, Locks};
use caelumora_security::{AccessQuestions, SecurityContext, Verb, JOIN};
use std::sync::Arc;

/// Locks session `id` for a procedure within it (`InSession`): shared where it runs - which keeps
/// it running -, exclusively where it does not - a procedure that starts it, or changes it without
/// starting it, holds it alone.
///
/// # Errors
/// `Conflict` if it is held otherwise.
fn lock_session(kernel: &Kernel, locks: &mut Locks<'_>, id: SessionId) -> Result<(), Conflict> {
    let key = Key::Session(id);
    let runs = || kernel.session_register().running(id).is_some();
    if runs() {
        locks.shared(key)?;
        if runs() {
            return Ok(());
        }
    }
    locks.exclusive(key)
}

/// A procedure within a session (issues 636, 659): one that opens the session its caller reaches,
/// or changes it or what lies in it - a channel, a thread, someone taking part -, carried out as a
/// procedure. The session is read as the caller once, before anything is locked: one they do not
/// reach is neither locked nor held against the other processes, and answered as one that is not
/// there (`SessionError::NotFound`); one they reach is locked (`lock_session`), and found for the
/// procedure as it is carried out, in the system's name, running here or stored (`SessionAt`): none
/// starts it but opening it (`session::procedure::Open`). An implementor is a procedure once
/// `procedure_in_session!` names it.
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

    /// As `Procedure::carry_out`, in `session`, as it was found once locked.
    async fn carry_out(
        self,
        plan: Self::Plan,
        kernel: &Kernel,
        session: SessionAt,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<Self::Output, SessionError>;
}

/// The session a procedure within it acts in, as it was found once locked (`InSession`, `found`):
/// running here, or stored. Reachable outside the kernel, where `InSession` is not
/// (`session::procedure::SessionAt`): a procedure of another crate of the platform takes the
/// kernel's steps in it (`thread::open`, `participant::take_in`), and changes it by the building
/// blocks of its controller, which require the session's lock.
pub enum SessionAt {
    /// It runs here: its loop.
    Running(Arc<SessionLoop>),
    /// It does not run here: the controller of its document in this instance.
    Stopped(Arc<SessionController>),
}

impl SessionAt {
    /// The controller of its document in this instance, running or not.
    pub fn controller(&self) -> &Arc<SessionController> {
        match self {
            SessionAt::Running(running) => running.controller(),
            SessionAt::Stopped(controller) => controller,
        }
    }

    /// Has it hold `workspace`, or with `None` none, on behalf of `context`, for a procedure that
    /// `locked` proves holds it: stored (`SessionController::set_workspace`), and where it runs
    /// here, held by its loop. Taken back as a whole: the workspace before stored again, in the
    /// system's name, and then held by its loop. One its loop cannot hold is not stored either.
    ///
    /// # Errors
    /// As `SessionController::set_workspace`; whatever reading the workspace reports.
    pub async fn set_workspace(
        &self,
        locked: &Locked<'_>,
        context: &SecurityContext,
        workspace: Option<WorkspaceId>,
    ) -> Result<Compensated<()>, SessionError> {
        let SessionAt::Running(running) = self else {
            return self.controller().set_workspace(locked, context, workspace).await;
        };
        as_one("holding a session's workspace", async |log: &mut CompensationLog| {
            // Taken back last: once the workspace before is stored again, its loop holds it.
            let following = Arc::clone(running);
            log.record("holding a session's workspace", async move {
                Ok(following.follow_workspace().await?)
            });
            let set = running.controller().set_workspace(locked, context, workspace).await?;
            log.keep("storing a session's workspace", set);
            Ok(running.follow_workspace().await?)
        })
        .await
    }

    /// Its channel `id` as `context` reaches it `by` reading or joining it: the running one, or -
    /// the session not running - the channel read in the system's name and taken over
    /// (`ChannelAt::stopped`), the leaves its history missed recorded then (issue 659). Who reads
    /// it is asked whether they may, as `SessionLoop::channel_for` asks (`reaches`), before it is
    /// taken over; who joins it is not - joining it decides (`participant::take_in`).
    ///
    /// # Errors
    /// `SessionError::ChannelNotFound` if the session lists no such channel, and equally if
    /// `context` may not read it, or - the session not running - it is gone from the store;
    /// `ChannelUnavailable` for one that does not run in a session that runs (issue 463), and for
    /// one whose history cannot be read in one that does not (issue 659); whatever else reading
    /// or taking it over reports.
    pub(crate) async fn channel_for(
        &self,
        kernel: &Kernel,
        context: &SecurityContext,
        id: ChannelId,
        by: Reaching,
    ) -> Result<ChannelAt, SessionError> {
        let controller = match (self, by) {
            (SessionAt::Running(running), Reaching::Reading) => {
                return Ok(ChannelAt::Running(running.channel_for(context, id).await?));
            }
            (SessionAt::Running(running), Reaching::Joining) => {
                let not_found =
                    SessionError::ChannelNotFound { session: running.id(), channel: id };
                let (_, run) = running.listed_channel(id).ok_or(not_found)?;
                return Ok(ChannelAt::Running(running.running(id, run)?));
            }
            (SessionAt::Stopped(controller), _) => controller,
        };
        let session = controller.load();
        let not_found = || SessionError::ChannelNotFound { session: session.id, channel: id };
        let channel = listed_stored(kernel, &session, id).await?.ok_or_else(not_found)?;
        let reading = matches!(by, Reaching::Reading);
        if reading && !reaches(kernel.policies(), context, &session, &channel).await {
            return Err(not_found());
        }
        let controller = kernel.session_manager().channel_controller(channel).await;
        ChannelAt::stopped(kernel, controller).await
    }

    /// Its channel `id` as `context` reaches it to act in it, as a whole (`reaches`) - asked as
    /// `channel_for` asks it -, running or not, and also one that cannot run (issue 463): its
    /// document alone, nothing taken over - one whose history cannot be read is found so too.
    /// `None` if the session lists no such channel, and equally if `context` may not read it as a
    /// whole, or - the session not running - it is gone from the store.
    ///
    /// # Errors
    /// Whatever reading it reports but that it is gone.
    pub(crate) async fn listed_channel_for(
        &self,
        kernel: &Kernel,
        context: &SecurityContext,
        id: ChannelId,
    ) -> Result<Option<Arc<Channel>>, SessionError> {
        let controller = match self {
            SessionAt::Running(running) => {
                let listed = running.listed_channel_for(context, id).await;
                return Ok(listed.map(|(channel, _)| channel));
            }
            SessionAt::Stopped(controller) => controller,
        };
        let session = controller.load();
        let Some(channel) = listed_stored(kernel, &session, id).await? else { return Ok(None) };
        let reached = reaches(kernel.policies(), context, &session, &channel).await;
        Ok(reached.then(|| Arc::new(channel)))
    }

    /// The documents of the channels it lists: as the running session holds them, or read in the
    /// system's name - one gone is passed over.
    ///
    /// # Errors
    /// Whatever reading a channel reports but that it is gone.
    pub(crate) async fn channels(
        &self,
        kernel: &Kernel,
    ) -> Result<Vec<Arc<Channel>>, SessionError> {
        let controller = match self {
            SessionAt::Running(running) => {
                let listed = running.listed_channels().into_iter();
                return Ok(listed.map(|(channel, _)| channel).collect());
            }
            SessionAt::Stopped(controller) => controller,
        };
        let system = SecurityContext::system();
        let mut documents = Vec::new();
        let listed = controller.load().channels.clone();
        for channel in listed {
            let read = kernel.entity_stores().channels.get(&system, channel).await.optional()?;
            documents.extend(read.map(Arc::new));
        }
        Ok(documents)
    }
}

/// Channel `id` as `session`, a session that does not run, lists it, read in the system's name;
/// `None` if it lists no such channel, or it is gone.
///
/// # Errors
/// Whatever reading it reports but that it is gone.
async fn listed_stored(
    kernel: &Kernel,
    session: &Session,
    id: ChannelId,
) -> Result<Option<Channel>, SessionError> {
    if !session.channels.contains(&id) {
        return Ok(None);
    }
    let system = SecurityContext::system();
    Ok(kernel.entity_stores().channels.get(&system, id).await.optional()?)
}

/// Who acts on which session in a procedure within it, and how they reach it (`InSession`).
pub struct Reach<'a> {
    pub context: &'a SecurityContext,
    pub session: SessionId,
    pub by: Reaching,
}

/// How the caller of a procedure within a session reaches it (`InSession`), and a channel of it
/// (`SessionAt::channel_for`).
#[derive(Debug, Clone, Copy)]
pub enum Reaching {
    /// They may read it.
    Reading,
    /// They may be taken into it: of the session, an entry of its access list lets them join it,
    /// or they may read it - who may join reads nothing of it before they did; of a channel, they
    /// are not asked whether they may read it - joining it decides.
    Joining,
}

/// Implements `Procedure` for each procedure within a session named (`InSession`): reached, locked
/// and found by `enumerate` and `carry_out`. A blanket implementation over `InSession` would be one
/// of another crate's trait for any type, which Rust refuses.
macro_rules! procedure_in_session {
    ($($procedure:ty),+ $(,)?) => {$(
        #[async_trait::async_trait]
        impl caelumora_locks::Procedure for $procedure {
            /// What it enumerated, or why its caller does not reach the session.
            type Plan = Result<
                <$procedure as $crate::session::procedure::in_session::InSession>::Plan,
                $crate::session::SessionError,
            >;
            type Output = <$procedure as $crate::session::procedure::in_session::InSession>::Output;
            type Error = $crate::session::SessionError;
            type Context = $crate::kernel::Kernel;

            async fn enumerate(
                &self,
                kernel: &$crate::kernel::Kernel,
                locks: &mut caelumora_locks::Locks<'_>,
            ) -> Result<Self::Plan, caelumora_locks::Conflict> {
                $crate::session::procedure::in_session::enumerate(self, kernel, locks).await
            }

            /// # Errors
            /// `SessionError::NotFound` if there is no such session or its caller does not reach
            /// it; as `found` and the procedure.
            async fn carry_out(
                self,
                plan: Self::Plan,
                kernel: &$crate::kernel::Kernel,
                locks: &caelumora_locks::Locks<'_>,
                log: &mut caelumora_entity::compensation::CompensationLog,
            ) -> Result<Self::Output, $crate::session::SessionError> {
                $crate::session::procedure::in_session::carry_out(self, plan, kernel, locks, log)
                    .await
            }
        }
    )+};
}

/// `Procedure::enumerate` of `procedure`, within a session: reaches the session for its caller,
/// locks it and enumerates below it.
///
/// # Errors
/// `Conflict` as the locks answer.
pub(crate) async fn enumerate<P: InSession>(
    procedure: &P,
    kernel: &Kernel,
    locks: &mut Locks<'_>,
) -> Result<Result<P::Plan, SessionError>, Conflict> {
    let Reach { context, session, by } = procedure.reach();
    if let Err(error) = reached(kernel, context, session, by).await {
        return Ok(Err(error));
    }
    lock_session(kernel, locks, session)?;
    let running = kernel.session_register().running(session);
    Ok(Ok(InSession::enumerate(procedure, kernel, running.as_deref(), locks).await?))
}

/// `Procedure::carry_out` of `procedure`, within a session: finds the session, as locked, and
/// carries the procedure out in it.
///
/// # Errors
/// `SessionError::NotFound` if there is no such session or its caller does not reach it; as
/// `found` and `P`.
pub(crate) async fn carry_out<P: InSession>(
    procedure: P,
    plan: Result<P::Plan, SessionError>,
    kernel: &Kernel,
    locks: &Locks<'_>,
    log: &mut CompensationLog,
) -> Result<P::Output, SessionError> {
    let plan = plan?;
    let id = procedure.reach().session;
    let session = found(kernel, &SecurityContext::system(), id).await?;
    InSession::carry_out(procedure, plan, kernel, session, locks, log).await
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
            kernel.session_register().find(context, id).await?;
            Ok(())
        }
        Reaching::Joining => {
            let system = SecurityContext::system();
            let found = kernel.session_register().find(&system, id).await;
            let found = found.map_err(|_| SessionError::NotFound(id))?;
            let attributes = found.attributes();
            let access = kernel.access_policy();
            let reachable = access.may::<Session>(context, Verb::Custom(&JOIN), &attributes).await
                || access.may::<Session>(context, Verb::Get, &attributes).await;
            reachable.then_some(()).ok_or(SessionError::NotFound(id))
        }
    }
}

/// A channel a procedure within a session acts on, as it reached it (`SessionAt::channel_for`,
/// issue 659): running here, or not.
pub(crate) enum ChannelAt {
    /// It runs here: its loop.
    Running(Arc<ChannelLoop>),
    /// It does not run here: the controller of its document in this instance, and its state, taken
    /// over as stored as the procedure reached it (`stopped`).
    Stopped(Arc<ChannelController>, Arc<ChannelStateController>),
}

impl ChannelAt {
    /// The channel `controller` holds the document of, which does not run, found with its state
    /// taken over (`ChannelStateController::reconcile_stored`): as stored now - another process
    /// may have run it since -, the leaves its history missed recorded.
    ///
    /// # Errors
    /// `SessionError::ChannelUnavailable` for one whose state cannot be read
    /// (`Unavailable::History`), as a running session answers for it; what else reading or storing
    /// its state reports.
    pub async fn stopped(
        kernel: &Kernel,
        controller: Arc<ChannelController>,
    ) -> Result<Self, SessionError> {
        let unavailable = |cause: StoreError| match cause {
            StoreError::Unreadable { .. } => SessionError::ChannelUnavailable {
                session: controller.load().session_id,
                channel: controller.id(),
                cause: Arc::new(Unavailable::History(cause)),
            },
            cause => cause.into(),
        };
        let directory = kernel.actor_directory();
        let state = kernel.channel_states().controller(&controller).await.map_err(unavailable)?;
        state
            .reconcile_stored(|participant| directory.named(participant))
            .await
            .map_err(unavailable)?;
        Ok(ChannelAt::Stopped(controller, state))
    }

    /// The controller of its document in this instance, running or not.
    pub fn controller(&self) -> &Arc<ChannelController> {
        match self {
            ChannelAt::Running(running) => running.controller(),
            ChannelAt::Stopped(controller, _) => controller,
        }
    }

    /// Its state: the running channel's, which its loop follows, or the one taken over.
    pub fn state(&self) -> &Arc<ChannelStateController> {
        match self {
            ChannelAt::Running(running) => running.state(),
            ChannelAt::Stopped(_, state) => state,
        }
    }
}

/// Session `id` as `context` may read it, for a procedure that holds it - one within a session as
/// `lock_session` locks it, which reached it for its caller and reads it in the system's name, or
/// one of the session's that holds it exclusively: running here, or as the controller of its
/// document in this instance holds it, the store's document taken over
/// (`SessionManager::session_controller`).
///
/// # Errors
/// `SessionError::NotFound` if there is no such session, or `context` may not read it; whatever
/// reading it reports otherwise.
pub async fn found(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
) -> Result<SessionAt, SessionError> {
    Ok(match kernel.session_register().find(context, id).await? {
        Found::Running(running) => SessionAt::Running(running),
        Found::Stored(stored) => {
            SessionAt::Stopped(kernel.session_manager().session_controller(stored).await)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::SessionAt;
    use crate::session::SessionError;
    use crate::testing::World;
    use caelumora_domain::lock::Key;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::session::SessionId;
    use caelumora_locks::testing::TestLocks;
    use caelumora_locks::Uncovered;
    use caelumora_workspaces::WorkspaceSpec;
    use std::sync::Arc;

    /// A session holds a workspace by the proof of its lock alone: one of another session is
    /// refused, and the session neither stores nor holds it.
    #[tokio::test]
    async fn a_workspace_is_attached_by_the_proof_of_the_sessions_lock_alone() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let hers = Scope::UserScope { user_id: world.alice };
        let spec = WorkspaceSpec::new("docs", hers, "main");
        let docs = world.kernel.workspace_manager().create(&alice, spec).await.unwrap().id;
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let other = Key::Session(SessionId::new());
        let held = TestLocks::default();
        let locks = held.holding(other);
        let reached = SessionAt::Running(Arc::clone(&session));

        let locked = locks.locked(other).expect("held");
        let refused = reached.set_workspace(&locked, &alice, Some(docs)).await;
        let uncovered = match &refused {
            Err(SessionError::Failed(cause)) => cause.downcast_ref::<Uncovered>().is_some(),
            _ => false,
        };
        assert!(uncovered, "refused, uncovered: {:?}", refused.err());
        assert_eq!(session.session().workspace, None, "not stored");
        assert!(session.workspace().is_err(), "nor held");
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
    }
}
