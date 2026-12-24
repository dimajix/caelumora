//! Attaching a workspace to a session and taking it away: the procedures over the sessions, whose
//! document names the workspace, and the workspaces, which are shared with the session's
//! participants.

use crate::kernel::Kernel;
use crate::session::procedure::in_session::found;
use crate::session::procedure::{lock_if_there, refused};
use crate::session::SessionError;
use anyhow::Error;
use async_trait::async_trait;
use caelumora_api::workspace::WorkspaceError;
use caelumora_domain::group::GroupId;
use caelumora_domain::lock::Key;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{Grant, Subject};
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, Stored};
use caelumora_domain::workspace::{Workspace, WorkspaceId};
use caelumora_entity::compensation::CompensationLog;
use caelumora_locks::{Conflict, Locks, Procedure, ProcedureError};
use caelumora_security::{ActionType, Enforcement, SecurityContext};
use tracing::info;

/// Attaches a workspace to a session, running or not, sharing it with the session's participants as
/// far as asked: by the controller of the session's document, so that one that does not run is not
/// started.
///
/// It holds the session exclusively, so that it is not deleted meanwhile, with the group of its
/// participants, which the workspace is shared with, nor attached to otherwise.
pub struct AttachWorkspace {
    context: SecurityContext,
    id: SessionId,
    workspace: WorkspaceId,
    share: Option<Grant>,
}

impl AttachWorkspace {
    /// Attaches `workspace` to session `id` on behalf of `context`, shared as `share` says.
    pub fn new(
        context: &SecurityContext,
        id: SessionId,
        workspace: WorkspaceId,
        share: Option<Grant>,
    ) -> Self {
        Self { context: context.clone(), id, workspace, share }
    }
}

#[async_trait]
impl Procedure for AttachWorkspace {
    /// Whether there is the session.
    type Plan = bool;
    type Output = ();
    type Error = SessionError;
    type Context = Kernel;

    /// Not one there is none of.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        lock_if_there(kernel, locks, self.id).await
    }

    /// # Errors
    /// `SessionError::NotFound` if there is no such session or `context` may not read it; as
    /// `attach`.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        let Self { context, id, workspace, share } = self;
        attach(log, kernel, there, &context, id, locks, Some(workspace), share).await
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> Result<(), SessionError> {
        Err(refused(kernel, &self.context, self.id, refusal).await)
    }
}

/// Takes the workspace attached to a session away, running or not, as `AttachWorkspace` attaches
/// one; its access list stays as it is, the workspace's, and its owner's to change.
pub struct DetachWorkspace {
    context: SecurityContext,
    id: SessionId,
}

