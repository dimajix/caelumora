//! The procedures of a session: opening, stopping, deleting, restoring and purging it, changing
//! what it is, and stopping every session as the process ends.
//!
//! Each locks its session exclusively, but opening or changing one that runs, which locks it
//! shared; deleting, restoring and purging one lock the project it lies in shared too. Nothing is
//! locked of a session there is none of. Opening and changing it, as every procedure within a
//! session, read it as its caller before they lock anything; the others, refused as they lock one
//! another process holds, tell so only to a caller who may read the session (`refused`).
//!
//! Each asks what the change asks and carries it out by the `SessionRegister`, which starts and
//! stops the sessions that run here, by the `SessionManager`, which holds the lifecycles of
//! sessions and their channels, each change announced as it is stored, by the cascade of a holder
//! (`holder`), by the session's loop and controller, and by the services of the kernel.
//!
//! The procedures over a session and other subjects lie in `crate::procedure`. They are
//! built of the steps offered here: a session made (`establish`, `record_creation`), locked
//! (`lock_if_there`), found (`in_session::found`), and refused to who may not read it (`refused`).

#[macro_use]
pub(crate) mod in_session;
pub mod channel;
pub mod follower;
pub(crate) mod holder;
pub mod participant;
pub mod thread;

pub use in_session::SessionAt;

use crate::kernel::Kernel;
use crate::lock::KernelExecutor;
use crate::session::channel::Ending;
use crate::session::{
    require_classification, Found, SessionController, SessionError, SessionLoop, SessionRegister,
};
use anyhow::Result;
use async_trait::async_trait;
use caelumora_domain::agent::AgentChannelState;
use caelumora_domain::channel::Channel;
use caelumora_domain::lock::Key;
use caelumora_domain::project::ProjectId;
use caelumora_domain::removal::Removal;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::state::State;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_entity::compensation::{all_or_nothing, CompensationLog};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_locks::{Conflict, Locks, Procedure, ProcedureError};
use caelumora_security::{ActionType, Enforcement, SecurityContext, STOP};
use caelumora_store::Deleted;
use follower::close_delegations_let_go;
use futures::future::{join_all, BoxFuture};
use holder::Cascaded;
use in_session::{InSession, Reach, Reaching};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

/// How long shutting the sessions down takes at most (issue 297): within the ten seconds Docker
/// leaves between SIGTERM and SIGKILL, with the actors' `STOP_GRACE` and the time a process's kill
/// waits.
pub(crate) const SHUTDOWN_BOUND: Duration = Duration::from_secs(8);

/// Records in `log` how creating session `id` in `kernel` is rolled back (`roll_back_creation`) -
/// before it is made: a session not made yet is not there to delete or purge, and what storing it
/// made of it is taken back by storing it already (`persist`). For every procedure that creates a
/// session.
pub(crate) fn record_creation(log: &mut CompensationLog, kernel: &Arc<Kernel>, id: SessionId) {
    let kernel = Arc::clone(kernel);
    log.record("creating the session", async move { roll_back_creation(&kernel, id).await });
}

/// Rolls back creating session `id`, not to be kept - not complete -, in the system's name -
/// making it was permitted: deleted and purged, with what was made in its scope; and what holding
/// it keeps against the other processes removed where nothing was stored to purge, as a refused
/// creation leaves it (issue 659).
///
/// # Errors
/// What deleting or purging it, or removing what holds it, reports.
async fn roll_back_creation(kernel: &Kernel, id: SessionId) -> Result<()> {
    let system = SecurityContext::system();
    let removal = Removal::now(system.caller_id);
    all_or_nothing("deleting a session not made", async |log: &mut CompensationLog| {
        delete(log, kernel, &system, id, &removal).await
    })
    .await?;
    if !purge(kernel, &system, id).await? {
        kernel.session_register().leases().forget(id)?;
    }
    Ok(())
}

/// Establishes the brand-new `session` with its `channels` - and its own project, which its
/// lifecycle makes with it -, whose
/// creation `context` was asked for (`CreateSession`) before anything was found or made for it, for
/// a procedure that holds it - and so holds it for this process before anything is stored, so that
/// what cannot hold it leaves nothing behind (issue 554) -: stored (`persist`), which announces
/// each as it is made, then started (`SessionRegister::start`). The channels are empty (issue 420):
/// their founders join once the session runs, each admitted as they join
/// (`session::procedure::participant::take_in`).
///
/// # Errors
/// As `persist`; whatever starting the session reports.
pub(crate) async fn establish(
    kernel: &Kernel,
    context: &SecurityContext,
    mut session: Session,
    mut channels: Vec<Channel>,
) -> Result<Arc<SessionLoop>, SessionError> {
    persist(kernel, context, &mut session, &mut channels).await?;
    Ok(kernel.session_register().start(session, channels).await?)
}

/// Stores the brand-new `session` with its `channels`, whose creation `context` was asked for
/// (`CreateSession`), all of it or nothing (`all_or_nothing`), the channels as documents of their
/// own.
///
/// Each is stored by its lifecycle with its dependent parts made before it, in the system's name,
/// so that whoever a group lets read it hears of it:
///
/// - the session with the group of its participants, which it is read by, and its own project with
///   the group of its members;
/// - each channel with the group of its participants.
///
/// Each is announced as it is made. The classifications are validated first; the lifecycles ask to
/// create the session and each channel again, and the store once more, as they store them. If a
/// step fails, what was stored is taken back, the last first, in the system's name, since the
/// session's creation was permitted: marked deleted again with its parts, announced so, and
/// purged.
///
/// # Errors
/// `SessionError::ClassificationRefused` for a classification no channel may be given; whatever
/// the store reports.
pub(crate) async fn persist(
    kernel: &Kernel,
    context: &SecurityContext,
    session: &mut Session,
    channels: &mut [Channel],
) -> Result<(), SessionError> {
    let sessions = kernel.session_manager();
    for channel in channels.iter() {
        require_classification(kernel.confidentiality().as_ref(), &channel.classification)?;
    }
    all_or_nothing("storing a new session with its project and channels", async |log| {
        sessions.session_lifecycle().create(context, session).await?;
        {
            let (sessions, made) = (Arc::clone(sessions), session.clone());
            log.record("storing the session", async move {
                Ok(sessions.session_lifecycle().discard(&made).await?)
            });
        }
        for channel in channels.iter_mut() {
            sessions.channel_lifecycle().create(context, channel).await?;
            let (sessions, made) = (Arc::clone(sessions), channel.clone());
            log.record("storing a session's channel", async move {
                Ok(sessions.channel_lifecycle().discard(&made).await?)
            });
        }
        Ok(())
    })
    .await
}

/// Opens session `id` for `context`: the running one, or loaded from the store and started - which
/// announces it as `session::STARTED`, not as created, as the session exists already. Started
/// once, however many ask at the same time (issue 62): who comes second waits for the first and
/// gets the session it started - if they may read it. A channel whose components cannot be read is
/// left out as the session starts, and built again whenever the running session is opened
/// (`channel::Start`, issue 463).
pub struct Open {
    context: SecurityContext,
    id: SessionId,
}

impl Open {
    /// Opens session `id` for `context`.
    pub fn new(context: &SecurityContext, id: SessionId) -> Self {
        Self { context: context.clone(), id }
    }
}

procedure_in_session!(Open);

#[async_trait]
impl InSession for Open {
    type Plan = ();
    type Output = Arc<SessionLoop>;

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.id, by: Reaching::Reading }
    }

    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        _: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        Ok(())
    }

    /// The session, opened (`started`).
    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<Arc<SessionLoop>, SessionError> {
        started(kernel, session).await
    }
}

/// `session` running, started where it does not run (`SessionRegister::start`) - as `Open` opens
/// it, the one procedure that starts a session that exists (issue 659) -, its channels loaded in
/// the system's name: starting a session the caller reached follows from an action already
/// permitted, and it must not fail because the caller is not in one of its channels. What the
/// follower missed while its channels were built, as the session ran nowhere yet, it follows as it
/// starts: an agent deleted or restored, its channels following their agents
/// (`SessionLoop::follow_agents`), and a delegation let go - as a missed leave of its giver was
/// recorded, or announced again as its channel started (issue 598) -, its thread closed
/// (`follower::close_delegations_let_go`).
///
/// # Errors
/// Whatever loading or starting it reports.
async fn started(kernel: &Kernel, session: SessionAt) -> Result<Arc<SessionLoop>, SessionError> {
    let controller = match session {
        SessionAt::Running(running) => return Ok(running),
        SessionAt::Stopped(controller) => controller,
    };
    let session = Session::clone(&controller.load());
    let channels = SessionAt::Stopped(controller).channels(kernel).await?;
    let channels = channels.into_iter().map(|channel| Channel::clone(&channel)).collect();
    let started = kernel.session_register().start(session, channels).await?;
    started.follow_agents(None).await;
    close_delegations_let_go(kernel.procedures(), &started).await;
    Ok(started)
}

/// What `Update` changes of a session: applied to its controller, in the name of whoever asks.
type Change = Box<
    dyn FnOnce(Arc<SessionController>, SecurityContext) -> BoxFuture<'static, StoreResult<()>>
        + Send
        + Sync,
>;

/// Changes an attribute of session `id` on behalf of `context`, running or not, by its controller
/// (`SessionController::set_*`, each asking `UpdateSession` as it stores): held for it against
/// the other processes, so that the session's one writer stays the process that holds it - one that
/// another process holds refuses it (`SessionError::RunsElsewhere`) -, and one that does not run
/// is not started. Where it runs, its loop reads what it holds of it live. A procedure within the
/// session (`InSession`), which holds a session that runs shared: an attribute conflicts with no
/// structural change, only with another write of it, which its revision keeps apart. Unlike it,
/// `procedure::project::Move` and `procedure::workspace::AttachWorkspace`, which share a project or
/// a workspace with the group of the session's participants, hold it exclusively.
pub struct Update {
    context: SecurityContext,
    id: SessionId,
    change: Change,
}

impl Update {
    /// Changes session `id` on behalf of `context` as `change` changes its controller, which
    /// `change` keeps nothing of beyond itself: the controller of a session that does not run,
    /// kept, would write without the lease it is handed under.
    pub fn new(
        context: &SecurityContext,
        id: SessionId,
        change: impl FnOnce(Arc<SessionController>, SecurityContext) -> BoxFuture<'static, StoreResult<()>>
            + Send
            + Sync
            + 'static,
    ) -> Self {
        Self { context: context.clone(), id, change: Box::new(change) }
    }
}

procedure_in_session!(Update);

#[async_trait]
impl InSession for Update {
    type Plan = ();
    type Output = ();

    fn reach(&self) -> Reach<'_> {
        Reach { context: &self.context, session: self.id, by: Reaching::Reading }
    }

    /// Nothing beside the session.
    async fn enumerate(
        &self,
        _: &Kernel,
        _: Option<&SessionLoop>,
        _: &mut Locks<'_>,
    ) -> Result<(), Conflict> {
        Ok(())
    }

    /// # Errors
    /// What the change reports - `StoreError::PermissionDenied` if `context` may not change the
    /// session, `StoreError::Validation` for a value it does not take.
    async fn carry_out(
        self,
        (): (),
        _: &Kernel,
        session: SessionAt,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let Self { context, change, .. } = self;
        Ok(change(Arc::clone(session.controller()), context).await?)
    }
}

/// What a procedure on session `id` answers `context`, refused as it enumerated - `refusal`, that
/// another process holds the session (`Procedure::refused`) -: the refusal if they may read the
/// session, live or deleted, and `SessionError::NotFound` as for one that is not there otherwise,
/// so that whether another process holds a session is told only to whoever may read it (issue
/// 659).
pub(crate) async fn refused(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
    refusal: ProcedureError,
) -> SessionError {
    match sees(kernel, context, id).await {
        true => refusal.into(),
        false => SessionError::NotFound(id),
    }
}

/// Whether `context` may read session `id`, live or deleted.
pub(crate) async fn sees(kernel: &Kernel, context: &SecurityContext, id: SessionId) -> bool {
    let sessions = &kernel.entity_stores().sessions;
    kernel.session_register().find(context, id).await.is_ok()
        || sessions.get_deleted(context, id).await.is_ok()
}

