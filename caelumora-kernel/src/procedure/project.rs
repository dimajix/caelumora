//! Putting a session into a project, or taking it out into one of its own: the procedure over the
//! sessions, whose document names the project, and the projects, which are shared with the
//! session's participants.

use crate::kernel::Kernel;
use crate::session::procedure::{found, lock_if_there, refused};
use crate::session::{SessionController, SessionError};
use anyhow::{Error, Result};
use async_trait::async_trait;
use caelumora_domain::group::GroupId;
use caelumora_domain::lock::Key;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::security::{Grant, Subject};
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{StoreError, StoreResultExt, Stored};
use caelumora_entity::compensation::CompensationLog;
use caelumora_locks::{Conflict, Locks, Procedure, ProcedureError};
use caelumora_projects::ProjectError;
use caelumora_security::{ActionType, Enforcement, SecurityContext};
use std::sync::Arc;
use tracing::{info, warn};

/// Puts a session into a shared project, or with none named into a project of its own again
/// (`move_to`), by the controller of its document, which a session that runs here holds; one that
/// does not run is not started.
///
/// It locks the project it goes to shared, so that it is not deleted meanwhile: deleting a project
/// enumerates the sessions that lie in it, and one put into it meanwhile would be missed. The
/// project it leaves needs no lock: deleting that one locks the session, and enumerates anew once
/// it is moved.
pub struct Move {
    context: SecurityContext,
    id: SessionId,
    project: Option<ProjectId>,
}

impl Move {
    /// Puts session `id` into `project` on behalf of `context`, or into its own with `None`.
    pub fn new(context: &SecurityContext, id: SessionId, project: Option<ProjectId>) -> Self {
        Self { context: context.clone(), id, project }
    }
}

#[async_trait]
impl Procedure for Move {
    /// Whether there is the session.
    type Plan = bool;
    type Output = ();
    type Error = SessionError;
    type Context = Kernel;

    /// Not one there is none of.
    async fn enumerate(&self, kernel: &Kernel, locks: &mut Locks<'_>) -> Result<bool, Conflict> {
        if !lock_if_there(kernel, locks, self.id).await? {
            return Ok(false);
        }
        if let Some(project) = self.project {
            locks.shared(Key::Project(project))?;
        }
        Ok(true)
    }

