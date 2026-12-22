//! The procedures of a project's lifecycle (issue 593): deleting, restoring and purging a shared
//! one, with the sessions that lie in it and what lies in its scope, by the lifecycle the
//! `ProjectManager` holds, and lifting a session's own into a shared one.
//!
//! Each locks the project exclusively, and then each session that lies in it - those that run and
//! are stored for a deletion, those deleted for a restoring or a purge -, read once the project is
//! locked: putting a session into a project locks the project shared (`procedure::project::Move`),
//! so that none comes in meanwhile. Lifting a session's own locks the session whose own it is
//! instead, wherever that session lies, since moving it locks no project it leaves.

use super::controller::lift;
use super::manager::lifecycle;
use super::{ProjectError, ProjectResult};
use crate::error::is_forbidden;
use crate::kernel::Kernel;
use crate::session::procedure::holder::{self, Cascaded, Within};
use crate::session::procedure::{
    self, delete as delete_session, purge as purge_session, restore as restore_session,
};
use crate::session::SessionError;
use async_trait::async_trait;
use caelumora_domain::lock::Key;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holding, Scope};
use caelumora_domain::session::{Session, SessionField, SessionId};
use caelumora_domain::store::{EntityKind, StoreResultExt, Stored};
use caelumora_entity::compensation::{all_or_nothing, CompensationLog};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_locks::{Conflict, Locks, Procedure, ProcedureError};
use caelumora_security::SecurityContext;
use caelumora_store::Deleted;
use std::sync::Arc;
use tracing::{info, warn};

/// Deletes the shared project `id` on behalf of `context` (`DeleteProject`).
///
/// In this order, all of it with the project's mark, by `context`'s caller:
///
/// 1. it is marked, with the group of its members, its dependent part, in the kernel's name;
/// 2. the sessions that lie in it are deleted, each whole or not at all, in `context`'s name, with
///    what lies in its scope;
/// 3. what lies in its scope is deleted (`ScopedEntities`), as far as `context` may delete it.
///
/// If a session or something of its scope is left that `context` may not delete, the project is
/// kept, its mark taken away again with its group, and what they could delete stays deleted.
/// Answers `false` if there was none the caller could see.
pub struct Delete {
    context: SecurityContext,
    id: ProjectId,
}