/// Stops session `id` on behalf of `context` without deleting it: its channels and actors stop, for
/// everybody in it (`StopSession`) - each actor keeps what it is in the middle of, to be resumed
/// when the session runs again, and is given up to `STOP_GRACE` to store it (issue 377) -, and the
/// processes of its channels end (issue 254). Answers whether it ran.
pub struct Stop {
    context: SecurityContext,
    id: SessionId,
}

impl Stop {
    /// Stops session `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: SessionId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Stop {
    /// Whether there is the session.
    type Plan = bool;
    type Output = bool;
    type Error = SessionError;
    type Context = Kernel;

    /// Exclusively, so that a start under way is not missed (issue 62); not one there is none of.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        lock_if_there(kernel, locks, self.id).await
    }

    /// Asked whether it runs or not.
    ///
    /// # Errors
    /// `SessionError::NotFound` if there is no such session or `context` may not read it,
    /// `StoreError::PermissionDenied` if they may read but not stop it.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<bool, SessionError> {
        if !there {
            return Err(SessionError::NotFound(self.id));
        }
        let Self { context, id } = self;
        let sessions = kernel.session_register();
        let found = sessions.find(&context, id).await?;
        let attributes = found.attributes();
        let stopping = ActionType::custom(Session::KIND, &STOP, &attributes);
        kernel.access_policy().require(&context, stopping, StoreError::PermissionDenied).await?;
        if !matches!(found, Found::Running(_)) {
            return Ok(false);
        }
        let Some(stopped) = sessions.stop_running(id, Ending::Stop).await else { return Ok(false) };
        kernel.process_reaper().end_processes_in(&stopped.session().channels).await;
        Ok(true)
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> Result<bool, SessionError> {
        Err(refused(kernel, &self.context, self.id, refusal).await)
    }
}

/// Stops and deletes session `id` on behalf of `context` (`delete`): marked, with what goes with
/// it, until it is restored or purged. Answers `false` if there is no such session or `context` may
/// not read it, as every deletion answers (issue 510).
pub struct Delete {
    context: SecurityContext,
    id: SessionId,
}

impl Delete {
    /// Deletes session `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: SessionId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Delete {
    /// Whether there is the session.
    type Plan = bool;
    type Output = bool;
    type Error = SessionError;
    type Context = Kernel;

    /// Whether there is the session.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        lock_with_its_project(kernel, locks, self.id).await
    }

    /// # Errors
    /// As `delete`.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<bool, SessionError> {
        if !there {
            return Ok(false);
        }
        let Self { context, id } = self;
        let removal = Removal::now(context.caller_id);
        delete(log, kernel, &context, id, &removal).await
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> Result<bool, SessionError> {
        match refused(kernel, &self.context, self.id, refusal).await {
            SessionError::NotFound(_) => Ok(false),
            refusal => Err(refusal),
        }
    }
}

/// Restores the deleted session `id` on behalf of `context` (`restore`, issue 164); it is not
/// started.
pub struct Restore {
    context: SecurityContext,
    id: SessionId,
}

impl Restore {
    /// Restores session `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: SessionId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Restore {
    /// Whether there is the session.
    type Plan = bool;
    type Output = Session;
    type Error = SessionError;
    type Context = Kernel;

    /// Whether there is the session.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        lock_with_its_project(kernel, locks, self.id).await
    }

    /// # Errors
    /// As `restore`.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<Session, SessionError> {
        if !there {
            return Err(SessionError::NotFound(self.id));
        }
        restore(log, kernel, &self.context, self.id).await
    }

    async fn refused(
        self,
        kernel: &Kernel,
        refusal: ProcedureError,
    ) -> Result<Session, SessionError> {
        Err(refused(kernel, &self.context, self.id, refusal).await)
    }
}

/// Stops and deletes session `id` on behalf of `context`, marked with `removal`, its own or the
/// mark of a deletion it goes with, such as of the project it lies in.
///
/// It is for a procedure that holds the session exclusively until it is gone from the store, so
/// that nothing starts it again from there meanwhile. It is asked before anything happens
/// (`to_delete`), since a refused deletion must not stop the session on the way.
///
/// Deleting marks. The session is kept, with its channels and their state, hidden until it is
/// restored or purged. A channel is reached only through its session, so they are not announced
/// deleted. In this order:
///
/// 1. it is marked with its dependent parts, in the system's name: the groups of its participants
///    and its channels', and its own project with the group of its members; marked before what
///    lies in its scope, so that nothing of it goes unless its deletion was granted, and nothing
///    is put into its scope afterwards (`ScopeHolders`);
/// 2. what lies in its scope and in its own project's is deleted, as far as `context` may, all of
///    it with the session's mark, by `context`'s caller.
///
/// If something is left, `log` takes the marks away again with the dependent parts, in the system's
/// name since the deletion was permitted, and the session runs on if it ran, without what was
/// deleted. Once all of it went, its actors leave, as those of a deleted channel do, and the
/// processes of its channels end. Each mark is announced as it is set or taken away
/// (`SessionManager::session_lifecycle`). `false` if there is no such session or `context` may not
/// read it, as every deletion answers.
///
/// # Errors
/// As `to_delete`; `SessionError::ScopeNotEmpty` if something of its scope or its own project's is
/// left that `context` may not delete; whatever else the stores report.
pub(crate) async fn delete(
    log: &mut CompensationLog,
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
    removal: &Removal,
) -> Result<bool, SessionError> {
    let sessions = kernel.session_register();
    let Some(session) = to_delete(kernel, sessions, context, id).await? else {
        return Ok(false);
    };
    if !holder::delete(log, kernel, context, &session, removal).await? {
        return Ok(false);
    }
    if let Some(stopped) = sessions.stop_running(id, Ending::Leave).await {
        kernel.process_reaper().end_processes_in(&stopped.session().channels).await;
    }
    info!(session = %id, by = %context.caller_id, "Session deleted");
    Ok(true)
}

/// Session `id`, to be deleted on behalf of `context` (`delete`), as it is before it goes - the
/// events carry the attributes as they were, as once deleted they are nowhere to look up (issue
/// 39) -, once `context` may delete it. `None` if there is no such
/// session or `context` may not read it, as every deletion answers (issue 510).
///
/// # Errors
/// `StoreError::PermissionDenied` if they may read but not delete it; whatever the store reports.
async fn to_delete(
    kernel: &Kernel,
    sessions: &SessionRegister,
    context: &SecurityContext,
    id: SessionId,
) -> Result<Option<Session>, SessionError> {
    let session = match sessions.find(context, id).await {
        Ok(found) => found.session(),
        Err(error) if matches!(error.downcast_ref(), Some(SessionError::NotFound(_))) => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let deleting = ActionType::delete(Session::KIND, &session.security_attributes);
    kernel.access_policy().require(context, deleting, StoreError::PermissionDenied).await?;
    Ok(Some(session))
}

/// Restores the deleted session `id` on behalf of `context`, for a procedure that holds it
/// exclusively, as deleting and purging it do, so that a purge never meets it half restored
/// (`to_restore`).
///
/// In this order:
///
/// 1. its mark is taken away by its lifecycle with its dependent parts first, in the system's name:
///    the groups of its participants and theirs, and its own project; so whoever they let read the
///    session hears it restored, and its results have their place, whatever fails later;
/// 2. what lay in its scope and its own project's comes back, as far as `context` may restore it.
///
/// If `log` undoes the first, the session is marked again as it was with its parts, so that a
/// restoring tried again finds what went with it. What cannot come back is logged and stays
/// deleted, and the session comes back all the same. Each mark is announced as it is taken away or
/// set again (`SessionManager::session_lifecycle`). It is not started; opening it starts it, as any
/// stored session.
///
/// # Errors
/// As `to_restore`, and:
///
/// - `SessionError::NotFound` if there is no such deleted session or `context` may not see it as
///   its mark is taken away;
/// - `StoreError::PermissionDenied` if they may see but not restore it, asked by its lifecycle
///   before its parts come back;
/// - whatever the store reports as its parts are restored.
pub(crate) async fn restore(
    log: &mut CompensationLog,
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
) -> Result<Session, SessionError> {
    let deleted = to_restore(kernel, context, id).await?;
    let removal = deleted.removal.clone();
    // Its dependent parts first, the groups of its participants and its own project, so that
    // whoever they let read the session hears it restored. It is the last step that can fail.
    let session = holder::restore(log, kernel, context, deleted).await?;
    holder::restore_lying_in(kernel, context, &session, &removal).await;
    info!(session = %id, by = %context.caller_id, "Session restored");
    Ok(session)
}

/// The deleted session `id`, to be restored on behalf of `context` (`restore`), with its mark -
/// what was deleted with it carries it and comes back with it (issues 178, 469). A session that
/// lies in a shared project is not restored while the project is deleted: it comes back with the
/// project. Whether `context` may restore it is asked by its lifecycle, next (`Restore`, asked
/// last).
///
/// # Errors
/// `SessionError::NotFound` if there is no such deleted session, `context` may not see it
/// (`ReadDeleted`, asked first, issue 304) or its purge is begun (issue 496),
/// `SessionError::ProjectDeleted` if the shared project it lies in is deleted; whatever else the
/// store reports.
async fn to_restore(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
) -> Result<Deleted<Session>, SessionError> {
    let stores = kernel.entity_stores();
    let system = SecurityContext::system();
    // As `context`, so that whoever may not see it learns nothing more; one whose purge is begun
    // refused before anything else is asked, so that its own project, purged already, is not
    // taken for a shared one deleted.
    let lifecycle = kernel.session_manager().session_lifecycle();
    let deleted = lifecycle.deleted(context, id).await?;
    let (session, removal) = (&deleted.entity, &deleted.removal);
    let own = kernel.session_manager().own_projects().deleted_with(session, removal).await?;
    let lies_in_own = own.as_ref().is_some_and(|own| own.id == session.project);
    if !lies_in_own && stores.projects.get(&system, session.project).await.optional()?.is_none() {
        return Err(SessionError::ProjectDeleted(session.project));
    }
    // Whether they may restore it is asked by its lifecycle, before its dependent parts come back.
    Ok(deleted)
}

/// Removes the deleted session `id` for good on behalf of `context` (`purge`, issue 164). Answers
/// `false` if there was nothing deleted the caller could see, as every purge answers (issue 510).
pub struct Purge {
    context: SecurityContext,
    id: SessionId,
}

impl Purge {
    /// Purges session `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: SessionId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Purge {
    /// Whether there is the session.
    type Plan = bool;
    type Output = bool;
    type Error = SessionError;
    type Context = Kernel;

    /// Whether there is the session.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        lock_with_its_project(kernel, locks, self.id).await
    }

    /// # Errors
    /// As `purge`.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<bool, SessionError> {
        if !there {
            return Ok(false);
        }
        purge(kernel, &self.context, self.id).await
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> Result<bool, SessionError> {
        match refused(kernel, &self.context, self.id, refusal).await {
            SessionError::NotFound(_) => Ok(false),
            refusal => Err(refusal),
        }
    }
}

/// Removes the deleted session `id` for good on behalf of `context`.
///
/// It is for a procedure that holds the session exclusively, as deleting and restoring it do, and
/// the project it lies in, as purging a project purges the sessions in it
/// (`project::procedure::Purge`). So a purge never meets it half deleted or half restored. It goes
/// in the order of every purge (`Lifecycle::purge_with`):
///
/// 1. its purge begun;
/// 2. in the system's name, since the purge was permitted, its dependents, its channels with
///    theirs, and what lies in its scope and its own project's (`holder::purge`);
/// 3. its dependent parts and its document.
///
/// Only what was deleted is purged; the store asks `Purge`. A step that fails leaves the session
/// deleted, its purge begun, so that the next purge removes what is left. `false` if there was
/// nothing deleted the caller could see, as every purge answers.
///
/// # Errors
/// `StoreError::PermissionDenied` if they may see it but not purge it, or whatever the stores
/// report.
pub(crate) async fn purge(
    kernel: &Kernel,
    context: &SecurityContext,
    id: SessionId,
) -> Result<bool, SessionError> {
    let sessions = kernel.session_register();
    let purged = holder::purge::<Session>(kernel, context, id).await?;
    if purged {
        if let Err(e) = sessions.leases().forget(id) {
            warn!(session = %id, "What held a session purged is left: {e}");
        }
        info!(session = %id, by = %context.caller_id, "Session purged");
    }
    Ok(purged)
}