    /// Found as `context` may read it, running or not (`SessionRegister::find`).
    ///
    /// # Errors
    /// `SessionError::NotFound` if there is no such session or `context` may not read it; as
    /// `move_to`.
    async fn carry_out(
        self,
        there: bool,
        kernel: &Kernel,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<(), SessionError> {
        if !there {
            return Err(SessionError::NotFound(self.id));
        }
        let Self { context, id, project } = self;
        let session = found(kernel, &context, id).await?;
        move_to(log, kernel, session.controller(), &context, locks, project).await
    }

    async fn refused(self, kernel: &Kernel, refusal: ProcedureError) -> Result<(), SessionError> {
        Err(refused(kernel, &self.context, self.id, refusal).await)
    }
}

/// Puts the session `session` is the controller of into the shared project `project` on behalf of
/// `context`, or with `None` takes it out into its own.
///
/// It is for a procedure that holds the session exclusively and the project it goes to shared, as
/// `locks` prove to its steps.
/// Nothing moves with it: what went to the project before stays there, only what comes now goes to
/// the other. Nothing is done where it lies there already. In this order:
///
/// 1. whether it may go there is asked (`project_to_move_to`);
/// 2. the project it goes to is shared with its participants for reading, or its new own made, so
///    that it never lies where its participants read nothing. If a later step fails, `log` takes it
///    back: a new own marked deleted again, announced so as it was announced made, and purged;
/// 3. the session is stored as lying there (`SessionController::set_project`, which asks
///    `UpdateSession`);
/// 4. the shared project it left has the entry of its participants taken away, in the system's
///    name; what cannot be is logged.
///
/// # Errors
/// As `project_to_move_to` and `SessionController::set_project`; whatever making or sharing
/// reports.
pub(super) async fn move_to(
    log: &mut CompensationLog,
    kernel: &Kernel,
    session: &SessionController,
    context: &SecurityContext,
    locks: &Locks<'_>,
    project: Option<ProjectId>,
) -> Result<(), SessionError> {
    let found = project_to_move_to(kernel, session, context, project).await?;
    let Some(target) = found else {
        return Ok(());
    };
    let projects = kernel.project_manager();
    let system = SecurityContext::system();
    let lying_in = session.project();
    let left = kernel.entity_stores().projects.get(&system, lying_in).await.optional()?;
    let left = left.filter(|left| !left.is_own());
    let to = match target {
        MoveTarget::NewOwn => {
            let owns = Arc::clone(kernel.session_manager().own_projects());
            let own = owns.make_anew(&session.load()).await?;
            let to = own.id;
            log.record(
                "making a session's own project",
                async move { Ok(owns.discard(&own).await?) },
            );
            to
        }
        MoveTarget::Shared(shared) => {
            let participants = Subject::Group(GroupId::of_session(session.id()));
            let controller = projects.controller(&system, shared.id).await?;
            let sharing = controller.share(&system, participants, Grant::Read);
            sharing.await.map_err(Error::from)?;
            log.record("sharing a project with a session's participants", async move {
                Ok(controller.unshare(&SecurityContext::system(), participants).await?)
            });
            shared.id
        }
        MoveTarget::Own(own) => own.id,
    };
    let locked = locks.locked(Key::Session(session.id()))?;
    session.set_project(&locked, context, to).await?;
    if let Some(left) = left {
        let participants = Subject::Group(GroupId::of_session(session.id()));
        let unsharing = async {
            let controller = projects.controller(&system, left.id).await?;
            Ok::<_, anyhow::Error>(controller.unshare(&system, participants).await?)
        };
        if let Err(e) = unsharing.await {
            warn!(
                session = %session.id(),
                project = %left.id,
                "The project a session left is still shared with its participants: {e:#}"
            );
        }
    }
    info!(
        session = %session.id(),
        project = %to,
        by = %context.caller_id,
        "Session's project changed"
    );
    Ok(())
}

/// The project a session is to be moved into (`project_to_move_to`): what moving it there does
/// besides storing it as lying there differs by it.
#[derive(Debug)]
enum MoveTarget {
    /// A shared project, shared with the session's participants for reading first.
    Shared(Project),
    /// Its own, which its participants read already.
    Own(Project),
    /// A new own project, made first (`OwnProject::make_anew`): the one in its scope was lifted.
    NewOwn,
}

/// The project `session` is to be put into on behalf of `context`: the shared project `project`, or
/// with `None` its own, the one in its scope or a new one if that was lifted. It is answered once
/// `context` may change the session (`UpdateSession`) and reach the project (`GetProject`); `None`
/// where the session lies already. Stores nothing.
///
/// # Errors
/// `StoreError::PermissionDenied` if `context` may not change the session,
/// `ProjectError::NotFound` if there is no project they may read,
/// `SessionError::ProjectOutOfScope` for another session's own; whatever reading reports.
async fn project_to_move_to(
    kernel: &Kernel,
    session: &SessionController,
    context: &SecurityContext,
    project: Option<ProjectId>,
) -> Result<Option<MoveTarget>> {
    let document = session.load();
    let changing = ActionType::update(Session::KIND, &document.security_attributes);
    kernel.access_policy().require(context, changing, StoreError::PermissionDenied).await?;
    let stores = kernel.entity_stores();
    let target = match project {
        Some(id) => {
            let target = stores.projects.get(context, id).await.map_err(ProjectError::from)?;
            match target {
                own if own.is_own_of(&document) => MoveTarget::Own(own),
                others if others.is_own() => {
                    return Err(SessionError::ProjectOutOfScope(id).into());
                }
                shared => MoveTarget::Shared(shared),
            }
        }
        None => match kernel.session_manager().own_projects().find(&document).await? {
            Some(own) => MoveTarget::Own(own),
            None => MoveTarget::NewOwn,
        },
    };
    let lies_there = match &target {
        MoveTarget::Shared(project) | MoveTarget::Own(project) => project.id == document.project,
        MoveTarget::NewOwn => false,
    };
    Ok((!lies_there).then_some(target))
}

#[cfg(test)]
mod tests {
    use super::Move;
    use crate::lock::testing::{waits_for, Held};
    use crate::session::testing::*;
    use crate::session::SessionError;
    use crate::testing::World;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::testing::main_channel;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::group::GroupId;
    use caelumora_domain::lock::Key;
    use caelumora_domain::project::{Project, ProjectId};
    use caelumora_domain::scope::Scope;
    use caelumora_domain::security::Subject;
    use caelumora_domain::session::testing::make_session;
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::store::Stored;
    use caelumora_domain::user::UserId;
    use caelumora_locks::testing::TestLocks;
    use caelumora_locks::Uncovered;
    use caelumora_projects::ProjectSpec;
    use caelumora_security::SecurityContext;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    /// Moving a session there is none of asks no hold against the other processes for it, and
    /// answers as for what is not there.
    #[tokio::test]
    async fn moving_no_session_holds_nothing() {
        let (kernel, locks) = shared_kernel();
        let ctx = SecurityContext::default();
        let id = SessionId::new();
        locks.elsewhere.lock().unwrap().insert(id);

        let moved = kernel.move_session(&ctx, id, None).await.expect_err("refused");
        let not_found =
            matches!(moved.downcast_ref(), Some(SessionError::NotFound(it)) if *it == id);
        assert!(not_found, "not moved: {moved:#}");
        assert!(!locks.tried.lock().unwrap().contains(&id), "never held");
    }