impl DetachWorkspace {
    /// Takes the workspace attached to session `id` away on behalf of `context`.
    pub fn new(context: &SecurityContext, id: SessionId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for DetachWorkspace {
    /// Whether there is the session.
    type Plan = bool;
    type Output = ();
    type Error = SessionError;
    type Context = Kernel;

    /// Not one there is none of.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        lock_if_there(kernel, locks, self.id).await
    }

    /// # Errors
    /// `SessionError::NotFound` if there is no such session or `context` may not read it; as
    /// `attach`.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        attach(log, kernel, there, &self.context, self.id, locks, None, None).await
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> Result<(), SessionError> {
        Err(refused(kernel, &self.context, self.id, refusal).await)
    }
}

/// Attaches `workspace` to session `id` on behalf of `context`, or with `None` takes the one
/// attached away.
///
/// It is for a procedure that holds the session exclusively, as `locks` prove to its steps; `there`
/// says whether there was one as it was locked. The session is found as `context` may read it,
/// running or not. In this order:
///
/// 1. whether `context` may change the session is asked (`UpdateSession`), and to attach one,
///    whether the workspace is theirs to share and lies where this session may use it
///    (`require_attachable`); taking it away shares nothing and asks no more;
/// 2. the session holds it (`SessionAt::set_workspace`): stored, and where it runs here, held by
///    its loop. If a later step fails, `log` takes both back in the system's name;
/// 3. it is shared with the group of the session's participants as far as `share` says, which adds
///    an entry to the workspace's access list.
///
/// The session's channels use it as their classifications and switches let them, from their next
/// use, and as its access list lets each participant.
///
/// # Errors
/// - `SessionError::NotFound` if there is no such session or `context` may not read it;
/// - `SessionError::Store(StoreError::PermissionDenied)` if they may not change the session;
/// - as `require_attachable`;
/// - whatever sharing, storing or holding it reports.
#[expect(
    clippy::too_many_arguments,
    reason = "a part of a procedure: its log and its locks beside what it acts on"
)]
async fn attach(
    log: &mut CompensationLog,
    kernel: &Kernel,
    there: bool,
    context: &SecurityContext,
    id: SessionId,
    locks: &Locks<'_>,
    workspace: Option<WorkspaceId>,
    share: Option<Grant>,
) -> Result<(), SessionError> {
    if !there {
        return Err(SessionError::NotFound(id));
    }
    let reached = found(kernel, context, id).await?;
    let document = reached.controller().load();
    let changing = ActionType::update(Session::KIND, &document.security_attributes);
    kernel.access_policy().require(context, changing, StoreError::PermissionDenied).await?;
    if let Some(workspace) = workspace {
        require_attachable(kernel, context, workspace, id).await?;
    }
    let locked = locks.locked(Key::Session(id))?;
    let attaching = reached.set_workspace(&locked, context, workspace).await?;
    log.keep("attaching a workspace to a session", attaching);
    if let (Some(workspace), Some(grant)) = (workspace, share) {
        let controller = kernel.workspace_manager().controller(context, workspace).await?;
        let participants = Subject::Group(GroupId::of_session(id));
        controller.share(context, participants, grant).await.map_err(Error::from)?;
    }
    info!(
        session = %id,
        workspace = ?workspace,
        by = %context.caller_id,
        "Session's workspace changed"
    );
    Ok(())
}