/// Locks session `id` exclusively, and the project it lies in - deleted or not - shared, as read
/// once the session is locked (`project_of`): deleting, restoring and purging a project enumerate
/// the sessions in it, so that every procedure that changes whether a session is in a project, or
/// whether it is deleted, locks that project (`project::procedure`). A project that cannot be read
/// is not locked: carrying the procedure out then fails at the session. Whether there is the
/// session (`is_there`): nothing is locked of one there is none of, live or deleted.
async fn lock_with_its_project(
    kernel: &Kernel,
    locks: &mut Locks<'_>,
    id: SessionId,
) -> Result<bool, Conflict> {
    if !lock_if_there(kernel, locks, id).await? {
        return Ok(false);
    }
    if let Ok(Some(project)) = project_of(kernel, id).await {
        locks.shared(Key::Project(project))?;
    }
    Ok(true)
}

/// The project session `id` lies in - running, stored or deleted -, read in the system's name;
/// `None` if there is no such session. Read live, then deleted, then live again, so that a session
/// whose mark is taken away between the first two reads is not missed.
///
/// # Errors
/// Whatever the store reports but that there is none.
async fn project_of(kernel: &Kernel, id: SessionId) -> Result<Option<ProjectId>, SessionError> {
    if let Some(running) = kernel.session_register().running(id) {
        return Ok(Some(running.session().project));
    }
    let system = SecurityContext::system();
    let sessions = &kernel.entity_stores().sessions;
    if let Some(session) = sessions.get(&system, id).await.optional()? {
        return Ok(Some(session.project));
    }
    if let Some(deleted) = sessions.get_deleted(&system, id).await.optional()? {
        return Ok(Some(deleted.entity.project));
    }
    Ok(sessions.get(&system, id).await.optional()?.map(|session| session.project))
}

/// Whether there is session `id`, as `project_of` reads it - one that cannot be read taken as one
/// that is -, so that a procedure locks, and holds against the other processes, no session there is
/// none of (issue 659), and answers as for one that is not there without reading again.
async fn is_there(kernel: &Kernel, id: SessionId) -> bool {
    !matches!(project_of(kernel, id).await, Ok(None))
}

/// A session is a holder the cascade goes through: what lies in its scope and its channels', and in
/// its own project's (`DependentPart::holds`), goes with it.
impl Cascaded for Session {
    type Error = SessionError;

    fn lifecycle(kernel: &Kernel) -> &Arc<Lifecycle<Session>> {
        kernel.session_manager().session_lifecycle()
    }
}

/// Locks session `id` exclusively, if there is it (`is_there`) - nothing of one there is none of,
/// live or deleted; whether there is.
///
/// # Errors
/// `Conflict` if it is held otherwise.
pub(crate) async fn lock_if_there(
    kernel: &Kernel,
    locks: &mut Locks<'_>,
    id: SessionId,
) -> Result<bool, Conflict> {
    if !is_there(kernel, id).await {
        return Ok(false);
    }
    locks.exclusive(Key::Session(id))?;
    Ok(true)
}

/// Stops every session that runs as Caelumora ends (issue 297), as `Stop` stops one, all at once -
/// each actor keeping what it is in the middle of, to be resumed when its session runs again -,
/// then ends, of the processes, only what does not outlive Caelumora (`ProcessReaper::shutdown`):
/// an Open Terminal instance keeps its processes, unlike at a stop. The last procedure of the
/// executor (`shut_down`).
struct ShutDown;

#[async_trait]
impl Procedure for ShutDown {
    type Plan = Vec<SessionId>;
    type Output = ();
    type Error = SessionError;
    type Context = Kernel;

    /// Every session that runs: none starts meanwhile, as the executor admits nothing any more and
    /// waited for what was under way.
    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Vec<SessionId>, Conflict> {
        let sessions = kernel.session_register();
        let ids = sessions.running_ids();
        for id in &ids {
            locks.exclusive(Key::Session(*id))?;
        }
        Ok(ids)
    }

    async fn carry_out(
        self,
        ids: Vec<SessionId>,
        kernel: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let sessions = kernel.session_register();
        join_all(ids.into_iter().map(|id| sessions.stop_running(id, Ending::Stop))).await;
        kernel.process_reaper().shutdown().await;
        Ok(())
    }
}

/// Shuts the sessions down as the process ends (issue 297): `procedures` admits nothing any more,
/// and every session that runs is stopped (`ShutDown`). Returns within `SHUTDOWN_BOUND`, leaving
/// whatever is still under way to end with the process: a shutdown that hangs is worse than none.
pub async fn shut_down(procedures: &KernelExecutor) {
    match procedures.shut_down(ShutDown, SHUTDOWN_BOUND).await {
        Some(Ok(())) => info!("Every session is shut down"),
        Some(Err(error)) => warn!("The sessions were shut down, but: {error}"),
        None => warn!(
            "Shutting the sessions down took longer than {:?}; what is still under way ends with \
             the process",
            SHUTDOWN_BOUND
        ),
    }
}

/// Starts again, as the process starts, every session in which an agent's work was under way when
/// it last ended (issue 388) - shut down or crashed -, as the state store's index of the work under
/// way lists them (`interrupted`): the turns stored mid-way go on from the step
/// they stood at, the remote tasks are followed again. Nobody asked for it, so the kernel opens
/// them in its own name (`Open`); what the agents then do is done in their own names, as at every
/// start. One after another, not bounded otherwise. A session that is gone or deleted is passed
/// over; the sessions with no work under way stay stopped until someone acts in them. Ends early
/// once the kernel's executor shuts down. Returns how many it started.
pub async fn resume_interrupted(kernel: &Kernel) -> usize {
    let system = SecurityContext::system();
    let mut started = 0;
    for id in interrupted(kernel).await {
        match kernel.procedures().run(Open::new(&system, id)).await {
            Ok(_) => {
                info!("Session {id} started again: work was under way in it");
                started += 1;
            }
            Err(error @ SessionError::ShuttingDown) => {
                info!("Sessions are no longer started again: {error}");
                break;
            }
            Err(error) => {
                info!("Session {id}, in which work was under way, is not started again: {error}")
            }
        }
    }
    started
}