impl Delete {
    /// Deletes project `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: ProjectId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Delete {
    type Plan = ProjectResult<()>;
    type Output = bool;
    type Error = ProjectError;
    type Context = Kernel;

    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        locks.exclusive(Key::Project(self.id))?;
        // By the project's id alone, as `Holding<Project> for Session` finds them: not read yet.
        let sessions = sessions_in(kernel, Filter::in_project(self.id)).await;
        let ids = sessions.map(|sessions| sessions.iter().map(|session| session.id).collect());
        lock_sessions(locks, ids)
    }

    /// # Errors
    /// `InvalidScope` for a session's own, which goes with the session; `ScopeNotEmpty` with how
    /// many sessions and what else are left; `RunsElsewhere` for a session another process runs,
    /// which keeps the project as it is; `Session` if deleting a session failed otherwise; what
    /// reading its sessions reported; or whatever the store reports, `PermissionDenied` included.
    async fn carry_out(
        self,
        read: ProjectResult<()>,
        kernel: &Kernel,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> ProjectResult<bool> {
        read?;
        let Self { context, id } = self;
        let projects = lifecycle(kernel.project_manager());
        let Some(project) = projects.store().get(&context, id).await.optional()? else {
            return Ok(false);
        };
        if project.is_own() {
            return Err(ProjectError::InvalidScope);
        }
        // One mark for all that goes with it (issue 469); marked before its scope is gone through,
        // so that nothing is put into it afterwards (`ScopeHolders`, issue 458).
        let removal = Removal::now(context.caller_id);
        if !holder::delete(log, kernel, &context, &project, &removal).await? {
            return Ok(false);
        }
        info!(project = %id, by = %context.caller_id, "Project deleted");
        Ok(true)
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> ProjectResult<bool> {
        match refused(kernel, &self.context, self.id, Seen::Live, refusal).await {
            ProjectError::NotFound(_) => Ok(false),
            refusal => Err(refusal),
        }
    }
}

/// Restores the deleted shared project `id` on behalf of `context` (`Restore`, asked ahead by its
/// lifecycle and by the store again).
///
/// In this order:
///
/// 1. its mark is taken away with the group of its members, its dependent part, restored first in
///    the kernel's name so that they hear it restored, and announced; both or neither, so that it
///    can be tried again;
/// 2. what carries its mark comes back, the sessions deleted with it and what lay in its scope, as
///    far as `context` may restore them.
///
/// What they may not restore stays deleted, and the project comes back all the same.
pub struct Restore {
    context: SecurityContext,
    id: ProjectId,
}

impl Restore {
    /// Restores project `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: ProjectId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Restore {
    type Plan = ProjectResult<()>;
    type Output = Project;
    type Error = ProjectError;
    type Context = Kernel;

    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        locks.exclusive(Key::Project(self.id))?;
        lock_deleted_sessions(kernel, locks, self.id).await
    }

    /// # Errors
    /// `NotFound` if it is not deleted or not the caller's to see, or its purge is begun (issue
    /// 496), `InvalidScope` for a session's own, `PermissionDenied` if they may not restore it;
    /// what reading its sessions reported; or whatever else the store reports - `NameTaken` among
    /// it.
    async fn carry_out(
        self,
        read: ProjectResult<()>,
        kernel: &Kernel,
        _: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> ProjectResult<Project> {
        read?;
        let Self { context, id } = self;
        let projects = lifecycle(kernel.project_manager());
        // What went with it carries its mark (issue 469); one whose purge is begun refused before
        // anything else is asked or restored.
        let deleted = projects.deleted(&context, id).await?;
        if deleted.entity.is_own() {
            return Err(ProjectError::InvalidScope);
        }
        let removal = deleted.removal.clone();
        // With the group of its members, restored first, so that they hear it restored - asked
        // ahead whether `context` may restore it -: both or neither, so that a restoring tried
        // again finds what went with it. The last step that can fail: what comes after it stays
        // deleted if it cannot come back, and is logged.
        let project = holder::restore(log, kernel, &context, deleted).await?;
        holder::restore_lying_in(kernel, &context, &project, &removal).await;
        info!(project = %id, by = %context.caller_id, "Project restored");
        Ok(project)
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> ProjectResult<Project> {
        Err(refused(kernel, &self.context, self.id, Seen::Deleted, refusal).await)
    }
}

/// Removes the deleted shared project `id` for good on behalf of `context`, with the sessions
/// deleted that lie in it, in the order of every purge (`Lifecycle::purge_with`).
///
/// 1. its purge begun (`Purge`, asked before anything is removed);
/// 2. in the kernel's name, its dependents, the sessions deleted that lie in it and what lies in
///    its scope (`holder::purge`);
/// 3. the group of its members, its dependent part, and the project.
///
/// A step that fails leaves it deleted, its purge begun, so that the next purge removes what is
/// left. Announces nothing, as no purge does. Answers `false` if there was nothing deleted the
/// caller could see.
pub struct Purge {
    context: SecurityContext,
    id: ProjectId,
}

impl Purge {
    /// Purges project `id` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: ProjectId) -> Self {
        Self { context: context.clone(), id }
    }
}

#[async_trait]
impl Procedure for Purge {
    type Plan = ProjectResult<()>;
    type Output = bool;
    type Error = ProjectError;
    type Context = Kernel;

    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        locks.exclusive(Key::Project(self.id))?;
        lock_deleted_sessions(kernel, locks, self.id).await
    }

    /// # Errors
    /// `InvalidScope` for a session's own, `PermissionDenied`, `Session` if purging a session
    /// failed; what reading its sessions reported; or whatever the store reports.
    async fn carry_out(
        self,
        read: ProjectResult<()>,
        kernel: &Kernel,
        _: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> ProjectResult<bool> {
        read?;
        let Self { context, id } = self;
        let projects = lifecycle(kernel.project_manager());
        let Some(Deleted { entity: deleted, .. }) =
            projects.store().get_deleted(&context, id).await.optional()?
        else {
            return Ok(false);
        };
        if deleted.is_own() {
            return Err(ProjectError::InvalidScope);
        }
        let purged = holder::purge::<Project>(kernel, &context, id).await?;
        if purged {
            info!(project = %id, by = %context.caller_id, "Project purged");
        }
        Ok(purged)
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> ProjectResult<bool> {
        match refused(kernel, &self.context, self.id, Seen::Deleted, refusal).await {
            ProjectError::NotFound(_) => Ok(false),
            refusal => Err(refusal),
        }
    }
}

/// Lifts the own project `id` of a session into `scope`, its owner's or the global one, under
/// `name`, on behalf of `context`: a shared project then, with all that lies in it, the session
/// included, which no longer takes it along (`controller::lift`).
///
/// It locks the project exclusively, against the procedures of its session, which lock the project
/// the session lies in shared. It locks the session whose own it is exclusively too, as moving it
/// does, which locks only the project it goes to, and holds that session against the other
/// processes that share the stores, as deleting it does: neither meets it half lifted, nor takes
/// it along once it is shared.
pub struct Lift {
    context: SecurityContext,
    id: ProjectId,
    name: String,
    scope: Scope,
}

impl Lift {
    /// Lifts project `id` into `scope` under `name` on behalf of `context`.
    pub fn new(context: &SecurityContext, id: ProjectId, name: &str, scope: Scope) -> Self {
        Self { context: context.clone(), id, name: name.to_string(), scope }
    }
}

#[async_trait]
impl Procedure for Lift {
    /// What reading it failed at.
    type Plan = ProjectResult<()>;
    type Output = ();
    type Error = ProjectError;
    type Context = Kernel;

    async fn enumerate(
        &self,
        kernel: &Kernel,
        locks: &mut Locks<'_>,
    ) -> Result<Self::Plan, Conflict> {
        locks.exclusive(Key::Project(self.id))?;
        // Read in the kernel's name, once it is locked: whether the caller reaches it is asked as
        // it is lifted (`controller::lift`).
        let store = lifecycle(kernel.project_manager()).store();
        let project = match store.get(&SecurityContext::system(), self.id).await {
            Ok(project) => project,
            Err(error) => return Ok(Err(ProjectError::from(error))),
        };
        // The session whose own it is, if it is one, held against the other processes with it.
        if let Scope::SessionScope { session_id } = project.name.scope {
            locks.exclusive(Key::Session(session_id))?;
        }
        Ok(Ok(()))
    }

    /// # Errors
    /// `NotFound` if there is no such project or the caller does not reach it; `RunsElsewhere` if
    /// another process holds its session; otherwise as `controller::lift` - `InvalidScope`,
    /// `PermissionDenied`, `Validation`, `NameTaken`.
    async fn carry_out(
        self,
        read: ProjectResult<()>,
        kernel: &Kernel,
        locks: &Locks<'_>,
        _: &mut CompensationLog,
    ) -> ProjectResult<()> {
        let Self { context, id, name, scope } = self;
        read?;
        let locked = locks.locked(Key::Project(id))?;
        let project = kernel.project_manager().controller(&context, id).await?;
        lift(&project, &locked, &context, &name, scope).await
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> ProjectResult<()> {
        Err(refused(kernel, &self.context, self.id, Seen::Live, refusal).await)
    }
}

/// A project is a holder the cascade goes through: what lies in its scope goes with it, and the
/// sessions that lie in it (`SessionsOf`).
impl Cascaded for Project {
    type Error = ProjectError;

    fn lifecycle(kernel: &Kernel) -> &Arc<Lifecycle<Project>> {
        lifecycle(kernel.project_manager())
    }

    fn within() -> Vec<&'static dyn Within<Project>> {
        vec![&SessionsOf]
    }
}

/// The sessions that lie in a project (`Holding<Project> for Session`), each going with it whole or
/// not at all, by its own cascade (`session::procedure`).
struct SessionsOf;

#[async_trait]
impl Within<Project> for SessionsOf {
    fn kind(&self) -> EntityKind {
        Session::KIND
    }

    /// Each session that lies in `project` deleted on behalf of `ctx` as one part
    /// (`session::procedure::delete`, `all_or_nothing`); left - counted - is one not the caller's
    /// to read or delete, or with something in its scope that is not.
    ///
    /// # Errors
    /// `Session` if deleting one failed otherwise; what was deleted before stays deleted.
    async fn delete_within(
        &self,
        kernel: &Kernel,
        ctx: &SecurityContext,
        project: &Project,
        removal: &Removal,
    ) -> ProjectResult<usize> {
        let mut kept = 0;
        for session in sessions_in(kernel, Session::lying_in(project)).await? {
            let deleted = all_or_nothing("deleting a session", async |log| {
                delete_session(log, kernel, ctx, session.id, removal).await
            });
            match deleted.await {
                Ok(true) => {}
                Ok(false) | Err(SessionError::ScopeNotEmpty(_)) => kept += 1,
                Err(e) => {
                    let e = e.untyped();
                    if !is_forbidden(&e) {
                        return Err(ProjectError::Session(e));
                    }
                    kept += 1;
                }
            }
        }
        Ok(kept)
    }

    /// Each session deleted with `project` - that carries `removal` - restored on behalf of `ctx`
    /// as one part (`session::procedure::restore`, `all_or_nothing`); one that cannot be stays
    /// deleted, and is logged.
    async fn restore_within(
        &self,
        kernel: &Kernel,
        ctx: &SecurityContext,
        project: &Project,
        removal: &Removal,
    ) {
        let system = SecurityContext::system();
        let in_it = Query::filtered(Session::lying_in(project));
        let sessions = &kernel.entity_stores().sessions;
        let with_it = match sessions.list_deleted_with(&system, removal.id, &in_it).await {
            Ok(with_it) => with_it.items,
            Err(e) => {
                warn!(
                    project = %project.id,
                    "The sessions deleted with a project stay deleted: {e}"
                );
                return;
            }
        };
        for session in with_it {
            let restored = all_or_nothing("restoring a session", async |log| {
                restore_session(log, kernel, ctx, session.id).await
            });
            if let Err(e) = restored.await {
                info!(
                    project = %project.id,
                    session = %session.id,
                    "A session of a restored project stays deleted: {e}"
                );
            }
        }
    }

    /// Each session deleted that lies in `project` purged, in the kernel's name. What a purge that
    /// failed before removed already, or another purged meanwhile, is passed over.
    ///
    /// # Errors
    /// `Session` if purging one failed.
    async fn purge_within(&self, kernel: &Kernel, project: &Project) -> ProjectResult<()> {
        let system = SecurityContext::system();
        for Deleted { entity: session, .. } in
            deleted_sessions_in(kernel, Session::lying_in(project)).await?
        {
            let purged = purge_session(kernel, &system, session.id).await;
            purged.map_err(|e| ProjectError::Session(e.untyped()))?;
        }
        Ok(())
    }
}

/// How a procedure finds the project it acts on: live, or deleted.
#[derive(Clone, Copy)]
enum Seen {
    Live,
    Deleted,
}

/// What a procedure on project `id`, found as `seen` says, answers `context` when the executor
/// refused it as it enumerated (`Procedure::refused`) with `refusal`.
///
/// That another process holds a session of the project is told with the session named if
/// `context` may read it, live or deleted, and without if they may read the project alone. To
/// anybody else the project is not there (`ProjectError::NotFound`). So a session another process
/// holds is named only to whoever may read it. Any other refusal, a session whose lease cannot be
/// asked among them, is a fault of the procedure and names no session (`ProjectError::Failed`).
async fn refused(
    kernel: &Kernel,
    context: &SecurityContext,
    id: ProjectId,
    seen: Seen,
    refusal: ProcedureError,
) -> ProjectError {
    let session = match &refusal {
        ProcedureError::RunsElsewhere(session) => *session,
        _ => return refusal.into(),
    };
    if procedure::sees(kernel, context, session).await {
        return refusal.into();
    }
    let store = lifecycle(kernel.project_manager()).store();
    let project_seen = match seen {
        Seen::Live => store.get(context, id).await.is_ok(),
        Seen::Deleted => store.get_deleted(context, id).await.is_ok(),
    };
    match project_seen {
        true => ProjectError::RunsElsewhere(None),
        false => ProjectError::NotFound(id),
    }
}

/// The sessions that `lying_in` finds - those of a project -, read in the kernel's name: all of
/// them are found, whatever the caller may read.
async fn sessions_in(
    kernel: &Kernel,
    lying_in: Filter<SessionField>,
) -> ProjectResult<Vec<Session>> {
    let system = SecurityContext::system();
    Ok(kernel.entity_stores().sessions.list(&system, &Query::filtered(lying_in)).await?.items)
}

/// The deleted sessions that `lying_in` finds - those of a project -, read in the kernel's name.
async fn deleted_sessions_in(
    kernel: &Kernel,
    lying_in: Filter<SessionField>,
) -> ProjectResult<Vec<Deleted<Session>>> {
    let system = SecurityContext::system();
    let lying_in = Query::filtered(lying_in);
    Ok(kernel.entity_stores().sessions.list_deleted(&system, &lying_in).await?.items)
}

/// Locks the deleted sessions that lie in project `id` exclusively; what reading them failed at is
/// the plan.
async fn lock_deleted_sessions(
    kernel: &Kernel,
    locks: &mut Locks<'_>,
    id: ProjectId,
) -> Result<ProjectResult<()>, Conflict> {
    // By the project's id alone, as `Holding<Project> for Session` finds them: not read yet.
    let deleted = deleted_sessions_in(kernel, Filter::in_project(id)).await;
    let ids = deleted.map(|deleted| deleted.iter().map(|session| session.entity.id).collect());
    lock_sessions(locks, ids)
}

/// Locks the sessions `ids` exclusively, if they could be read; what reading them failed at is the
/// plan.
fn lock_sessions(
    locks: &mut Locks<'_>,
    ids: ProjectResult<Vec<SessionId>>,
) -> Result<ProjectResult<()>, Conflict> {
    let ids = match ids {
        Ok(ids) => ids,
        Err(error) => return Ok(Err(error)),
    };
    for id in ids {
        locks.exclusive(Key::Session(id))?;
    }
    Ok(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::{refused, Delete, Lift, Purge, Restore, Seen};
    use crate::lock::testing::{waits_for, Held};
    use crate::project::controller::lift;
    use crate::project::ProjectError;
    use crate::project::ProjectSpec;
    use crate::session::testing::{create, failing_kernel, shared_kernel};
    use crate::testing::World;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::Channel;
    use caelumora_domain::component::testing::make_bundle;
    use caelumora_domain::group::{Group, GroupId};
    use caelumora_domain::lock::Key;
    use caelumora_domain::project::{Project, ProjectId};
    use caelumora_domain::scope::{Holder, Scope};
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::store::{StoreError, Stored};
    use caelumora_domain::user::UserId;
    use caelumora_locks::testing::TestLocks;
    use caelumora_locks::{ProcedureError, Uncovered};
    use caelumora_security::SecurityContext;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    /// Deleting a project holds the sessions in it, restoring and purging it those deleted with
    /// it: none of them is changed by another meanwhile.
    #[tokio::test]
    async fn a_project_holds_the_sessions_in_it() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let id = world.shared_session(&[], &[]).await.id();
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: world.alice });
        let project = world.kernel.project_manager().create(&alice, spec).await.unwrap().id;
        world.kernel.move_session(&alice, id, Some(project)).await.unwrap();

        let held = Held::key(&executor, Key::Session(id), false).await;
        let deleting = Delete::new(&alice, project);
        assert!(waits_for(held, &executor, deleting).await.unwrap(), "deleted once let go");

        let held = Held::key(&executor, Key::Session(id), true).await;
        let restoring = Restore::new(&alice, project);
        waits_for(held, &executor, restoring).await.expect("restored once it is let go");

        executor.run(Delete::new(&alice, project)).await.unwrap();
        let held = Held::key(&executor, Key::Session(id), true).await;
        let purging = Purge::new(&World::system(), project);
        assert!(waits_for(held, &executor, purging).await.unwrap(), "purged once let go");
    }

    /// A deleted project's controller is handed out to nobody as soon as it is deleted, though it
    /// is held; restored, it is handed out again, the same one.
    #[tokio::test]
    async fn a_deleted_projects_controller_is_handed_out_to_nobody_at_once() {
        let world = World::new().await;
        let (projects, executor) = (world.kernel.project_manager(), world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: world.alice });
        let project = projects.create(&alice, spec).await.unwrap().id;
        let held = projects.controller(&alice, project).await.unwrap();

        assert!(executor.run(Delete::new(&alice, project)).await.unwrap(), "deleted");
        let refused = projects.controller(&alice, project).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though {held:?} is held");

        executor.run(Restore::new(&alice, project)).await.unwrap();
        let again = projects.controller(&alice, project).await.unwrap();
        assert!(Arc::ptr_eq(&again, &held), "the one that lives");
    }

    /// Lifting a session's own project holds the project and the session: neither the procedures
    /// of the session, which hold the project it lies in, nor moving it meet it half lifted.
    #[tokio::test]
    async fn lifting_a_project_holds_it_and_its_session() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let session = world.shared_session(&[], &[]).await;
        let own = session.session().project;
        let mine = Scope::UserScope { user_id: world.alice };

        let held = Held::key(&executor, Key::Project(own), false).await;
        let lifting = Lift::new(&alice, own, "results", mine.clone());
        waits_for(held, &executor, lifting).await.expect("lifted once the project is let go");

        world.kernel.move_session(&alice, session.id(), None).await.unwrap();
        let anew = session.session().project;
        let held = Held::key(&executor, Key::Session(session.id()), false).await;
        let lifting = Lift::new(&alice, anew, "more results", mine);
        waits_for(held, &executor, lifting).await.expect("lifted once the session is let go");
    }

    /// Issue 554: a session's own project whose session another process that shares the stores
    /// holds is not lifted - that process may be deleting the session with it -, and is once the
    /// session is let go.
    #[tokio::test]
    async fn a_project_whose_session_another_process_holds_is_not_lifted() {
        let (kernel, locks) = shared_kernel();
        let executor = Arc::clone(kernel.procedures());
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let session = create(&kernel, &ctx, make_session("held", owner)).await.unwrap();
        let (id, own) = (session.id(), session.session().project);
        assert!(kernel.stop_session(&ctx, id).await.unwrap());
        let mine = Scope::UserScope { user_id: owner };

        locks.elsewhere.lock().unwrap().insert(id);
        let refused = executor.run(Lift::new(&ctx, own, "results", mine.clone())).await;
        assert!(
            matches!(
                &refused,
                Err(ProjectError::RunsElsewhere(Some(it))) if *it == id
            ),
            "left to the other: {refused:?}"
        );
        locks.elsewhere.lock().unwrap().remove(&id);
        executor.run(Lift::new(&ctx, own, "results", mine)).await.expect("lifted once let go");
    }

    /// A session of the project whose lease cannot be asked is a fault of the procedure, told as
    /// such to whoever may read the project, not as a session another process runs.
    #[tokio::test]
    async fn a_session_that_cannot_be_leased_is_a_fault_not_one_run_elsewhere() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.shared_session(&[], &[]).await;
        let own = session.session().project;
        let backend = StoreError::Backend("a lock".into());
        let unleased = ProcedureError::Unleased(session.id(), backend);

        let answered = refused(&world.kernel, &alice, own, Seen::Live, unleased).await;

        assert!(matches!(answered, ProjectError::Failed(_)), "a fault: {answered:?}");
    }

    /// A session of the project another process holds is named to who may read it, told as one of
    /// the project to who may read the project alone, and not told to anybody else, for whom the
    /// project is not there.
    #[tokio::test]
    async fn a_session_held_elsewhere_is_told_as_far_as_the_caller_may_read() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let projects = world.kernel.project_manager();
        let theirs = Scope::UserScope { user_id: world.alice };
        let project = projects.create(&alice, ProjectSpec::new("report", theirs)).await.unwrap();
        let controller = projects.controller(&alice, project.id).await.unwrap();
        controller.set_members(&alice, vec![world.bob]).await.unwrap();
        let session = create(&world.kernel, &alice, make_session("hers", world.alice)).await;
        let id = session.unwrap().id();
        world.kernel.move_session(&alice, id, Some(project.id)).await.unwrap();
        let kernel = &world.kernel;
        let answer = |who: UserId| {
            let refusal = ProcedureError::RunsElsewhere(id);
            let context = World::as_user(who);
            async move { refused(kernel, &context, project.id, Seen::Live, refusal).await }
        };

        let named = answer(world.alice).await;
        assert!(matches!(named, ProjectError::RunsElsewhere(Some(it)) if it == id), "{named:?}");
        let member = answer(world.bob).await;
        assert!(matches!(member, ProjectError::RunsElsewhere(None)), "unnamed: {member:?}");
        let stranger = answer(world.carol).await;
        assert!(matches!(stranger, ProjectError::NotFound(it) if it == project.id), "{stranger:?}");
    }

    /// Issue 469: a project whose members' group cannot come back stays deleted, marked as it was,
    /// and tried again, comes back with its sessions and what lay in its scope.
    #[tokio::test]
    async fn a_project_whose_restoring_failed_comes_back_whole_when_tried_again() {
        let (kernel, passing) = failing_kernel(Group::KIND);
        let stores = kernel.entity_stores().clone();
        let projects = Arc::clone(kernel.project_manager());
        let executor = Arc::clone(kernel.procedures());
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let system = SecurityContext::system();
        let session = create(&kernel, &ctx, make_session("in it", owner)).await.unwrap();
        let project = projects
            .create(&ctx, ProjectSpec::new("report", Scope::UserScope { user_id: owner }))
            .await
            .unwrap();
        kernel.move_session(&ctx, session.id(), Some(project.id)).await.unwrap();
        let mut bundle = make_bundle("tools", &project.holds());
        stores.component_bundles.create(&system, &mut bundle).await.unwrap();
        executor.run(Delete::new(&ctx, project.id)).await.unwrap();
        let mark = stores.projects.get_deleted(&system, project.id).await.unwrap().removal;

        passing.store(0, Ordering::SeqCst);
        executor
            .run(Restore::new(&ctx, project.id))
            .await
            .expect_err("its members cannot come back");
        assert_eq!(
            stores.projects.get_deleted(&system, project.id).await.unwrap().removal,
            mark,
            "it stays deleted, marked as it was"
        );

        passing.store(usize::MAX, Ordering::SeqCst);
        executor.run(Restore::new(&ctx, project.id)).await.expect("restored when tried again");
        assert!(
            stores.groups.get(&system, GroupId::of_project(project.id)).await.is_ok(),
            "with its members"
        );
        assert!(stores.sessions.get(&system, session.id()).await.is_ok(), "its session");
        assert!(
            stores.component_bundles.get(&system, bundle.id).await.is_ok(),
            "and what lay in its scope"
        );
    }

    /// A project that cannot come back once the group of its members did takes the group away
    /// again, marked as the project is, so that a restoring tried again finds it (issues 469, 593).
    #[tokio::test]
    async fn a_project_that_cannot_come_back_takes_its_members_group_away_again() {
        let (kernel, passing) = failing_kernel(Project::KIND);
        let stores = kernel.entity_stores();
        let projects = kernel.project_manager();
        let executor = kernel.procedures();
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let system = SecurityContext::system();
        let project = projects
            .create(&ctx, ProjectSpec::new("report", Scope::UserScope { user_id: owner }))
            .await
            .unwrap();
        executor.run(Delete::new(&ctx, project.id)).await.unwrap();
        let mark = stores.projects.get_deleted(&system, project.id).await.unwrap().removal;

        passing.store(0, Ordering::SeqCst);
        executor.run(Restore::new(&ctx, project.id)).await.expect_err("it cannot come back");
        let group = stores.groups.get_deleted(&system, GroupId::of_project(project.id)).await;
        assert_eq!(group.expect("its group deleted again").removal, mark, "with its mark");

        passing.store(usize::MAX, Ordering::SeqCst);
        executor.run(Restore::new(&ctx, project.id)).await.expect("restored when tried again");
        assert!(stores.groups.get(&system, GroupId::of_project(project.id)).await.is_ok());
    }

    /// Issue 496: a purge that fails part of the way - here as the channel of a session in the
    /// project is marked - leaves the project deleted, its purge begun, so that it is not restored
    /// without what went already, and the next purge removes what is left.
    #[tokio::test]
    async fn a_project_whose_purge_failed_is_finished_by_the_next() {
        let (kernel, passing) = failing_kernel(Channel::KIND);
        let stores = kernel.entity_stores().clone();
        let projects = Arc::clone(kernel.project_manager());
        let executor = Arc::clone(kernel.procedures());
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let system = SecurityContext::system();
        let session = create(&kernel, &ctx, make_session("in it", owner)).await.unwrap();
        let project = projects
            .create(&ctx, ProjectSpec::new("report", Scope::UserScope { user_id: owner }))
            .await
            .unwrap();
        kernel.move_session(&ctx, session.id(), Some(project.id)).await.unwrap();
        executor.run(Delete::new(&ctx, project.id)).await.unwrap();

        passing.store(0, Ordering::SeqCst);
        executor
            .run(Purge::new(&system, project.id))
            .await
            .expect_err("its session's channel cannot go");
        let left = stores.projects.get_deleted(&system, project.id).await.expect("it is left");
        assert!(left.entity.record().purging(), "its purge begun");
        assert!(executor.run(Restore::new(&ctx, project.id)).await.is_err(), "not to be restored");

        passing.store(usize::MAX, Ordering::SeqCst);
        assert!(executor
            .run(Purge::new(&system, project.id))
            .await
            .expect("purged when tried again"));
        assert!(stores.projects.get_deleted(&system, project.id).await.is_err(), "it is gone");
        assert!(
            stores.sessions.get_deleted(&system, session.id()).await.is_err(),
            "with its session"
        );
    }

    /// A project is lifted by the proof of its lock alone: one of another project is refused, and
    /// the project stays its session's own.
    #[tokio::test]
    async fn a_project_is_lifted_by_the_proof_of_its_lock_alone() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let own = world.shared_session(&[], &[]).await.session().project;
        let project = world.kernel.project_manager().controller(&alice, own).await.unwrap();
        let other = Key::Project(ProjectId::new());
        let held = TestLocks::default();
        let locks = held.holding(other);
        let mine = Scope::UserScope { user_id: world.alice };

        let locked = locks.locked(other).expect("held");
        let refused = lift(&project, &locked, &alice, "results", mine).await;
        let uncovered = match &refused {
            Err(ProjectError::Failed(cause)) => cause.downcast_ref::<Uncovered>().is_some(),
            _ => false,
        };
        assert!(uncovered, "refused, uncovered: {refused:?}");
        let stored = world.kernel.entity_stores().projects.get(&alice, own).await.unwrap();
        assert!(stored.is_own(), "still its session's own");
    }
}
