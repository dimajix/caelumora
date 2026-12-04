//! `InSession`: the step type of every procedure within a session (issues 636, 659) - one that
//! opens the session its caller reaches or changes what lies in it -, which reaches the session
//! for its caller, locks it and finds it for the procedure, running or stored (`SessionAt`), and
//! a channel of it (`ChannelAt`). `SessionAt` and `ChannelAt` decide and record nothing of their
//! own - what a change asks is the procedure's, what it records the controllers' -, but where a
//! procedure still needs its session to run (`SessionAt::started`).

use super::{Compensation, Conflict, Key, Locks, Procedure};
use crate::channel::ChannelLoop;
use crate::controller::{ChannelController, ChannelStateController, SessionController};
use crate::kernel::Kernel;
use crate::session::{reaches, Found, SessionError, SessionLoop, Unavailable};
use async_trait::async_trait;
use caelumora_domain::channel::{Channel, ChannelId};
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, StoreResultExt, Stored};
use caelumora_security::{AccessQuestions, ActionType, SecurityContext, JOIN};
use std::sync::Arc;

/// Locks session `id` for a procedure within it (`InSession`): shared where it runs - which keeps
/// it running -, exclusively where it does not - a procedure that starts it, or changes it without
/// starting it, holds it alone.
///
/// # Errors
/// `Conflict` if it is held otherwise.
fn lock_session(kernel: &Kernel, locks: &mut Locks<'_>, id: SessionId) -> Result<(), Conflict> {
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

/// A procedure within a session (issues 636, 659): one that opens the session its caller reaches or
/// changes what lies in it - a channel, a thread, someone taking part -, carried out as a
/// procedure. The session is read as the caller once, before anything is locked: one they do not
/// reach is neither locked nor held against the other processes, and answered as one that is not
/// there (`SessionError::NotFound`); one they reach is locked (`lock_session`), and found for the
/// procedure as it is carried out, in the kernel's name, running here or stored (`SessionAt`): a
/// procedure that needs it to run starts it itself (`SessionAt::started`).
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
        log: &mut Compensation,
    ) -> Result<Self::Output, SessionError>;
}

/// The session a procedure within it acts in, as it was found once locked (`InSession`, issue
/// 659): running here, or stored.
pub enum SessionAt {
    /// It runs here: its loop.
    Running(Arc<SessionLoop>),
    /// It does not run here: the controller of its document in this instance.
    Stopped(Arc<SessionController>),
}

impl SessionAt {
    /// The controller of its document in this instance, running or not.
    pub(crate) fn controller(&self) -> &Arc<SessionController> {
        match self {
            SessionAt::Running(running) => running.controller(),
            SessionAt::Stopped(controller) => controller,
        }
    }

    /// Its channel `id` as `context` reaches it `by` reading or joining it: the running one, or -
    /// the session not running - the channel read in the kernel's name and taken over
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
        let controller = kernel.controller_manager().channel_controller(channel).await;
        ChannelAt::stopped(kernel, controller).await
    }

    /// Its channel `id` as `context` reaches it as the views reach it - asked as `channel_for` asks
    /// it -, running or not, and also one that cannot run (issue 463): its document alone, nothing
    /// taken over - one whose history cannot be read is found so too. `None` if the session lists
    /// no such channel, and equally if `context` may not read it, or - the session not running -
    /// it is gone from the store.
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
    /// kernel's name - one gone is passed over.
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
        for channel in controller.load().channels.clone() {
            let read = kernel.entity_stores().channels.get(&system, channel).await.optional()?;
            documents.extend(read.map(Arc::new));
        }
        Ok(documents)
    }

    /// The running session, started where it does not run (`SessionManager::start`) - which
    /// announces it as `session::STARTED`, not as created, as the session exists already -, its
    /// channels loaded in the kernel's name: starting a session the caller reached follows from an
    /// action already permitted, and it must not fail because the caller is not in one of its
    /// channels. Whose channels left out as it started whoever opens it has built again
    /// (`procedure::channel::Start`, issue 463). An agent deleted or restored while its channels
    /// were built the follower missed, as the session ran nowhere yet: its channels follow their
    /// agents as it starts (`SessionLoop::follow_agents`). For what still needs the session to run.
    ///
    /// # Errors
    /// Whatever loading or starting it reports.
    pub(crate) async fn started(self, kernel: &Kernel) -> Result<Arc<SessionLoop>, SessionError> {
        let controller = match self {
            SessionAt::Running(running) => return Ok(running),
            SessionAt::Stopped(controller) => controller,
        };
        let session = Session::clone(&controller.load());
        let channels = SessionAt::Stopped(controller).channels(kernel).await?;
        let channels = channels.into_iter().map(|channel| Channel::clone(&channel)).collect();
        let started = kernel.session_manager().start(session, channels).await?;
        started.follow_agents(None).await;
        Ok(started)
    }
}

/// Channel `id` as `session`, a session that does not run, lists it, read in the kernel's name;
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
        lock_session(kernel, locks, session)?;
        let running = kernel.session_manager().running(session);
        Ok(Ok(InSession::enumerate(self, kernel, running.as_deref(), locks).await?))
    }

    /// # Errors
    /// `SessionError::NotFound` if there is no such session or its caller does not reach it; as
    /// `found` and `P`.
    async fn carry_out(
        self,
        plan: Result<P::Plan, SessionError>,
        kernel: &Kernel,
        log: &mut Compensation,
    ) -> Result<P::Output, SessionError> {
        let plan = plan?;
        let id = self.reach().session;
        let session = found(kernel, &SecurityContext::system(), id).await?;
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
    pub(crate) async fn stopped(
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
        let controllers = kernel.controller_manager();
        let state = controllers.channel_state_controller(&controller).await.map_err(unavailable)?;
        state
            .reconcile_stored(|participant| controllers.named(participant))
            .await
            .map_err(unavailable)?;
        Ok(ChannelAt::Stopped(controller, state))
    }

    /// The controller of its document in this instance, running or not.
    pub(crate) fn controller(&self) -> &Arc<ChannelController> {
        match self {
            ChannelAt::Running(running) => running.controller(),
            ChannelAt::Stopped(controller, _) => controller,
        }
    }

    /// Its state: the running channel's, which its loop follows, or the one taken over.
    pub(crate) fn state(&self) -> &Arc<ChannelStateController> {
        match self {
            ChannelAt::Running(running) => running.state(),
            ChannelAt::Stopped(_, state) => state,
        }
    }
}

/// Session `id` as `context` may read it, for a procedure that holds it - one within a session as
/// `lock_session` locks it, which reached it for its caller and reads it in the kernel's name, or
/// one of the session's that holds it exclusively: running here, or as the controller of its
/// document in this instance holds it, the store's document taken over
/// (`ControllerManager::session_controller`).
///
/// # Errors
/// `SessionError::NotFound` if there is no such session, or `context` may not read it; whatever
/// reading it reports otherwise.
pub(crate) async fn found(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
) -> Result<SessionAt, SessionError> {
    Ok(match kernel.session_manager().find(context, id).await? {
        Found::Running(running) => SessionAt::Running(running),
        Found::Stored(stored) => {
            SessionAt::Stopped(kernel.controller_manager().session_controller(stored).await)
        }
    })
}