    /// Moving a session holds the project it goes to, which is not deleted meanwhile.
    #[tokio::test]
    async fn moving_a_session_holds_the_project_it_goes_to() {
        let world = World::new().await;
        let executor = Arc::clone(world.kernel.procedures());
        let alice = World::as_user(world.alice);
        let id = world.shared_session(&[], &[]).await.id();
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: world.alice });
        let project = world.kernel.project_manager().create(&alice, spec).await.unwrap().id;

        let held = Held::key(&executor, Key::Project(project), true).await;
        let moving = Move::new(&alice, id, Some(project));
        waits_for(held, &executor, moving).await.expect("moved once it is let go");
    }

    /// A session whose move into a project cannot be stored leaves the project as it was, not
    /// shared with its participants, and lies where it lay.
    #[tokio::test]
    async fn a_session_that_cannot_be_put_into_a_project_leaves_it_unshared() {
        let (kernel, passing) = failing_kernel(Session::KIND);
        let stores = kernel.entity_stores().clone();
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let session = create(&kernel, &ctx, make_session("moving", owner)).await.unwrap();
        let own = session.session().project;
        let project = kernel
            .project_manager()
            .create(&ctx, ProjectSpec::new("report", Scope::UserScope { user_id: owner }))
            .await
            .unwrap();

        passing.store(0, Ordering::SeqCst);
        kernel
            .move_session(&ctx, session.id(), Some(project.id))
            .await
            .expect_err("the session cannot be stored");
        assert_eq!(session.session().project, own, "it lies where it lay");
        let shared = stores
            .projects
            .get(&SecurityContext::system(), project.id)
            .await
            .unwrap()
            .security_attributes
            .acl;
        assert!(
            !shared
                .iter()
                .any(|entry| entry.subject == Subject::Group(GroupId::of_session(session.id()))),
            "the share is taken back: {shared:?}"
        );
    }

    /// A session that does not run is put into another project without being started, its document
    /// changed by its controller, and taken out of the project again the same way.
    #[tokio::test]
    async fn a_session_that_does_not_run_is_moved_without_starting_it() {
        let kernel = test_kernel();
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let session = make_session("moving", owner);
        let id = session.id;
        persist(&kernel, &ctx, session.clone(), &mut [main_channel(&session)]).await;
        let project = kernel
            .project_manager()
            .create(&ctx, ProjectSpec::new("report", Scope::UserScope { user_id: owner }))
            .await
            .unwrap();
        let stored = async || kernel.entity_stores().sessions.get(&ctx, id).await.unwrap();

        kernel.move_session(&ctx, id, Some(project.id)).await.unwrap();
        assert_eq!(stored().await.project, project.id, "it lies in the project");
        assert!(kernel.session_register().running(id).is_none(), "and was not started");
        kernel.move_session(&ctx, id, None).await.unwrap();
        assert_ne!(stored().await.project, project.id, "taken out again");
        assert!(kernel.session_register().running(id).is_none(), "still not started");
    }

    /// A session taken out of a shared project into a new own, since the one in its scope was
    /// lifted, that cannot be stored there lies where it lay, and the own made for it is purged
    /// again.
    #[tokio::test]
    async fn a_session_that_cannot_be_taken_into_a_new_own_leaves_none_behind() {
        let (kernel, passing) = failing_kernel(Session::KIND);
        let mut events = kernel.event_bus().subscribe_all();
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
        let session = create(&kernel, &ctx, make_session("moving", owner)).await.unwrap();
        let project = kernel
            .project_manager()
            .create(&ctx, ProjectSpec::new("report", Scope::UserScope { user_id: owner }))
            .await
            .unwrap();
        kernel.move_session(&ctx, session.id(), Some(project.id)).await.unwrap();
        // Its own gone, as lifting it takes it out of the session's scope.
        let own = kernel
            .session_manager()
            .own_projects()
            .find(&session.session())
            .await
            .unwrap()
            .expect("its own");
        let kept = Scope::UserScope { user_id: owner };
        kernel.lift_project(&ctx, own.id, "kept", kept).await.unwrap();

        events.drain().await;
        passing.store(0, Ordering::SeqCst);
        kernel
            .move_session(&ctx, session.id(), None)
            .await
            .expect_err("the session cannot be stored");
        assert_eq!(session.session().project, project.id, "it lies where it lay");
        let made = kernel.session_manager().own_projects().find(&session.session()).await.unwrap();
        assert!(made.is_none(), "the own made for it is purged: {made:?}");
        // Announced as made, and as taken back, as it happened.
        let changes: Vec<_> = events
            .drain()
            .await
            .iter()
            .filter_map(|e| e.about::<Project>().map(|(_, change)| change.clone()))
            .collect();
        assert!(
            matches!(changes.as_slice(), [EntityChange::Created, EntityChange::Deleted]),
            "created, then deleted: {changes:?}"
        );
    }

    /// A session is put into a project by the proof of its lock alone: one of another session is
    /// refused, and the session stays where it lies.
    #[tokio::test]
    async fn a_session_is_put_into_a_project_by_the_proof_of_its_lock_alone() {
        let world = World::new().await;
        let alice = World::as_user(world.alice);
        let session = world.shared_session(&[], &[]).await;
        let lying_in = session.session().project;
        let other = Key::Session(SessionId::new());
        let held = TestLocks::default();
        let locks = held.holding(other);

        let locked = locks.locked(other).expect("held");
        let refused = session.controller().set_project(&locked, &alice, ProjectId::new()).await;
        let uncovered = match &refused {
            Err(SessionError::Failed(cause)) => cause.downcast_ref::<Uncovered>().is_some(),
            _ => false,
        };
        assert!(uncovered, "refused, uncovered: {refused:?}");
        assert_eq!(session.session().project, lying_in, "lies where it lay");
    }
}
