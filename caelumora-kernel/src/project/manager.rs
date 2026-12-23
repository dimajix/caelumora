//! `ProjectManager`: making shared projects, the lifecycle by which every project is made, deleted,
//! restored and purged, and handing out their controllers.
//!
//! The group of a project's members is its dependent part. A project is deleted, restored and
//! purged by the procedures of a project (`project::procedure`). The own project of a session goes
//! with the session, as its dependent part (`OwnProject`).

use super::controller::ProjectLoader;
use super::{ProjectController, ProjectError, ProjectResult, ProjectSpec};
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::scope::Scope;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_entity::controller::SharedControllers;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::document::{NamedGroups, NamedUsers};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::registry::LiveRegistry;
use caelumora_entity::scoped::found_or_made;
use caelumora_events::bus::EventBus;
use caelumora_groups::ParticipantGroups;
use caelumora_security::{AccessPolicy, Policies, SecurityContext};
use caelumora_store::EntityStore;
use std::fmt;
use std::sync::Arc;
use tracing::info;

/// The one owner of projects: it makes shared ones, holds the lifecycle of every one, by which the
/// procedures of a project delete, restore and purge them, and hands out their controllers.
pub struct ProjectManager {
    /// The lifecycle of projects: each made, deleted, restored and purged by it with the group of
    /// its members, announced as each is but a purge.
    ///
    /// It is shared with the lifecycle of sessions, whose dependent part a session's own project
    /// is.
    projects: Arc<Lifecycle<Project>>,
    /// The projects' controllers, which follow the changes made of them elsewhere.
    controllers: SharedControllers<ProjectController>,
}

impl fmt::Debug for ProjectManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectManager").finish_non_exhaustive()
    }
}

impl ProjectManager {
    /// The manager of the projects `projects` keeps.
    ///
    /// The groups of their members follow them as a dependent part of `projects`. Their controllers
    /// live in `controllers`, a dependent of `projects`, so that they take in a deletion or a
    /// restoring before it is announced. `users` tells of the users their members are, and
    /// `groups` of the groups the access lists name. What changes is announced as `projects`
    /// announces, and the controllers follow `events`; each is handed out as `policies` let read
    /// its project.
    pub fn new(
        projects: Arc<Lifecycle<Project>>,
        controllers: Arc<LiveRegistry<ProjectId, ProjectController>>,
        users: Arc<dyn NamedUsers>,
        groups: Arc<dyn NamedGroups>,
        events: Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        let subscriptions = events.subscriptions();
        let loader = ProjectLoader::new(Arc::clone(&projects), groups, users);
        let controllers = SharedControllers::new(controllers, loader, policies, subscriptions);
        Self { projects, controllers }
    }

    /// The controller of project `id` in this instance, shared by all that use it.
    ///
    /// It is handed out to `ctx` only if it may read the project, as its store asks it
    /// (`SharedControllers::controller`); whoever changes the project through it is asked as they
    /// do.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the project does not exist, and equally if `ctx` may not read it;
    /// whatever else the store reports.
    pub async fn controller(
        &self,
        ctx: &SecurityContext,
        id: ProjectId,
    ) -> StoreResult<Arc<ProjectController>> {
        self.controllers.controller(ctx, id).await
    }

    /// Makes the shared project `spec` asks for, of the user `ctx` acts for - in the global scope
    /// or their own -, with nobody among its members yet (`CreateProject`, asked by its lifecycle
    /// and by the store), the group of its members made before it in the system's name, both or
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
}

