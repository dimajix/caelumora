//! `ProjectManager`: making shared projects (issue 467), and the lifecycle by which every project
//! is made, deleted, restored and purged - with the group of its members, its companion (issue
//! 639) -, the latter three by the procedures of a project (`procedure::project`, issue 593); the
//! own project of a session goes with the session, as its companion (`OwnProject`).

use super::{ProjectError, ProjectResult, ProjectSpec};
use crate::lifecycle::Lifecycle;
use crate::scoped::found_or_made;
use caelumora_domain::project::Project;
use caelumora_domain::query::Query;
use caelumora_domain::scope::{LiesIn, Scope};
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_security::SecurityContext;
use std::fmt;
use std::sync::Arc;
use tracing::info;

/// The one that makes shared projects and holds the lifecycle of every project, by which the
/// procedures of a project delete, restore and purge them, and a session its own. The kernel's
/// (`Kernel::project_manager`).
pub struct ProjectManager {
    /// The lifecycle of projects: each made, deleted, restored and purged by it with the group of
    /// its members (issues 348, 639), announced as each is but a purge (issue 593). Shared with the
    /// lifecycle of sessions, whose companion a session's own project is.
    projects: Arc<Lifecycle<Project>>,
}

impl fmt::Debug for ProjectManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectManager").finish_non_exhaustive()
    }
}

impl ProjectManager {
    /// The manager of the projects `projects` keeps.
    pub(crate) fn new(projects: Arc<Lifecycle<Project>>) -> Self {
        Self { projects }
    }

    /// Makes the shared project `spec` asks for, of the user `ctx` acts for - in the global scope
    /// or their own -, with nobody among its members yet (`CreateProject`, asked by its lifecycle
    /// and by the store), the group of its members made before it in the kernel's name, both or
    /// neither (`Lifecycle::create`), announced as it is stored.
    ///
    /// # Errors
    /// `InvalidScope` for another scope, `Invalid` for a name or a description that does not fit,
    /// or a `StoreError` - `PermissionDenied` for who may make none (`owner_of_new`, issue 641) or
    /// not this one, `NameTaken`, and `Validation` for the name `own` or another user's scope.
    pub async fn create(&self, ctx: &SecurityContext, spec: ProjectSpec) -> ProjectResult<Project> {
        let ProjectSpec { name, scope, description } = spec;
        let owner = self.projects.store().owner_of_new(ctx)?;
        require_shared(&scope)?;
        let mut project = Project::new(ScopedName::new(&name, scope)?, owner);
        project.description = Description::optional(description.as_deref())?;
        self.projects.create(ctx, &mut project).await?;
        info!(project = %project.id, by = %ctx.caller_id, "Project created");
        Ok(project)
    }

    /// The project of the name `spec` asks for in exactly its scope, among those `ctx` may read;
    /// else a new one, made as `create` makes it - with whether it was made. One made by another
    /// meanwhile is looked up once more (`found_or_made`, issue 250).
    ///
    /// # Errors
    /// `InvalidScope` for a scope no shared project lies in, `Invalid` for a name that does not
    /// fit; what `create` reports - `NameTaken` if the one of its name lies where `ctx` may not
    /// read it -; whatever else the store reports.
    pub async fn find_or_create(
        &self,
        ctx: &SecurityContext,
        spec: &ProjectSpec,
    ) -> ProjectResult<(Project, bool)> {
        require_shared(&spec.scope)?;
        let name = ScopedName::new(&spec.name, spec.scope.clone())?;
        found_or_made(
            || async { Ok(self.projects.store().find_by_name(ctx, &name).await.optional()?) },
            || self.create(ctx, spec.clone()),
            |e| matches!(e, ProjectError::Store(StoreError::NameTaken { .. })),
        )
        .await
    }

    /// The own project of `session`, if it is there: the one that lies in its scope
    /// (`LiesIn<Session> for Project`), read in the kernel's name - none once it was lifted (issue
    /// 467).
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn load_own(&self, session: &Session) -> StoreResult<Option<Project>> {
        let system = SecurityContext::system();
        let lying_in = Query::filtered(Project::lying_in(session));
        Ok(self.projects.store().list(&system, &lying_in).await?.items.into_iter().next())
    }

    /// The lifecycle of projects, shared ones and the own projects of sessions, by which the
    /// procedures of a project delete, restore and purge them (`procedure::project`), and a
    /// session is given a new own once its own was lifted (`procedure::session::move_to`).
    pub(crate) fn lifecycle(&self) -> &Arc<Lifecycle<Project>> {
        &self.projects
    }
}

/// Whether a shared project lies in `scope`: the global one or a user's own - a session's holds
/// its own project, which goes with the session.
///
/// # Errors
/// `InvalidScope` for another scope.
fn require_shared(scope: &Scope) -> ProjectResult<()> {
    match scope {
        Scope::GlobalScope | Scope::UserScope { .. } => Ok(()),
        _ => Err(ProjectError::InvalidScope),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestKernel;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::user::UserId;

    /// A project is found by its name where it is asked for, or made there: whoever asks twice, or
    /// two at once, get the one project, made once.
    #[tokio::test]
    async fn a_project_is_found_by_its_name_or_made_once() {
        let kernel = TestKernel::default().build();
        let projects = kernel.project_manager();
        let owner = UserId::new();
        let ctx =
            SecurityContext::new(ActorId::User(owner), Default::default(), Default::default());
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: owner });

        let (one, other) = tokio::join!(
            projects.find_or_create(&ctx, &spec),
            projects.find_or_create(&ctx, &spec)
        );
        let ((one, one_made), (other, other_made)) = (one.unwrap(), other.unwrap());
        assert_eq!(one.id, other.id, "one project");
        assert!(one_made != other_made, "made once: {one_made}, {other_made}");
        let (again, made) = projects.find_or_create(&ctx, &spec).await.unwrap();
        assert_eq!((again.id, made), (one.id, false), "found the next time");
    }
}