/// The sessions in which an agent's work was under way when the process last ended (issue 388), as
/// the state store's index of the work under way lists them (`StateStore::under_way`), read in the
/// system's name; a channel that is gone is passed over.
async fn interrupted(kernel: &Kernel) -> Vec<SessionId> {
    let channels = match kernel.state_store().under_way(AgentChannelState::KIND).await {
        Ok(channels) => channels,
        Err(error) => {
            warn!("The work under way at the last end cannot be read, nothing is started again: {error}");
            return Vec::new();
        }
    };
    let system = SecurityContext::system();
    let mut sessions = HashSet::new();
    for channel_id in channels {
        match kernel.entity_stores().channels.get(&system, channel_id).await {
            Ok(channel) => {
                sessions.insert(channel.session_id);
            }
            Err(error) => {
                info!("Channel {channel_id}, in which work was under way, is passed over: {error}")
            }
        }
    }
    sessions.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::{Delete, Open, Purge, Restore, Update, SHUTDOWN_BOUND};
    use crate::error::is_forbidden;
    use crate::kernel::Kernel;
    use crate::lock::testing::{waits_for, Held};
    use crate::session::channel::STOP_GRACE;
    use crate::session::command::CommandExecutor;
    use crate::session::procedure::follower::SessionFollower;
    use crate::session::procedure::participant::Follow;
    use crate::session::testing::*;
    use crate::session::view::Viewer;
    use crate::session::SessionError;
    use crate::session::SessionLoop;
    use crate::testing::TestKernel;
    use crate::testing::World;
    use anyhow::Result;
    use async_trait::async_trait;
    use caelumora_agents::AgentError;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::actor::{ActorEvent, Envelope};
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::Agent;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::approval::Approval;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::channel::{self, Channel, ChannelId, ChannelState, Participant};
    use caelumora_domain::component::testing::make_bundle;
    use caelumora_domain::event::{EntityChange, GlobalEvent};
    use caelumora_domain::group::{Group, GroupId};
    use caelumora_domain::lock::Key;
    use caelumora_domain::project::Project;
    use caelumora_domain::project::ProjectId;
    use caelumora_domain::query::{Filter, Query};
    use caelumora_domain::removal::Removal;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{Grant, Secured, Subject};
    use caelumora_domain::session;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::turn::{GivenUpReason, TurnState};
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::language::Language;
    use caelumora_domain::value::name::{Name, ScopedName};
    use caelumora_domain::value::time_zone::TimeZone;
    use caelumora_entity::compensation::CompensationLog;
    use caelumora_locks::{Conflict, Locks, Procedure};
    use caelumora_projects::ProjectSpec;
    use caelumora_security::Policies;
    use caelumora_security::SecurityContext;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::testing::record_users;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{Deleted, Persistence, StateStore};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::Duration;
    use std::time::Instant;
    use tokio::sync::broadcast::Receiver;
    use tokio::sync::Semaphore;
    use tokio::time;

    /// A shared project of alice's.
    async fn project_of_alice(world: &World) -> ProjectId {
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: world.alice });
        world.kernel.project_manager().create(&World::as_user(world.alice), spec).await.unwrap().id
    }

    /// Opening a session that runs holds it shared, beside others that read it; opening one that
    /// does not run holds it exclusively, as it starts it.
    #[tokio::test]
    async fn opening_holds_a_running_session_shared_and_one_it_starts_exclusively() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let id = world.shared_session(&[], &[]).await.id();

        let held = Held::key(&executor, Key::Session(id), false).await;
        executor.run(Open::new(&alice, id)).await.expect("opened beside it");
        held.release().await;

        world.kernel.stop_session(&alice, id).await.unwrap();
        let held = Held::key(&executor, Key::Session(id), false).await;
        let opening = Open::new(&alice, id);
        waits_for(held, &executor, opening).await.expect("started once it is let go");
    }

    /// Deleting, restoring and purging a session hold the project it lies in, whose deletion
    /// enumerates the sessions in it.
    #[tokio::test]
    async fn deleting_restoring_and_purging_a_session_hold_its_project() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let id = world.shared_session(&[], &[]).await.id();
        let project = project_of_alice(&world).await;
        world.kernel.move_session(&alice, id, Some(project)).await.unwrap();

        let held = Held::key(&executor, Key::Project(project), true).await;
        let deleting = Delete::new(&alice, id);
        assert!(waits_for(held, &executor, deleting).await.unwrap(), "deleted once let go");

        let held = Held::key(&executor, Key::Project(project), true).await;
        let restoring = Restore::new(&alice, id);
        waits_for(held, &executor, restoring).await.expect("restored once it is let go");

        world.kernel.delete_session(&alice, id).await.unwrap();
        let held = Held::key(&executor, Key::Project(project), true).await;
        let purging = Purge::new(&World::system(), id);
        assert!(waits_for(held, &executor, purging).await.unwrap(), "purged once let go");
    }

    #[tokio::test]
    async fn create_session_emits_created_then_started() {
        let kernel = test_kernel();
        let register = kernel.session_register();
        let mut rx = kernel.event_bus().subscribe_all();
        let ctx = SecurityContext::default();

        let session = make_session("s1", UserId::new());
        let session_id = session.id;
        let channel_id = session.channels[0];

        create(&kernel, &ctx, session).await.unwrap();

        // Creating it announces these synchronously, in order, before it returns.
        let events = rx.drain().await;
        let created = events
            .iter()
            .position(|e| e.about::<Session>() == Some((session_id, &EntityChange::Created)));
        let ch_created = events.iter().position(|e| {
            e.about::<Channel>() == Some(((session_id, channel_id), &EntityChange::Created))
        });
        let started = events.iter().position(|e| {
            matches!(
                e.about::<Session>(),
                Some((id, EntityChange::Custom { name: session::STARTED, .. })) if id == session_id
            )
        });

        // The group of its participants before it, as whoever makes a change announces it, and
        // so that the group admits them as the bus delivers it (issue 593).
        let group_created = events.iter().position(|e| {
            e.about::<Group>() == Some((GroupId::of_session(session_id), &EntityChange::Created))
        });

        assert!(created.is_some(), "expected SessionCreated, got {:?}", events);
        assert!(ch_created.is_some(), "expected the channel created, got {:?}", events);
        assert!(started.is_some(), "expected SessionStarted, got {:?}", events);
        assert!(group_created.is_some(), "expected its group created, got {:?}", events);
        assert!(group_created < created, "its group first: {:?}", events);
        assert!(created < ch_created && ch_created < started, "wrong order: {:?}", events);

        // It is now persisted and running.
        assert!(kernel.entity_stores().sessions.get(&ctx, session_id).await.is_ok());
        assert!(register.running(session_id).is_some());

        kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    /// Deleting a session announces it deleted as it is marked, then stopped as it stops - whoever
    /// makes a change announces it (issue 593); its channels, hidden with it, are not announced.
    #[tokio::test]
    async fn delete_session_emits_deleted_then_stopped() {
        let kernel = test_kernel();
        let register = kernel.session_register();
        let ctx = SecurityContext::default();

        let session = make_session("s2", UserId::new());
        let session_id = session.id;
        let channel_id = session.channels[0];
        create(&kernel, &ctx, session).await.unwrap();

        // Subscribe after creation so we only observe the deletion events.
        let mut rx = kernel.event_bus().subscribe_all();
        assert!(kernel.delete_session(&ctx, session_id).await.unwrap());

        let events = rx.drain().await;
        let stopped = events.iter().position(|e| {
            matches!(
                e.about::<Session>(),
                Some((id, EntityChange::Custom { name: session::STOPPED, .. })) if id == session_id
            )
        });
        let ch_deleted = events.iter().any(|e| {
            e.about::<Channel>() == Some(((session_id, channel_id), &EntityChange::Deleted))
        });
        let deleted = events
            .iter()
            .position(|e| e.about::<Session>() == Some((session_id, &EntityChange::Deleted)));

        assert!(stopped.is_some(), "expected SessionStopped, got {:?}", events);
        assert!(!ch_deleted, "its channel is hidden with it, not deleted: {:?}", events);
        assert!(deleted.is_some(), "expected SessionDeleted, got {:?}", events);
        assert!(deleted < stopped, "wrong order: {:?}", events);

        assert!(kernel.entity_stores().sessions.get(&ctx, session_id).await.is_err());
        assert!(!register.running(session_id).is_some());
    }

    /// Issue 593: a session's stop announces every channel it started stopped, as it announced it
    /// started, and then the session - its channels no longer stop by themselves.
    #[tokio::test]
    async fn stopping_a_session_announces_its_channels_stopped_then_itself() {
        let kernel = test_kernel();
        let session = make_session("s3", UserId::new());
        let session_id = session.id;
        let channel_id = session.channels[0];
        let mut rx = kernel.event_bus().subscribe_all();
        let is_channel = |event: &GlobalEvent, wanted: &str| {
            matches!(
                event.about::<Channel>(),
                Some(((s, c), EntityChange::Custom { name, .. }))
                    if s == session_id && c == channel_id && *name == wanted
            )
        };
        create(&kernel, &SecurityContext::default(), session).await.unwrap();
        let started = time::timeout(Duration::from_secs(5), async {
            while !rx.recv().await.is_some_and(|event| is_channel(&event, channel::STARTED)) {}
        });
        started.await.expect("its channel is started");

        kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();

        let events = rx.drain().await;
        let ch_stopped = events.iter().position(|e| is_channel(e, channel::STOPPED));
        let stopped = events.iter().position(|e| {
            matches!(
                e.about::<Session>(),
                Some((id, EntityChange::Custom { name, .. }))
                    if id == session_id && *name == session::STOPPED
            )
        });
        assert!(ch_stopped.is_some(), "expected the channel stopped, got {events:?}");
        assert!(ch_stopped < stopped, "the channel, then the session: {events:?}");
    }

    /// A session is made with its dependent parts made first, deleted with them at once after its
    /// mark, and restored after them, each announced so.
    ///
    /// Its parts are the group of its participants, and its own project with the group of its
    /// members.
    #[tokio::test]
    async fn a_session_and_its_parts_are_announced_in_the_one_order() {
        let kernel = test_kernel();
        let mut rx = kernel.event_bus().subscribe_all();
        let session = make_session("ordered", UserId::new());
        let id = session.id;
        persist(&kernel, &SecurityContext::default(), session, &mut []).await;
        let told = |events: Vec<GlobalEvent>| {
            let told = |event: &GlobalEvent| {
                let change = event
                    .about::<Group>()
                    .map(|(_, change)| (change.clone(), "group"))
                    .or_else(|| event.about::<Project>().map(|(_, c)| (c.clone(), "project")))
                    .or_else(|| event.about::<Session>().map(|(_, c)| (c.clone(), "session")))?;
                Some(format!("{:?} {}", change.0, change.1))
            };
            events.iter().filter_map(told).collect::<Vec<_>>()
        };

        let made = ["Created group", "Created group", "Created project", "Created session"];
        assert_eq!(told(rx.drain().await), made, "its parts first, the own's group first");
        assert!(kernel.delete_session(&SecurityContext::system(), id).await.unwrap());
        let deleted = ["Deleted session", "Deleted group", "Deleted project", "Deleted group"];
        assert_eq!(told(rx.drain().await), deleted, "its parts at once after its mark");
        kernel.restore_session(&SecurityContext::system(), id).await.unwrap();
        let restored = ["Restored group", "Restored group", "Restored project", "Restored session"];
        assert_eq!(told(rx.drain().await), restored, "its parts before it, the own's group first");
    }

    #[tokio::test]
    async fn opening_a_stored_session_emits_started_but_not_created() {
        let kernel = test_kernel();
        let ctx = SecurityContext::default();

        // Persist a session directly, without going through `create`.
        let session = make_session("s3", UserId::new());
        let session_id = session.id;
        let mut channels = [main_channel(&session)];
        persist(&kernel, &ctx, session, &mut channels).await;

        let mut rx = kernel.event_bus().subscribe_all();
        kernel.open_session(&ctx, session_id).await.unwrap();

        let events = rx.drain().await;
        assert!(
            events.iter().any(|e| matches!(
                e.about::<Session>(),
                Some((id, EntityChange::Custom { name: session::STARTED, .. })) if id == session_id
            )),
            "expected SessionStarted, got {:?}",
            events
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e.about::<Session>(), Some((_, EntityChange::Created)))),
            "load must not emit SessionCreated, got {:?}",
            events
        );

        kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    #[tokio::test]
    async fn a_session_asked_for_at_the_same_time_starts_once() {
        let kernel = test_kernel();
        let ctx = SecurityContext::default();
        let session = make_session("concurrent", UserId::new());
        let session_id = session.id;
        let mut channels = [main_channel(&session)];
        persist(&kernel, &ctx, session, &mut channels).await;

        let mut rx = kernel.event_bus().subscribe_all();
        let (first, second, third) = tokio::join!(
            kernel.open_session(&ctx, session_id),
            kernel.open_session(&ctx, session_id),
            kernel.open_session(&ctx, session_id),
        );
        let (first, second, third) = (first.unwrap(), second.unwrap(), third.unwrap());
        assert!(
            Arc::ptr_eq(&first, &second) && Arc::ptr_eq(&first, &third),
            "one loop for all of them"
        );

        let started = rx
            .drain()
            .await
            .into_iter()
            .filter(|e| {
                matches!(
                    e.about::<Session>(),
                    Some((id, EntityChange::Custom { name: session::STARTED, .. }))
                        if id == session_id
                )
            })
            .count();
        assert_eq!(started, 1, "the session started once");
        kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    #[tokio::test]
    async fn a_stop_waits_for_a_start_under_way_and_then_stops_what_it_started() {
        /// A start of `session`, which holds it exclusively as `Open` does and registers it
        /// once `go` lets it go on.
        struct Starting {
            session: Session,
            channels: Vec<Channel>,
            go: Arc<Semaphore>,
        }

        #[async_trait]
        impl Procedure for Starting {
            type Plan = ();
            type Output = ();
            type Error = anyhow::Error;
            type Context = Kernel;

            async fn enumerate(&self, _: &Kernel, locks: &mut Locks<'_>) -> Result<(), Conflict> {
                locks.exclusive(Key::Session(self.session.id))
            }

            async fn carry_out(
                self,
                (): (),
                kernel: &Kernel,
                _: &Locks<'_>,
                _: &mut CompensationLog,
            ) -> Result<()> {
                self.go.acquire().await?.forget();
                kernel.session_register().start(self.session, self.channels).await?;
                Ok(())
            }
        }

        let kernel = test_kernel();
        let register = kernel.session_register();
        let ctx = SecurityContext::default();
        let session = make_session("stopped", UserId::new());
        let session_id = session.id;
        let mut channels = [main_channel(&session)];
        let session = persist(&kernel, &ctx, session, &mut channels).await;

        // A start under way holds the session ...
        let go = Arc::new(Semaphore::new(0));
        let channels = channels.to_vec();
        let start = Starting { session, channels, go: Arc::clone(&go) };
        let starting = tokio::spawn({
            let kernel = Arc::clone(&kernel);
            async move { kernel.procedures().run(start).await.unwrap() }
        });
        time::sleep(Duration::from_millis(50)).await;
        let stopping = tokio::spawn({
            let (kernel, system) = (Arc::clone(&kernel), SecurityContext::system());
            async move { kernel.stop_session(&system, session_id).await.unwrap() }
        });
        time::sleep(Duration::from_millis(50)).await;
        assert!(!stopping.is_finished(), "the stop waits for the start");

        // ... and registers the session before it lets go: the stop then
        // finds it, and nothing keeps running.
        go.add_permits(1);
        starting.await.unwrap();
        assert!(stopping.await.unwrap(), "the stop stopped what the start started");
        assert!(!register.running(session_id).is_some());
    }

    #[tokio::test]
    async fn a_session_has_the_global_commands_and_its_own_but_no_name_twice() {
        use caelumora_domain::command::HELP_KIND;
        use caelumora_domain::component::testing::make_components;
        let kernel = test_kernel();
        let names = |executor: CommandExecutor| async move {
            executor
                .commands()
                .descriptions()
                .into_iter()
                .map(|c| c.name.to_string())
                .collect::<Vec<_>>()
        };

        let session = make_session("plain", UserId::new());
        let executor =
            kernel.new_command_executor(&session).await.expect("the global commands build");
        assert_eq!(
            names(executor).await,
            vec![
                "agent cancel",
                "agent create",
                "agent delete",
                "agent list",
                "agent usage",
                "agent wakeup",
                "channel briefing",
                "channel create",
                "channel delete",
                "channel describe",
                "channel join",
                "channel leave",
                "channel list",
                "channel rename",
                "channel summary",
                "help",
                "participant add",
                "participant list",
                "participant nudge",
                "participant remove"
            ]
        );

        // A second /help from the session's own configuration - with the same
        // component id, which is fine across the two configurations.
        let mut session = make_session("clashing", UserId::new());
        session.components = make_components(&[("help", HELP_KIND)]);
        let error = kernel.new_command_executor(&session).await.expect_err("/help twice");
        assert!(error.to_string().contains("/help"), "{error}");
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn a_deleted_agent_rests_in_its_channels_keeps_its_name_and_comes_back_restored() {
        use caelumora_domain::channel::Participant;
        use caelumora_domain::testing::eventually;
        let kernel = test_kernel();
        // Followed as the programs follow them (issue 593).
        let _followed = SessionFollower::spawn(&kernel);
        let agents = kernel.agent_manager();
        let (system, ctx) = (SecurityContext::system(), SecurityContext::default());
        let helper = stored_agent(
            kernel.entity_stores(),
            "helper",
            make_personality("plain"),
            ActorId::User(UserId::new()),
        )
        .await;
        let actor = ActorId::Agent(helper.id);

        // In a running session's channel, and in a stopped one's.
        let mut running = make_session("running", UserId::new());
        running.participants = vec![Participant::Agent(helper.id)];
        let running = create(&kernel, &ctx, running).await.unwrap();
        let talk = running.create_channel(&ctx, spec("talk", vec![actor])).await.unwrap();
        let mut stopped = make_session("stopped", UserId::new());
        stopped.participants = vec![Participant::Agent(helper.id)];
        let mut channels = [main_channel(&stopped)];
        let stopped = persist(&kernel, &system, stopped, &mut channels).await;

        assert!(agents.delete(&ctx, helper.id).await.expect("deleted"));
        eventually(Duration::from_secs(2), "its actor stops in the running channel", async || {
            (!talk.participant_ids().contains(&actor)).then_some(())
        })
        .await;
        let rests = |channel: &Channel| {
            channel.participants.iter().any(|p| p.actor_id() == actor)
                && !channel.former.iter().any(|f| f.participant.actor_id() == actor)
        };
        assert!(rests(&talk.channel()), "it rests in the running channel");
        assert!(
            rests(
                &kernel.entity_stores().channels.get(&system, stopped.channels[0]).await.unwrap()
            ),
            "and in the stopped one"
        );
        assert!(
            kernel.entity_stores().agents.get(&system, helper.id).await.is_err(),
            "it is not there"
        );
        let views = kernel.views(Viewer::new(ctx.clone()));
        let reached = views.channel_of(running.id(), talk.id()).await.unwrap().there().unwrap();
        let former = reached.participant(actor).await.unwrap();
        assert!(
            former.former() && former.name().map(Name::as_str) == Some("helper"),
            "what it said keeps its sender"
        );
        assert_eq!(former.left().map(|left| left.by), Some(ctx.caller_id), "left as its mark says");
        assert!(!reached.participants().await.iter().any(|m| m.id() == actor), "no participant");
        assert!(
            reached.former_participants().await.iter().any(|m| m.id() == actor),
            "but a former one"
        );

        // A session that starts meanwhile leaves it out.
        let opened = kernel.open_session(&ctx, stopped.id).await.unwrap();
        let main = opened.channel(stopped.channels[0]).unwrap();
        assert!(!main.participant_ids().contains(&actor), "not run where it rests");

        agents.restore(&ctx, helper.id).await.expect("restored");
        eventually(Duration::from_secs(2), "it runs again in the running channel", async || {
            talk.participant_ids().contains(&actor).then_some(())
        })
        .await;
        eventually(Duration::from_secs(2), "and in the one started meanwhile", async || {
            main.participant_ids().contains(&actor).then_some(())
        })
        .await;
        let reached = views.channel_of(running.id(), talk.id()).await.unwrap().there().unwrap();
        assert!(!reached.participant(actor).await.unwrap().former(), "a participant again");
        assert!(agents.restore(&ctx, helper.id).await.is_err(), "not deleted");
        assert!(!agents.purge(&ctx, helper.id).await.unwrap(), "only what was deleted is purged");

        // Removed from a channel while it rests: restored, it is not back there.
        assert!(agents.delete(&ctx, helper.id).await.unwrap());
        eventually(Duration::from_secs(2), "its actor stops", async || {
            (!main.participant_ids().contains(&actor)).then_some(())
        })
        .await;
        let resting = main.leave(&ctx, actor).await.expect_err("its owner cannot take it out");
        assert!(is_forbidden(&resting), "it cannot be resolved (issue 562): {resting}");
        main.remove_participant(&ctx, actor).await.expect("removed while it rests");
        assert!(
            main.channel().former.iter().any(|f| f.participant.actor_id() == actor),
            "a former participant there"
        );

        // Its name taken meanwhile: not restored.
        let mut again = Agent::new(
            ScopedName::new("helper", Scope::GlobalScope).unwrap(),
            helper.personality_id,
            ActorId::User(UserId::new()),
        );
        kernel.entity_stores().agents.create(&system, &mut again).await.unwrap();
        let taken = agents.restore(&ctx, helper.id).await.expect_err("its name is taken");
        assert!(
            matches!(taken, AgentError::Store(StoreError::NameTaken { entity: "agent" })),
            "{taken}"
        );

        // Purged: a former participant still, not knowing when it left.
        assert!(agents.purge(&ctx, helper.id).await.expect("purged"));
        assert!(
            kernel.entity_stores().agents.get_deleted(&system, helper.id).await.is_err(),
            "nothing left to restore"
        );
        let reached = views.channel_of(running.id(), talk.id()).await.unwrap().there().unwrap();
        let purged = reached.participant(actor).await.unwrap();
        assert!(purged.former() && purged.left().is_none(), "former, without when");
        assert!(!agents.delete(&ctx, helper.id).await.unwrap(), "nothing to delete");
        kernel.stop_session(&system, running.id()).await.unwrap();
        kernel.stop_session(&system, opened.id()).await.unwrap();
    }

    #[tokio::test]
    async fn an_agent_deleted_unheard_of_is_found_out_as_the_session_is_followed_again() {
        use caelumora_domain::channel::Participant;
        let kernel = test_kernel();
        let (system, ctx) = (SecurityContext::system(), SecurityContext::default());
        let helper = stored_agent(
            kernel.entity_stores(),
            "helper",
            make_personality("plain"),
            ActorId::User(UserId::new()),
        )
        .await;
        let actor = ActorId::Agent(helper.id);
        let mut session = make_session("running", UserId::new());
        session.participants = vec![Participant::Agent(helper.id)];
        let session = create(&kernel, &ctx, session).await.unwrap();
        let talk = session.create_channel(&ctx, spec("talk", vec![actor])).await.unwrap();

        // Deleted with nothing announced, as if the session lost the event.
        assert!(talk.participant_ids().contains(&actor));
        let mut rx = kernel.event_bus().subscribe_all();
        kernel
            .entity_stores()
            .agents
            .delete(&system, helper.id, &Removal::now(system.caller_id))
            .await
            .unwrap();
        let following = Follow::session(session.id());
        kernel.procedures().run(following).await.unwrap();
        assert!(!talk.participant_ids().contains(&actor), "looking again, it stops the actor");
        let announced = rx.drain().await;
        assert!(
            announced.iter().any(|e| matches!(
                e.about::<Channel>(),
                Some((address, change))
                    if address == (session.id(), talk.id())
                        && change.data::<ActorId>(channel::LEFT) == Some(ActorId::Agent(helper.id))
            )),
            "as a leave: {announced:?}"
        );

        kernel.entity_stores().agents.restore(&system, helper.id).await.unwrap();
        let following = Follow::session(session.id());
        kernel.procedures().run(following).await.unwrap();
        assert!(talk.participant_ids().contains(&actor), "and starts it again");
        let announced = rx.drain().await;
        assert!(
            announced.iter().any(|e| matches!(
                e.about::<Channel>(),
                Some(((_, c), change))
                    if c == talk.id()
                        && change.data::<ActorId>(channel::JOINED)
                            == Some(ActorId::Agent(helper.id))
            )),
            "as a join: {announced:?}"
        );
        kernel.stop_session(&system, session.id()).await.unwrap();
    }

    #[tokio::test]
    async fn a_deleted_session_keeps_its_state_until_it_is_purged_and_can_be_restored() {
        let (entities, states) = (Arc::new(MemoryStore::new()), Arc::new(MemoryStore::new()));
        let store = Persistence::new(
            entities,
            Arc::<MemoryStore>::clone(&states),
            Policies::permitting_all(),
        )
        .unwrap();
        let kernel = TestKernel { store, ..Default::default() }.build();
        let stores = kernel.entity_stores();
        let states: &dyn StateStore = &*states;
        let ctx = SecurityContext::default();
        let session = make_session("two-stores", UserId::new());
        let (id, channel_id) = (session.id, session.channels[0]);
        create(&kernel, &ctx, session).await.unwrap();
        assert!(
            states.get::<ChannelState>(channel_id).await.unwrap().is_some(),
            "the channel keeps its state in the state store"
        );

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(stores.sessions.get(&ctx, id).await.is_err(), "not there");
        assert!(
            states.get::<ChannelState>(channel_id).await.unwrap().is_some(),
            "but kept, with its channels' state (issue 164)"
        );
        kernel.restore_session(&ctx, id).await.expect("restored");
        kernel.open_session(&ctx, id).await.expect("and opened as any stored session");
        assert!(kernel.restore_session(&ctx, id).await.is_err(), "not deleted");
        assert!(!kernel.purge_session(&ctx, id).await.unwrap(), "only what was deleted is purged");

        // A channel deleted from it before goes with it, too.
        let side = kernel
            .open_session(&ctx, id)
            .await
            .unwrap()
            .create_channel(&ctx, spec("side", vec![]))
            .await
            .unwrap()
            .id();
        assert!(
            kernel.open_session(&ctx, id).await.unwrap().delete_channel(&ctx, side).await.unwrap(),
            "deleted"
        );
        let kept = states.get::<ChannelState>(side).await.unwrap();
        assert!(kept.is_some(), "kept with the deleted channel");
        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(kernel.purge_session(&ctx, id).await.expect("purged"));
        assert!(stores.sessions.get_deleted(&ctx, id).await.is_err(), "nothing left to restore");
        assert!(
            states.get::<ChannelState>(channel_id).await.unwrap().is_none(),
            "deleted from the state store, not only from the entity store"
        );
        assert!(
            stores.channels.get(&ctx, channel_id).await.is_err(),
            "its channels go with it (issue 70)"
        );
        assert!(
            stores.channels.get_deleted(&ctx, side).await.is_err(),
            "also those deleted from it before"
        );
        assert!(states.get::<ChannelState>(side).await.unwrap().is_none(), "with their state");
    }

    /// A plugin's dependent of channels is purged when a channel is purged with its session, also
    /// a channel deleted from it before, after the channel's state.
    ///
    /// Where it cannot be purged, the session stays deleted, and the next purge tries again.
    #[tokio::test]
    async fn a_plugins_dependent_of_channels_goes_when_its_session_is_purged() {
        use caelumora_domain::store::{StoreError, StoreResult};
        use caelumora_entity::dependent::Dependent;
        use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
        use caelumora_store::StateStore;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Mutex;

        /// Records the channels whose purge reached it, and whether their state was gone by then;
        /// fails while `failing` is set.
        struct Recorder {
            states: Arc<dyn StateStore>,
            purged: Mutex<Vec<(ChannelId, bool)>>,
            failing: AtomicBool,
        }
        #[async_trait]
        impl Dependent<Channel> for Recorder {
            async fn purge(&self, channel: &Channel) -> StoreResult<()> {
                if self.failing.load(Ordering::SeqCst) {
                    return Err(StoreError::Backend("not now".to_string()));
                }
                let gone = self.states.get::<ChannelState>(channel.id).await?.is_none();
                self.purged.lock().unwrap().push((channel.id, gone));
                Ok(())
            }
        }
        /// Provides `Recorder` as a dependent of channels.
        struct AddsDependent(Arc<Recorder>);
        impl Plugin for AddsDependent {
            fn name(&self) -> &'static str {
                "dependent"
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let dependent: Arc<dyn Dependent<Channel>> = Arc::<Recorder>::clone(&self.0);
                builder.service(ServiceDecl::given("dependent").offers(dependent, Reach::SERVICES))
            }
        }

        let (entities, states) = (Arc::new(MemoryStore::new()), Arc::new(MemoryStore::new()));
        let recorder = Arc::new(Recorder {
            states: Arc::<MemoryStore>::clone(&states),
            purged: Mutex::new(Vec::new()),
            failing: AtomicBool::new(true),
        });
        let plugin = AddsDependent(Arc::clone(&recorder));
        let store = Persistence::new(
            entities,
            Arc::<MemoryStore>::clone(&states),
            Policies::permitting_all(),
        )
        .unwrap();
        let platform = Box::new(move |_: &mut _| vec![Arc::new(plugin) as _]);
        let kernel = TestKernel { store, platform, ..Default::default() }.build();
        let ctx = SecurityContext::default();
        let session = make_session("kept", UserId::new());
        let (id, main) = (session.id, session.channels[0]);
        let opened = create(&kernel, &ctx, session).await.unwrap();
        let side = opened.create_channel(&ctx, spec("side", vec![])).await.unwrap().id();
        assert!(opened.delete_channel(&ctx, side).await.unwrap(), "deleted before");
        assert!(kernel.delete_session(&ctx, id).await.unwrap());

        kernel.purge_session(&ctx, id).await.expect_err("its dependent cannot be purged");
        assert!(recorder.purged.lock().unwrap().is_empty(), "nothing purged");
        let stores = kernel.entity_stores();
        assert!(stores.sessions.get_deleted(&ctx, id).await.is_ok(), "the session stays deleted");

        recorder.failing.store(false, Ordering::SeqCst);
        assert!(kernel.purge_session(&ctx, id).await.expect("purged the second time"));
        let mut removed = recorder.purged.lock().unwrap().clone();
        removed.sort();
        let mut expected = vec![(main, true), (side, true)];
        expected.sort();
        assert_eq!(removed, expected, "of both channels, after their state");
    }

    /// Issue 467: a session is made with a project of its own, read by its
    /// participants, which goes, comes back and is purged with it, with the
    /// group of its members and what lies in its scope.
    #[tokio::test]
    async fn a_session_s_own_project_goes_and_comes_back_with_it() {
        use caelumora_domain::security::AclEntry;

        let kernel = test_kernel();
        let stores = kernel.entity_stores().clone();
        let mut events = kernel.event_bus().subscribe_all();
        let (ctx, system) = (SecurityContext::default(), SecurityContext::system());
        let owner = UserId::new();
        let session = make_session("with-results", owner);
        let id = session.id;
        let project = create(&kernel, &ctx, session).await.unwrap().session().project;

        let own = stores.projects.get(&system, project).await.expect("made with it");
        assert_eq!(
            (&own.name, own.owner()),
            (&Project::own_name(id), Some(owner)),
            "in its scope, its owner's"
        );
        let participants =
            AclEntry { subject: Subject::Group(GroupId::of_session(id)), grant: Grant::Read };
        assert!(own.security_attributes.acl.contains(&participants), "read by its participants");
        let members = GroupId::of_project(project);
        assert!(stores.groups.get(&system, members).await.is_ok(), "with the group of its members");
        assert!(
            events
                .drain()
                .await
                .iter()
                .any(|e| e.about::<Project>() == Some((project, &EntityChange::Created))),
            "announced"
        );
        let mut bundle = make_bundle("tools", &Scope::ProjectScope { project_id: project });
        stores.component_bundles.create(&system, &mut bundle).await.unwrap();

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(stores.projects.get(&system, project).await.is_err(), "deleted with it");
        assert!(stores.groups.get(&system, members).await.is_err(), "its group too");
        assert!(
            stores.component_bundles.get(&system, bundle.id).await.is_err(),
            "and what lies in its scope"
        );
        assert!(
            events
                .drain()
                .await
                .iter()
                .any(|e| e.about::<Project>() == Some((project, &EntityChange::Deleted))),
            "announced"
        );

        kernel.restore_session(&ctx, id).await.unwrap();
        assert!(stores.projects.get(&system, project).await.is_ok(), "restored with it");
        assert!(stores.groups.get(&system, members).await.is_ok(), "its group too");
        assert!(
            stores.component_bundles.get(&system, bundle.id).await.is_ok(),
            "and what lies in its scope"
        );
        assert!(
            events
                .drain()
                .await
                .iter()
                .any(|e| e.about::<Project>() == Some((project, &EntityChange::Restored))),
            "announced"
        );

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(kernel.purge_session(&ctx, id).await.unwrap());
        assert!(stores.projects.get_deleted(&system, project).await.is_err(), "purged with it");
        assert!(stores.groups.get_deleted(&system, members).await.is_err(), "its group too");
        assert!(
            stores.component_bundles.get_deleted(&system, bundle.id).await.is_err(),
            "and what lay in its scope"
        );
    }

    /// Issues 348, 467: what a session keeps with it - the groups of its participants and its
    /// channels', its own project with the group of its members - goes and comes back with it all
    /// or none: if its own project cannot go, or not come back, the session stays as it was, with
    /// its groups. Issue 469: a restoring that failed keeps its mark, and tried again, brings back
    /// all that went with it, what lay in its scope too.
    #[tokio::test]
    async fn a_session_keeps_its_groups_and_its_project_all_or_none() {
        let (kernel, passing) = failing_kernel(Project::KIND);
        let stores = kernel.entity_stores().clone();
        let (ctx, system) = (SecurityContext::default(), SecurityContext::system());
        let session = make_session("kept", UserId::new());
        let id = session.id;
        let project = create(&kernel, &ctx, session).await.unwrap().session().project;
        let groups_there = async || {
            let session = stores.groups.get(&system, GroupId::of_session(id)).await;
            let project = stores.groups.get(&system, GroupId::of_project(project)).await;
            (session.is_ok(), project.is_ok())
        };

        passing.store(0, Ordering::SeqCst);
        kernel.delete_session(&ctx, id).await.expect_err("its project cannot go");
        assert!(stores.sessions.get(&system, id).await.is_ok(), "the session is kept");
        assert!(stores.projects.get(&system, project).await.is_ok(), "with its project");
        assert_eq!(
            groups_there().await,
            (true, true),
            "and its groups, deleted before and restored again"
        );

        let mut bundle = make_bundle("tools", &Scope::SessionScope { session_id: id });
        stores.component_bundles.create(&system, &mut bundle).await.unwrap();
        assert!(kernel.delete_session(&ctx, id).await.expect("deleted now"));
        assert_eq!(groups_there().await, (false, false));
        let mark = stores.sessions.get_deleted(&system, id).await.unwrap().removal;
        passing.store(0, Ordering::SeqCst);
        kernel.restore_session(&ctx, id).await.expect_err("its project cannot come back");
        assert!(stores.sessions.get(&system, id).await.is_err(), "the session stays deleted");
        assert_eq!(
            groups_there().await,
            (false, false),
            "with its groups, restored before and deleted again"
        );
        assert!(stores.projects.get(&system, project).await.is_err(), "and its project");
        assert_eq!(
            stores.sessions.get_deleted(&system, id).await.unwrap().removal,
            mark,
            "marked as it was"
        );

        passing.store(usize::MAX, Ordering::SeqCst);
        kernel.restore_session(&ctx, id).await.expect("restored when tried again");
        assert_eq!(groups_there().await, (true, true), "with its groups");
        assert!(stores.projects.get(&system, project).await.is_ok(), "its project");
        assert!(
            stores.component_bundles.get(&system, bundle.id).await.is_ok(),
            "and what lay in its scope"
        );
    }

    /// Issue 659: the attributes of a session that does not run are changed by its controller
    /// without starting it, held against the other processes while it is changed - and refused
    /// while another holds it.
    #[tokio::test]
    async fn a_session_that_does_not_run_is_changed_without_starting_it() {
        let (kernel, locks) = shared_kernel();
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let session = make_session("changing", owner);
        let id = session.id;
        persist(&kernel, &ctx, session.clone(), &mut [main_channel(&session)]).await;
        let stored = async || kernel.entity_stores().sessions.get(&ctx, id).await.unwrap();
        let not_started = || kernel.session_register().running(id).is_none();
        let renaming = |name: &'static str| {
            Update::new(&ctx, id, move |session, context| {
                Box::pin(async move { session.set_name(&context, name).await })
            })
        };

        kernel.procedures().run(renaming("renamed")).await.expect("renamed");
        let languages = Update::new(&ctx, id, |session, context| {
            Box::pin(async move { session.set_language(&context, Some("de")).await })
        });
        kernel.procedures().run(languages).await.expect("held in German");
        let zones = Update::new(&ctx, id, |session, context| {
            Box::pin(async move { session.set_time_zone(&context, Some("Europe/Berlin")).await })
        });
        kernel.procedures().run(zones).await.expect("in Berlin's time");
        let changed = stored().await;
        assert_eq!(changed.name.as_str(), "renamed");
        assert_eq!(changed.language, Some(Language::new("de").unwrap()));
        assert_eq!(changed.time_zone, Some(TimeZone::new("Europe/Berlin").unwrap()));
        assert!(not_started(), "not started to change it");
        assert!(!locks.holds(id), "held only while it was changed");

        locks.elsewhere.lock().unwrap().insert(id);
        let refused = kernel.procedures().run(renaming("elsewhere")).await;
        let refused = refused.expect_err("refused while another process holds it");
        let elsewhere = matches!(
            refused,
            SessionError::RunsElsewhere(it) if it == id
        );
        assert!(elsewhere, "as running elsewhere: {refused:?}");
        assert_eq!(stored().await.name.as_str(), "renamed", "unchanged");
    }

    /// Issue 554: a session runs in one process of those that share the stores - held while it
    /// runs here, let go as it stops -, and is neither started, deleted, restored nor purged while
    /// another holds it; what held a session purged is forgotten.
    #[tokio::test]
    async fn a_session_another_process_holds_is_left_to_it() {
        let (kernel, locks) = shared_kernel();
        let ctx = SecurityContext::default();
        let session = make_session("shared", UserId::new());
        let id = session.id;
        let runs_elsewhere = |result: Result<_>| {
            let error = result.expect_err("refused");
            matches!(
                error.downcast_ref(),
                Some(SessionError::RunsElsewhere(it)) if *it == id
            )
        };

        create(&kernel, &ctx, session).await.unwrap();
        assert!(locks.holds(id), "held while it runs here");
        assert!(kernel.stop_session(&ctx, id).await.unwrap());
        assert!(!locks.holds(id), "let go as it stops");

        locks.elsewhere.lock().unwrap().insert(id);
        assert!(runs_elsewhere(kernel.open_session(&ctx, id).await.map(|_| ())), "not started");
        assert!(runs_elsewhere(kernel.delete_session(&ctx, id).await.map(|_| ())), "not deleted");
        locks.elsewhere.lock().unwrap().remove(&id);
        kernel.open_session(&ctx, id).await.expect("started once let go");
        assert!(kernel.delete_session(&ctx, id).await.unwrap(), "deleted while it runs here");
        assert!(!locks.holds(id), "stopped with it");

        locks.elsewhere.lock().unwrap().insert(id);
        assert!(runs_elsewhere(kernel.restore_session(&ctx, id).await.map(|_| ())), "not restored");
        assert!(runs_elsewhere(kernel.purge_session(&ctx, id).await.map(|_| ())), "not purged");
        locks.elsewhere.lock().unwrap().remove(&id);
        assert!(kernel.purge_session(&ctx, id).await.unwrap());
        assert_eq!(*locks.forgotten.lock().unwrap(), vec![id], "nothing of it stays");
        assert!(!locks.holds(id), "and nothing holds it");
    }

    /// Issue 496: a purge that fails part of the way - here as the document of its channel is
    /// marked - leaves the session deleted, its purge begun, and the next purge removes what is
    /// left.
    #[tokio::test]
    async fn a_purge_that_fails_part_of_the_way_is_finished_by_the_next() {
        let (kernel, passing) = failing_kernel(Channel::KIND);
        let stores = kernel.entity_stores().clone();
        let states = Arc::clone(kernel.state_store());
        let (ctx, system) = (SecurityContext::default(), SecurityContext::system());
        let session = make_session("purged", UserId::new());
        let (id, channel_id) = (session.id, session.channels[0]);
        create(&kernel, &ctx, session).await.unwrap();
        assert!(kernel.delete_session(&ctx, id).await.unwrap());

        passing.store(0, Ordering::SeqCst);
        kernel.purge_session(&ctx, id).await.expect_err("its channel cannot be marked");
        let left = stores.sessions.get_deleted(&system, id).await.expect("the session is left");
        assert!(left.entity.record().purging(), "its purge begun");
        assert!(stores.channels.get(&system, channel_id).await.is_ok(), "with its channel");
        assert!(
            states.get::<ChannelState>(channel_id).await.unwrap().is_some(),
            "and its state, which goes once the channel is marked, before its document (issue 639)"
        );
        assert!(kernel.restore_session(&ctx, id).await.is_err(), "not to be restored");

        passing.store(usize::MAX, Ordering::SeqCst);
        assert!(kernel.purge_session(&ctx, id).await.expect("purged when tried again"));
        assert!(stores.sessions.get_deleted(&system, id).await.is_err(), "the session is gone");
        assert!(stores.channels.get(&system, channel_id).await.is_err(), "and its channel");
        let state = states.get::<ChannelState>(channel_id).await.unwrap();
        assert!(state.is_none(), "with its state");
    }

    #[tokio::test]
    async fn a_purged_session_takes_the_attachments_of_its_channels_along() {
        use crate::testing::World;
        use bytes::Bytes;
        use caelumora_api::error::AttachmentError;
        use futures::stream;

        let world = World::new().await;
        let session = world.shared_session(&[], &[]).await;
        let (alice, system) = (World::as_user(world.alice), SecurityContext::system());
        let main = session.channels()[0].channel();
        let attachments = world.kernel.attachment_manager();
        let uploaded = attachments
            .create(
                &alice,
                &main,
                "a.txt",
                None,
                (1, Box::pin(stream::iter([Ok(Bytes::from_static(b"a"))]))),
            )
            .await
            .unwrap();

        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        assert!(world.kernel.delete_session(&alice, session.id()).await.unwrap());
        assert!(
            attachments.content_of(&uploaded).await.is_ok(),
            "kept while the session can be restored"
        );
        assert!(world.kernel.purge_session(&system, session.id()).await.unwrap());
        assert!(
            matches!(attachments.content_of(&uploaded).await, Err(AttachmentError::NotFound(_))),
            "gone with its channel's state"
        );
    }

    /// A channel taken back as it is made (`Lifecycle::discard`) takes its dependents along, as
    /// purging it does: its state and the attachments its history carries.
    #[tokio::test]
    async fn a_channel_taken_back_takes_its_state_and_attachments_along() {
        use crate::testing::World;
        use bytes::Bytes;
        use caelumora_api::content::ByteStream;
        use caelumora_api::error::AttachmentError;
        use futures::stream;

        let world = World::new().await;
        let session = world.shared_session(&[], &[]).await;
        let alice = World::as_user(world.alice);
        let main = session.channels()[0].channel();
        let attachments = world.kernel.attachment_manager();
        let file: ByteStream = Box::pin(stream::iter([Ok(Bytes::from_static(b"a"))]));
        let uploaded = attachments.create(&alice, &main, "a.txt", None, (1, file)).await.unwrap();
        world.kernel.stop_session(&alice, session.id()).await.unwrap();
        let states = world.kernel.state_store();
        assert!(states.get::<ChannelState>(main.id).await.unwrap().is_some(), "it has a state");

        let channels = world.kernel.session_manager().channel_lifecycle();
        channels.discard(&main).await.expect("taken back");
        assert!(states.get::<ChannelState>(main.id).await.unwrap().is_none(), "its state went");
        assert!(
            matches!(attachments.content_of(&uploaded).await, Err(AttachmentError::NotFound(_))),
            "and its attachments"
        );
    }

    #[tokio::test]
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    async fn what_lies_in_a_scope_goes_with_its_session_or_channel() {
        use caelumora_domain::agent::Personality;
        use caelumora_domain::user::UserId;

        let kernel = test_kernel();
        let personalities = Arc::clone(&kernel.entity_stores().personalities);
        let bundles = Arc::clone(&kernel.entity_stores().component_bundles);
        let agents = Arc::clone(&kernel.entity_stores().agents);
        let stores = kernel.entity_stores().clone();
        let (ctx, system) = (SecurityContext::default(), SecurityContext::system());
        let session = make_session("scoped", UserId::new());
        let id = session.id;
        let running = create(&kernel, &ctx, session).await.unwrap();
        let side = running.create_channel(&ctx, spec("side", vec![])).await.unwrap().id();

        let mut personality = Personality {
            name: ScopedName::new("planner", Scope::SessionScope { session_id: id }).unwrap(),
            ..make_personality("planner")
        };
        personalities.create(&system, &mut personality).await.unwrap();
        let mut bundle = make_bundle("tools", &Scope::SessionScope { session_id: id });
        bundles.create(&system, &mut bundle).await.unwrap();
        let agent_in = |name: &str, scope| {
            Agent::new(
                ScopedName::new(name, scope).unwrap(),
                personality.id,
                ActorId::User(UserId::new()),
            )
        };
        let mut sessions = agent_in("helper", Scope::SessionScope { session_id: id });
        let mut sides = agent_in("aside", Scope::ChannelScope { session_id: id, channel_id: side });
        let mut users = agent_in("own", Scope::UserScope { user_id: UserId::new() });
        let mut earlier = agent_in("earlier", Scope::SessionScope { session_id: id });
        for agent in [&mut sessions, &mut sides, &mut users, &mut earlier] {
            agents.create(&system, agent).await.unwrap();
        }
        agents.delete(&system, earlier.id, &Removal::now(system.caller_id)).await.unwrap();
        let present = |agent: &Agent| {
            let (agents, id) = (Arc::clone(&agents), agent.id);
            async move { agents.get(&SecurityContext::system(), id).await.is_ok() }
        };

        assert!(running.delete_channel(&ctx, side).await.unwrap(), "deleted");
        assert!(!present(&sides).await, "the channel's agent goes with it");
        let mark = stores.channels.get_deleted(&system, side).await.unwrap().removal;
        let group =
            stores.groups.get_deleted(&system, GroupId::of_channel(side)).await.unwrap().removal;
        assert_eq!(
            (&agents.get_deleted(&system, sides.id).await.unwrap().removal, &group),
            (&mark, &mark),
            "with its mark (issue 469)"
        );
        assert!(
            present(&sessions).await && present(&users).await,
            "the session's and the user's stay"
        );
        running.restore_channel(&ctx, side).await.unwrap();
        assert!(present(&sides).await, "and comes back with it");

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(
            !present(&sessions).await && !present(&sides).await,
            "the session's and its channels' go with it"
        );
        assert!(
            personalities.get(&system, personality.id).await.is_err(),
            "so do its personalities"
        );
        assert!(bundles.get(&system, bundle.id).await.is_err(), "and its component bundles");
        assert!(present(&users).await, "the user's stays");
        // One mark for all of it (issue 469): the session's, by whoever deleted it.
        let Deleted { entity: session, removal: mark } =
            stores.sessions.get_deleted(&system, id).await.unwrap();
        assert_eq!(mark.by, ctx.caller_id);
        let own = session.project;
        let marks = [
            agents.get_deleted(&system, sessions.id).await.unwrap().removal,
            agents.get_deleted(&system, sides.id).await.unwrap().removal,
            personalities.get_deleted(&system, personality.id).await.unwrap().removal,
            stores.groups.get_deleted(&system, GroupId::of_session(id)).await.unwrap().removal,
            stores.projects.get_deleted(&system, own).await.unwrap().removal,
        ];
        assert!(
            marks.iter().all(|marked| *marked == mark),
            "all with the session's mark: {marks:?}"
        );

        kernel.restore_session(&ctx, id).await.unwrap();
        assert!(present(&sessions).await && present(&sides).await, "back with it");
        assert!(personalities.get(&system, personality.id).await.is_ok());
        assert!(bundles.get(&system, bundle.id).await.is_ok());
        assert!(!present(&earlier).await, "but not what was deleted before it");

        // A name taken meanwhile (issue 250): that one stays deleted, the
        // others come back.
        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        let mut taker = agent_in("Aside", Scope::ChannelScope { session_id: id, channel_id: side });
        agents.create(&system, &mut taker).await.unwrap();
        kernel.restore_session(&ctx, id).await.unwrap();
        assert!(!present(&sides).await, "the one whose name is taken stays deleted");
        assert!(present(&sessions).await && present(&taker).await, "the others are back");

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(kernel.purge_session(&ctx, id).await.unwrap());
        for agent in [&sessions, &sides, &earlier, &taker] {
            assert!(
                agents.get_deleted(&system, agent.id).await.is_err(),
                "{} is purged with it",
                agent.name
            );
        }
        assert!(personalities.get_deleted(&system, personality.id).await.is_err());
        assert!(present(&users).await, "the user's is not");
    }

    #[tokio::test]
    async fn the_agents_of_a_scope_are_announced_as_they_go_and_purged_with_their_state() {
        use caelumora_domain::agent::{AgentChannelState, PersonalityId};
        use caelumora_domain::channel::ChannelId;
        use caelumora_domain::work::Work;

        let kernel = test_kernel();
        let agents = Arc::clone(&kernel.entity_stores().agents);
        let states = Arc::clone(kernel.state_store());
        let mut events = kernel.event_bus().subscribe_all();
        let (ctx, system) = (SecurityContext::default(), SecurityContext::system());
        let session = make_session("scoped", UserId::new());
        let id = session.id;
        create(&kernel, &ctx, session).await.unwrap();
        let agent_in = |scope| {
            Agent::new(
                ScopedName::new("helper", scope).unwrap(),
                PersonalityId::new(),
                ActorId::User(UserId::new()),
            )
        };
        let mut sessions = agent_in(Scope::SessionScope { session_id: id });
        let mut users = agent_in(Scope::UserScope { user_id: UserId::new() });
        let elsewhere = ChannelId::new();
        for agent in [&mut sessions, &mut users] {
            agents.create(&system, agent).await.unwrap();
            let mut state = AgentChannelState::default();
            let work = Work::new(Default::default(), None, Default::default(), Default::default());
            state.threads.entry(ThreadId::default()).or_default().turn =
                Some(TurnState { work, ..TurnState::default() });
            states.put((agent.id, elsewhere), &mut state).await.unwrap();
        }

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(
            events
                .drain()
                .await
                .iter()
                .any(|e| e.about::<Agent>() == Some((sessions.id, &EntityChange::Deleted))),
            "the session's agent is announced as it goes"
        );
        kernel.restore_session(&ctx, id).await.unwrap();
        assert!(
            events
                .drain()
                .await
                .iter()
                .any(|e| e.about::<Agent>() == Some((sessions.id, &EntityChange::Restored))),
            "and as it comes back"
        );

        assert!(kernel.delete_session(&ctx, id).await.unwrap());
        assert!(kernel.purge_session(&ctx, id).await.unwrap());
        let working = |agent: AgentId| {
            let states = Arc::clone(&states);
            async move {
                let state = states.get::<AgentChannelState>((agent, elsewhere)).await.unwrap();
                state.is_some_and(|state| state.turn(ThreadId::default()).is_some())
            }
        };
        assert!(!working(sessions.id).await, "its state is purged with it");
        assert!(working(users.id).await, "the user's agent keeps its own");
    }

    #[tokio::test]
    async fn a_running_session_is_no_way_around_the_policy() {
        use caelumora_domain::user::UserId;

        let kernel = owned_kernel(Default::default());

        let register = kernel.session_register();

        let as_user = |id| SecurityContext::new(ActorId::User(id));
        let (alice, bob, carol) = (UserId::new(), UserId::new(), UserId::new());
        let mut session = make_session("hers", alice);
        session.security_attributes = session
            .security_attributes
            .clone()
            .granting(Subject::Actor(ActorId::User(bob)), Grant::Read);
        let id = session.id;
        create(&kernel, &as_user(alice), session).await.expect("alice creates her own session");

        let refused =
            kernel.open_session(&as_user(carol), id).await.expect_err("carol may not see it");
        assert!(
            matches!(refused.downcast_ref::<SessionError>(), Some(SessionError::NotFound(_))),
            "not refused - absent: {refused}"
        );
        kernel.open_session(&as_user(bob), id).await.expect("a contributor opens it");

        let refused = kernel
            .delete_session(&as_user(bob), id)
            .await
            .expect_err("a contributor may not delete it");
        assert!(is_forbidden(&refused), "{refused}");
        assert!(
            register.running(id).is_some(),
            "a refused deletion must not stop the session on the way"
        );

        let refused =
            kernel.stop_session(&as_user(carol), id).await.expect_err("carol may not see it");
        assert!(
            matches!(refused.downcast_ref::<SessionError>(), Some(SessionError::NotFound(_))),
            "not refused - absent: {refused}"
        );
        let refused = kernel
            .stop_session(&as_user(bob), id)
            .await
            .expect_err("a contributor may not stop it");
        assert!(is_forbidden(&refused), "{refused}");
        assert!(register.running(id).is_some(), "it runs on");
        assert!(kernel.stop_session(&as_user(alice), id).await.unwrap(), "the owner stops it");
        assert!(!kernel.stop_session(&as_user(alice), id).await.unwrap(), "stopped already");

        assert!(kernel.delete_session(&as_user(alice), id).await.expect("the owner deletes it"));
        assert!(!register.running(id).is_some());
    }

    /// A running session of alice and an agent of hers that hangs in its
    /// answer to her hello (`Script::Hangs`): the kernel, alice's context,
    /// the session, the agent and what its channel takes in from the start
    /// of the answer on.
    async fn with_a_hanging_answer(
    ) -> (Arc<Kernel>, SecurityContext, Arc<SessionLoop>, ActorId, Receiver<Envelope>) {
        use crate::testing::{Script, ScriptedAgents};

        let store = Persistence::in_memory(Policies::permitting_all());
        let kernel = TestKernel {
            store: store.clone(),
            libraries: vec![Arc::new(ScriptedAgents(Script::Hangs))],
            ..Default::default()
        }
        .build();
        let alice = make_user("alice");
        let participants = record_users(kernel.entity_stores(), &[&alice]).await;
        let thinker = stored_agent(
            kernel.entity_stores(),
            "thinker",
            make_personality("thinker"),
            ActorId::User(alice.id),
        )
        .await;
        let agent = ActorId::Agent(thinker.id);

        let alice_ctx = SecurityContext::new(ActorId::User(alice.id));
        let mut session = make_session("thinking", UserId::new());
        session.participants = participants;
        session.participants.push(Participant::Agent(thinker.id));
        let session = create(&kernel, &alice_ctx, session).await.unwrap();
        let channel = session
            .create_channel(&alice_ctx, spec("talk", vec![ActorId::User(alice.id), agent]))
            .await
            .unwrap();
        let mut events = channel.observe();
        channel
            .user_actor(alice.id)
            .unwrap()
            .send_message(None, Some("hello".to_string()), None, Vec::new())
            .await
            .unwrap();
        time::timeout(Duration::from_secs(5), async {
            loop {
                let envelope = events.recv().await.expect("the channel is running");
                if envelope.context.sender_id == agent
                    && matches!(envelope.event, ActorEvent::ResponseStarted { .. })
                {
                    break;
                }
            }
        })
        .await
        .expect("the agent begins its answer");
        (kernel, alice_ctx, session, agent, events)
    }

    /// How the turns of `agent` ended among `events`, as far as they came.
    fn turns_given_up(events: &mut Receiver<Envelope>, agent: ActorId) -> Vec<GivenUpReason> {
        let mut given_up = Vec::new();
        while let Ok(envelope) = events.try_recv() {
            if let (true, ActorEvent::TurnGivenUp { reason, .. }) =
                (envelope.context.sender_id == agent, envelope.event)
            {
                given_up.push(reason);
            }
        }
        given_up
    }

    /// A session stopped (issue 377) has its actors stop, not leave: the
    /// answer under way is kept, not given up - and the stop waits for them
    /// to end by themselves, which takes less than the grace.
    #[tokio::test]
    async fn stopping_a_session_lets_its_agents_keep_their_turns() {
        let (kernel, alice, session, agent, mut events) = with_a_hanging_answer().await;

        let stopping = Instant::now();
        assert!(kernel.stop_session(&alice, session.id()).await.unwrap(), "it ran");
        assert!(stopping.elapsed() < STOP_GRACE, "the actors ended by themselves");
        assert_eq!(
            turns_given_up(&mut events, agent),
            Vec::<GivenUpReason>::new(),
            "nothing is given up"
        );
    }

    /// Shutting down (issue 297) stops every running session as a stop
    /// does - the answer under way is kept, within the bound - and starts
    /// none afterwards, neither one stored nor a new one.
    #[tokio::test]
    async fn a_shutdown_stops_every_session_keeping_its_turns_and_starts_none_after() {
        let (kernel, alice, session, agent, mut events) = with_a_hanging_answer().await;
        let register = kernel.session_register();
        let stored =
            create(&kernel, &alice, make_session("idle", alice.caller_id.as_user_id().unwrap()))
                .await
                .unwrap()
                .id();
        kernel.stop_session(&alice, stored).await.unwrap();
        let other =
            create(&kernel, &alice, make_session("other", UserId::new())).await.unwrap().id();

        let shutting = Instant::now();
        kernel.shut_down_sessions().await;
        assert!(shutting.elapsed() < SHUTDOWN_BOUND, "the actors ended by themselves");
        assert!(
            register.running(session.id()).is_none() && register.running(other).is_none(),
            "every session stopped"
        );
        assert_eq!(
            turns_given_up(&mut events, agent),
            Vec::<GivenUpReason>::new(),
            "nothing is given up"
        );

        let refused = |result: Result<Arc<SessionLoop>>| {
            matches!(
                result.err().and_then(|e| e.downcast::<SessionError>().ok()),
                Some(SessionError::ShuttingDown)
            )
        };
        assert!(refused(kernel.open_session(&alice, stored).await), "a stored one is not started");
        assert!(refused(kernel.open_session(&alice, session.id()).await), "nor one that ran");
        assert!(
            refused(create(&kernel, &alice, make_session("new", UserId::new())).await),
            "nor a new one"
        );
    }

    /// After a restart (issue 388) the kernel starts again the sessions in which an agent's stored
    /// state has work under way, each once however many agents have, and no other: not one whose
    /// agents wait for a person or idle, not one deleted, nor what a channel that is gone leaves in
    /// the index. Once shut down, none.
    #[tokio::test]
    async fn a_restart_starts_again_the_sessions_with_work_under_way_and_no_other() {
        use caelumora_domain::course::testing::in_tools;
        use caelumora_domain::course::Course;
        use caelumora_domain::tool::testing::make_tool_call;
        use caelumora_domain::tool::ToolCallState;
        let kernel = test_kernel();
        let register = kernel.session_register();
        let ctx = SecurityContext::default();
        let sessions = ["interrupted", "waiting", "idle", "deleted"]
            .map(|name| make_session(name, UserId::new()));
        for session in &sessions {
            persist(&kernel, &ctx, session.clone(), &mut [main_channel(session)]).await;
        }
        let [interrupted, waiting, idle, deleted] =
            sessions.map(|session| (session.id, session.channels[0]));
        let in_turn = |course| {
            let mut state = AgentChannelState::default();
            let turn = TurnState { course, ..TurnState::default() };
            state.threads.entry(ThreadId::default()).or_default().turn = Some(turn);
            state
        };
        let planning = Course::default;
        let call = || ToolCallState::pending(make_tool_call("ask"), Approval::default(), None);
        let waiting_for_a_person = || in_tools(vec![call()]);
        let executing_tools = || in_tools(vec![ToolCallState::approved(make_tool_call("run"))]);
        let states = kernel.state_store();
        for agent in [AgentId::new(), AgentId::new()] {
            states.put((agent, interrupted.1), &mut in_turn(planning())).await.unwrap();
        }
        states
            .put((AgentId::new(), waiting.1), &mut in_turn(waiting_for_a_person()))
            .await
            .unwrap();
        states.put((AgentId::new(), idle.1), &mut AgentChannelState::default()).await.unwrap();
        states.put((AgentId::new(), deleted.1), &mut in_turn(executing_tools())).await.unwrap();
        states.put((AgentId::new(), ChannelId::new()), &mut in_turn(planning())).await.unwrap();
        assert!(
            kernel.delete_session(&ctx, deleted.0).await.unwrap(),
            "deleted while it does not run, its state kept"
        );

        assert_eq!(
            kernel.resume_interrupted_sessions().await,
            1,
            "one session, though two of its agents had work under way"
        );
        assert!(
            register.running(interrupted.0).is_some(),
            "the session with work under way runs again"
        );
        for (id, _) in [waiting, idle, deleted] {
            assert!(register.running(id).is_none(), "no other");
        }

        kernel.shut_down_sessions().await;
        assert_eq!(kernel.resume_interrupted_sessions().await, 0, "none once shut down");
    }

    /// Issue 659: a procedure on a session there is none of asks no hold against the other
    /// processes for it - the id another process holds would refuse it -, and answers as for what
    /// is not there.
    #[tokio::test]
    async fn a_procedure_on_no_session_holds_nothing() {
        let (kernel, locks) = shared_kernel();
        let ctx = SecurityContext::default();
        let id = SessionId::new();
        locks.elsewhere.lock().unwrap().insert(id);
        let not_found = |result: Result<()>| {
            let error = result.expect_err("refused");
            matches!(error.downcast_ref(), Some(SessionError::NotFound(it)) if *it == id)
        };

        assert!(not_found(kernel.open_session(&ctx, id).await.map(drop)), "not opened");
        assert!(not_found(kernel.stop_session(&ctx, id).await.map(drop)), "nor stopped");
        assert!(not_found(kernel.move_session(&ctx, id, None).await), "nor moved");
        assert!(!kernel.delete_session(&ctx, id).await.unwrap(), "nor deleted");
        assert!(not_found(kernel.restore_session(&ctx, id).await.map(drop)), "nor restored");
        assert!(!kernel.purge_session(&ctx, id).await.unwrap(), "nor purged");
        let joined = kernel.join_session(&ctx, id, ActorId::User(UserId::new()), None).await;
        assert!(not_found(joined), "nor joined");
        assert!(!locks.tried.lock().unwrap().contains(&id), "never held");
    }

    /// Issue 659: a session with work under way that another process holds is not started again
    /// here, and the others are - its refusal ends nothing but its own start.
    #[tokio::test]
    async fn a_restart_passes_over_a_session_another_process_holds() {
        let (kernel, locks) = shared_kernel();
        let ctx = SecurityContext::default();
        let sessions: Vec<_> = (0..5).map(|_| make_session("interrupted", UserId::new())).collect();
        for session in &sessions {
            persist(&kernel, &ctx, session.clone(), &mut [main_channel(session)]).await;
            let mut state = AgentChannelState::default();
            state.threads.entry(ThreadId::default()).or_default().turn = Some(TurnState::default());
            let key = (AgentId::new(), session.channels[0]);
            kernel.state_store().put(key, &mut state).await.unwrap();
        }
        let held = sessions[0].id;
        locks.elsewhere.lock().unwrap().insert(held);

        assert_eq!(kernel.resume_interrupted_sessions().await, 4, "all but the one held elsewhere");
        let register = kernel.session_register();
        assert!(register.running(held).is_none(), "left to the other process");
    }

    /// A session deleted (issue 377) has its actors leave, as a deleted
    /// channel does: the answer under way is given up, and the channel told
    /// before the session's task ends.
    #[tokio::test]
    async fn deleting_a_session_has_its_agents_leave_and_give_their_turns_up() {
        let (kernel, alice, session, agent, mut events) = with_a_hanging_answer().await;

        assert!(kernel.delete_session(&alice, session.id()).await.unwrap());
        assert_eq!(turns_given_up(&mut events, agent), [GivenUpReason::Left]);
    }

    /// Issue 593: a session whose storing fails part of the way - its second channel refused by the
    /// store for a name the session has already, once the session, its own project and its first
    /// channel are stored - leaves nothing behind: what was stored is taken back, the last first,
    /// in the system's name, and announced deleted as it was announced made.
    #[tokio::test]
    async fn a_session_whose_storing_fails_part_of_the_way_leaves_nothing_behind() {
        let kernel = owned_kernel(Default::default());
        let mut events = kernel.event_bus().subscribe_all();
        let alice = make_user("alice");
        let ctx = SecurityContext::new(ActorId::User(alice.id));
        let session = make_session("twice", alice.id);
        let first = main_channel(&session);
        let second = Channel { id: ChannelId::new(), ..first.clone() };
        let channels = vec![first.clone(), second];

        let refused =
            kernel.create_session(&ctx, session.clone(), channels).await.expect_err("named twice");
        assert!(
            matches!(refused.downcast_ref(), Some(StoreError::NameTaken { .. })),
            "refused by the store: {refused}"
        );
        let system = SecurityContext::system();
        let stores = kernel.entity_stores();
        assert!(stores.sessions.get_deleted(&system, session.id).await.is_err(), "no session");
        assert!(stores.channels.get_deleted(&system, first.id).await.is_err(), "no channel");
        // Taken back through its dependent parts, its own project with its members' group and the
        // groups of its participants: neither left live nor deleted.
        let in_its_scope =
            Query::filtered(Filter::lying_within(&Scope::SessionScope { session_id: session.id }));
        let owns = stores.projects.list(&system, &in_its_scope).await.unwrap().items;
        let deleted_owns = stores.projects.list_deleted(&system, &in_its_scope).await.unwrap();
        assert!(owns.is_empty() && deleted_owns.items.is_empty(), "no project of its own");
        let groups = stores.groups.list(&system, &Query::all()).await.unwrap().items;
        let deleted_groups = stores.groups.list_deleted(&system, &Query::all()).await.unwrap();
        assert!(groups.is_empty() && deleted_groups.items.is_empty(), "no group: {groups:?}");
        let changes = |announced: &[GlobalEvent]| -> Vec<(&'static str, EntityChange)> {
            let of =
                |event: &GlobalEvent| match (event.about::<Session>(), event.about::<Channel>()) {
                    (Some((_, change)), _) => Some(("session", change.clone())),
                    (_, Some((_, change))) => Some(("channel", change.clone())),
                    _ => None,
                };
            announced.iter().filter_map(of).collect()
        };
        assert_eq!(
            changes(&events.drain().await),
            [
                ("session", EntityChange::Created),
                ("channel", EntityChange::Created),
                ("channel", EntityChange::Deleted),
                ("session", EntityChange::Deleted),
            ],
            "made, then taken back the last first"
        );
    }
}