/// Requires that `context` may attach the workspace `id` to the session `session_id`, as the
/// session is made or later.
///
/// The workspace is reached as the views reach it, by the store: its access list lets them read it
/// (`GetWorkspace`) and they are cleared for its classification. It is theirs to attach
/// (`UpdateWorkspace`), and lies where the session may use it, not in another session's scope.
/// Whether they may change the session is the caller's to ask, as one they are making is not there
/// yet.
///
/// # Errors
/// - `SessionError::Failed` with `WorkspaceError::NotFound` if there is none they may read or are
///   cleared for, so that nothing can be probed, with `WorkspaceError::Store(PermissionDenied)` if
///   they may not change it, or with whatever else the store reports;
/// - `SessionError::WorkspaceOutOfScope`.
pub(super) async fn require_attachable(
    kernel: &Kernel,
    context: &SecurityContext,
    id: WorkspaceId,
    session_id: SessionId,
) -> Result<(), SessionError> {
    let reached = async {
        let workspace = kernel.entity_stores().workspaces.get(context, id).await?;
        let changing = ActionType::update(Workspace::KIND, &workspace.security_attributes);
        kernel.access_policy().require(context, changing, StoreError::PermissionDenied).await?;
        Ok::<_, WorkspaceError>(workspace)
    };
    let workspace = reached.await.map_err(Error::from)?;
    if !workspace.name.scope.admits(&Scope::SessionScope { session_id }) {
        return Err(SessionError::WorkspaceOutOfScope(id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{AttachWorkspace, DetachWorkspace};
    use crate::session::procedure::in_session::SessionAt;
    use crate::session::testing::*;
    use crate::session::SessionError;
    use crate::testing::World;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::config::{AppConfig, BackendConfig, WorkspacesConfig};
    use caelumora_domain::group::GroupId;
    use caelumora_domain::lock::Key;
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::{Grant, Subject};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::Stored;
    use caelumora_domain::user::UserId;
    use caelumora_domain::workspace::Workspace;
    use caelumora_locks::testing::TestLocks;
    use caelumora_locks::Uncovered;
    use caelumora_security::SecurityContext;
    use caelumora_workspaces::WorkspaceSpec;
    use serde_json::json;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    /// A workspace is attached to a session that does not run, shared with its participants, and
    /// taken away again, without the session being started, its document changed by its controller;
    /// attached to one that runs, its loop holds it.
    #[tokio::test]
    async fn a_workspace_is_attached_to_a_session_that_does_not_run_without_starting_it() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let hers = Scope::UserScope { user_id: world.alice };
        let workspaces = world.kernel.workspace_manager();
        let spec = WorkspaceSpec::new("docs", hers, "main");
        let docs = workspaces.create(&alice, spec).await.unwrap().id;
        let session = world.session_of(&[world.bob], &[], &[]).await;
        let id = session.id();
        drop(session);
        assert!(world.kernel.stop_session(&alice, id).await.unwrap());
        let procedures = world.kernel.procedures();
        let not_started = || world.kernel.session_register().running(id).is_none();
        let stores = world.kernel.entity_stores();
        let attached = async || stores.sessions.get(&alice, id).await.unwrap().workspace;

        let attaching = AttachWorkspace::new(&alice, id, docs, Some(Grant::Read));
        procedures.run(attaching).await.expect("attached");
        assert!(not_started(), "not started to attach it");
        assert_eq!(attached().await, Some(docs), "stored");
        let acl = stores.workspaces.get(&alice, docs).await.unwrap().security_attributes.acl;
        let participants = Subject::Group(GroupId::of_session(id));
        let shared = acl.iter().any(|entry| entry.subject == participants);
        assert!(shared, "shared with its participants: {acl:?}");
        procedures.run(DetachWorkspace::new(&alice, id)).await.expect("taken away");
        assert!(not_started(), "nor to take it away");
        assert_eq!(attached().await, None, "stored");

        let session = world.kernel.open_session(&alice, id).await.unwrap();
        assert!(session.workspace().is_err(), "none held");
        let attaching = AttachWorkspace::new(&alice, id, docs, None);
        procedures.run(attaching).await.expect("attached");
        let held = session.workspace().expect("held by the running session");
        assert_eq!(held.id(), docs);
        procedures.run(DetachWorkspace::new(&alice, id)).await.expect("taken away");
        assert!(session.workspace().is_err(), "held no more");
        world.kernel.stop_session(&alice, id).await.unwrap();
    }

    /// A workspace whose sharing cannot be stored is not left attached, unshared: the attaching is
    /// taken back, the session's document as it was and what its running loop holds, whether the
    /// session runs or not.
    #[tokio::test]
    async fn a_workspace_that_cannot_be_shared_is_not_left_attached() {
        let files = tempfile::tempdir().unwrap();
        let main = BackendConfig::new("local", json!({ "root": files.path() }));
        let workspaces = WorkspacesConfig { storage: [("main".to_string(), main)].into() };
        let config = AppConfig { workspaces, ..Default::default() };
        let (kernel, passing) = failing_kernel_configured(Workspace::KIND, config);
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let session = create(&kernel, &ctx, make_session("hers", owner)).await.unwrap();
        let id = session.id();
        let spec = WorkspaceSpec::new("docs", Scope::UserScope { user_id: owner }, "main");
        let docs = kernel.workspace_manager().create(&ctx, spec).await.unwrap().id;
        let attached = async || kernel.entity_stores().sessions.get(&ctx, id).await.unwrap();
        passing.store(0, Ordering::SeqCst);

        let attaching = AttachWorkspace::new(&ctx, id, docs, Some(Grant::Read));
        kernel.procedures().run(attaching).await.expect_err("its sharing fails");
        assert_eq!(attached().await.workspace, None, "taken back");
        assert!(session.workspace().is_err(), "and not held by the running session");
        kernel.stop_session(&ctx, id).await.unwrap();
        passing.store(0, Ordering::SeqCst);
        let attaching = AttachWorkspace::new(&ctx, id, docs, Some(Grant::Read));
        kernel.procedures().run(attaching).await.expect_err("its sharing fails");
        assert_eq!(attached().await.workspace, None, "taken back, the session not running");
    }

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