/// The lifecycle of the projects in `store`, announced on `events` and asking `policy`.
///
/// `controllers`, where their controllers live, is its dependent, and the groups of their members
/// (`members`) are its dependent part.
pub(crate) fn lifecycle_of_projects(
    store: &Arc<dyn EntityStore<Project>>,
    events: &Arc<EventBus>,
    policy: Arc<dyn AccessPolicy>,
    controllers: &Arc<LiveRegistry<ProjectId, ProjectController>>,
    members: &Arc<ParticipantGroups>,
) -> Lifecycle<Project> {
    let live: Arc<dyn Dependent<Project>> =
        Arc::<LiveRegistry<ProjectId, ProjectController>>::clone(controllers);
    let announcing = Arc::<EventBus>::clone(events);
    Lifecycle::new(store, announcing, policy).with_dependents(vec![live]).with_part(Arc::<
        ParticipantGroups,
    >::clone(
        members
    ))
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

/// The manager its tests make on their own.
#[cfg(test)]
impl ProjectManager {
    /// The manager of the projects in `stores`, following `events` and asking `policies`, as the
    /// manager of their members does. The groups of their members and the groups their access
    /// lists name permit everything.
    pub fn in_stores(
        stores: &caelumora_store::EntityStores,
        events: &Arc<EventBus>,
        policies: &Policies,
    ) -> Self {
        use caelumora_groups::GroupManager;
        use caelumora_users::UserManager;
        let policy = Arc::clone(policies.access_policy());
        let controllers = Arc::new(LiveRegistry::default());
        let announcing = Arc::<EventBus>::clone(events);
        let members = Arc::new(ParticipantGroups::permitting(&stores.groups, announcing));
        let projects =
            lifecycle_of_projects(&stores.projects, events, policy, &controllers, &members);
        let users = Arc::new(UserManager::in_stores(stores, events, policies));
        let groups = Arc::new(GroupManager::permitting(stores, Arc::<EventBus>::clone(events)));
        Self::new(Arc::new(projects), controllers, users, groups, Arc::clone(events), policies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::event::{EventPublisher, GlobalEvent};
    use caelumora_domain::security::{AclEntry, Grant, SecurityAttributes, Subject};
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_store::{EntityStores, Persistence};
    use std::time::Duration;

    /// A manager of projects in memory, permitting all, with its stores and the bus it follows.
    fn manager() -> (EntityStores, Arc<EventBus>, ProjectManager) {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let bus = Arc::new(EventBus::new(&policies));
        let manager = ProjectManager::in_stores(&stores, &bus, &policies);
        (stores, bus, manager)
    }

    /// A project is found by its name where it is asked for, or made there: whoever asks twice, or
    /// two at once, get the one project, made once.
    #[tokio::test]
    async fn a_project_is_found_by_its_name_or_made_once() {
        let (_, _, projects) = manager();
        let owner = UserId::new();
        let ctx = SecurityContext::new(ActorId::User(owner));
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

    /// A project has one controller in the instance, however many sessions lie in it; a change made
    /// elsewhere reaches it as stored, an access list too, which its announcement does not carry.
    #[tokio::test]
    async fn a_project_has_one_controller_which_takes_over_what_was_changed_elsewhere() {
        let (stores, bus, projects) = manager();
        let system = SecurityContext::system();
        let owner = UserId::new();
        let spec = ProjectSpec::new("report", Scope::UserScope { user_id: owner });
        let project = projects.create(&SecurityContext::new(ActorId::User(owner)), spec).await;
        let project = project.unwrap();
        let controller = projects.controller(&system, project.id).await.unwrap();
        let again = projects.controller(&system, project.id).await.unwrap();
        assert!(Arc::ptr_eq(&controller, &again), "every session gets the same one");

        // As another instance would change it: stored, then announced.
        let mut changed = project.clone();
        changed.name.name = Name::new("annual").unwrap();
        let reader = Subject::Actor(ActorId::User(UserId::new()));
        changed.security_attributes.acl = vec![AclEntry { subject: reader, grant: Grant::Read }];
        stores.projects.update(&system, &mut changed).await.unwrap();
        let announced = GlobalEvent::access_changed::<Project>(&project.id);
        bus.publish(announced, SecurityAttributes::systems());

        let taken_over = async || {
            let live = controller.load();
            let taken = live.name.name == changed.name.name
                && live.security_attributes.acl == changed.security_attributes.acl;
            taken.then_some(())
        };
        eventually(Duration::from_secs(2), "what was changed is taken over", taken_over).await;
        let gone = projects.controller(&system, ProjectId::new()).await;
        assert!(
            matches!(gone, Err(StoreError::NotFound { .. })),
            "a project that does not exist has none, got {gone:?}"
        );
    }
}
