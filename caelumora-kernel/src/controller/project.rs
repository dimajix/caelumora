//! `ProjectController`: the one writer of a live project in this instance (issue 467).

use crate::group::ParticipantGroups;
use crate::project::{ProjectError, ProjectResult};
use async_trait::async_trait;
use caelumora_domain::event::EventPublisher;
use caelumora_domain::project::{Project, ProjectId, ProjectUpdateEvent};
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{AclEntry, Grant, Subject};
use caelumora_domain::store::StoreResult;
use caelumora_domain::user::UserId;
use caelumora_entity::controller::{ControllerLoader, SharedController};
use caelumora_entity::document::{LiveDocument, NamedGroups, NamedUsers};
use caelumora_entity::lifecycle::DependentPart;
use caelumora_security::{AccessPolicy, SecurityContext};
use caelumora_store::EntityStores;
use std::sync::Arc;

/// The live project in this instance (issue 467), shared by everything that uses it - the
/// sessions that lie in it, a description a running system reads: the one writer of what it is -
/// its name, its description, its members, its access list and where it lies. Making it is the
/// `ProjectManager`'s, deleting, restoring and purging it the procedures of a project
/// (`procedure::project`); a session's own goes with its session.
///
/// Every change reaches the project first as the views reach it - by the store, in the caller's
/// name -, so that whoever does not reach it learns nothing else of it, and is applied to it as
/// stored: a change made elsewhere may not have reached the live copy yet, an access list never
/// does by its announcement. Changing it is its owner's (`UpdateProject`, asked by the store as
/// the change is stored).
#[derive(Debug)]
pub struct ProjectController {
    project: LiveDocument<Project>,
    users: Arc<dyn NamedUsers>,
}

impl ProjectController {
    /// The live `project`.
    ///
    /// The instance holds one controller per project, kept by its kind's `SharedControllers`.
    pub(crate) fn new(
        project: Project,
        event_publisher: Arc<dyn EventPublisher>,
        stores: &EntityStores,
        groups: Arc<dyn NamedGroups>,
        users: Arc<dyn NamedUsers>,
        access_policy: Arc<dyn AccessPolicy>,
        participants: Arc<dyn DependentPart<Project>>,
    ) -> Self {
        Self {
            project: LiveDocument::new(
                project,
                Arc::clone(&stores.projects),
                groups,
                access_policy,
                Arc::clone(&event_publisher),
            )
            .following(vec![participants]),
            users,
        }
    }

    /// The project as it is now: a snapshot, to be read or handed on to an operation - not to be
    /// kept, since it does not follow later changes.
    pub fn load(&self) -> Arc<Project> {
        self.project.load()
    }

    pub fn id(&self) -> ProjectId {
        *self.project.address()
    }

    /// Renames the project where it lies, on behalf of `ctx` (`UpdateProject`, asked by the store),
    /// as every kind is renamed (`Writing::rename`, issue 638).
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, `StoreError::Invalid` if the name is no name,
    /// `NameTaken` if another of its kind has it in its scope, otherwise whatever the store
    /// reports, `PermissionDenied` included; it is then unchanged.
    pub async fn set_name(&self, ctx: &SecurityContext, name: &str) -> ProjectResult<()> {
        Ok(self.project.write(ctx).await.rename(name).await?)
    }

    /// Says what the project is for, on behalf of `ctx` (`UpdateProject`, asked by the store), as
    /// every kind is described (`Writing::describe`, issue 638); `None` or empty takes it away.
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, `StoreError::Invalid` if the description does
    /// not fit, otherwise whatever the store reports, `PermissionDenied` included; it is then
    /// unchanged.
    pub async fn set_description(
        &self,
        ctx: &SecurityContext,
        description: Option<&str>,
    ) -> ProjectResult<()> {
        Ok(self.project.write(ctx).await.describe(description).await?)
    }

    /// Makes `members` the users who work on the project, on behalf of `ctx`, as members are set
    /// (`Writing::set_members`): `UpdateProject` asked before whether each member exists, and
    /// again by the store. The group of its members follows once it is stored and before it is
    /// announced, as a channel's participants' does (`DependentPart::follow`); who is no longer
    /// among them reads it no longer, and learns so.
    ///
    /// # Errors
    /// `UnknownMember` for a user that does not exist; `StoreError::Validation` for a session's own
    /// project, which has none; `NotFound` if the caller does not reach it, otherwise whatever the
    /// store reports.
    pub async fn set_members(
        &self,
        ctx: &SecurityContext,
        members: Vec<UserId>,
    ) -> ProjectResult<()> {
        let mut writing = self.project.write(ctx).await;
        let users = self.users.as_ref();
        writing.set_members(users, members, ProjectError::UnknownMember).await?;
        Ok(())
    }

    /// Gives the project the access list `acl` on behalf of `ctx`, as every access change is made
    /// (`Writing::change_access`): reached as the views reach it and its owner's act asked
    /// (`UpdateProject`) before anything of the list is - each group the list newly names read,
    /// who names one must read it (issue 286) -, then stored, where the store asks the act again.
    /// Announced without the list, which only its owner sees.
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it, a `StoreError` - `PermissionDenied` for anyone
    /// but its owner, `Validation` for an entry that names an agent, the system or nobody, or a
    /// group the caller cannot read.
    pub async fn set_access(&self, ctx: &SecurityContext, acl: Vec<AclEntry>) -> ProjectResult<()> {
        Ok(self.project.write(ctx).await.set_access(acl).await?)
    }

    /// Lets `subject` reach the project as far as `grant` reaches, on behalf of `ctx`: an entry
    /// added to its access list, unless one already grants `subject` as much - one that grants less
    /// is widened; who may not change the project is refused also where nothing would change. In
    /// the kernel's name where a session shares the project it lies in with its participants: the
    /// session's act was asked.
    ///
    /// # Errors
    /// As [`Self::set_access`].
    pub async fn share(
        &self,
        ctx: &SecurityContext,
        subject: Subject,
        grant: Grant,
    ) -> ProjectResult<()> {
        Ok(self.project.write(ctx).await.share(subject, grant).await?)
    }

    /// Takes away the entry of `subject` from the project's access list, on behalf of `ctx`, if
    /// there is one - who may not change the project is refused also where there is none: a
    /// session that leaves the project, in the kernel's name.
    ///
    /// # Errors
    /// As [`Self::set_access`].
    pub async fn unshare(&self, ctx: &SecurityContext, subject: Subject) -> ProjectResult<()> {
        Ok(self.project.write(ctx).await.unshare(subject).await?)
    }

    /// Lifts a session's own project into `scope` - its owner's or the global one - under `name`,
    /// on behalf of `ctx` (issue 467): it becomes a shared project with all that lies in it, the
    /// session included, which no longer takes it along.
    ///
    /// Reached first, so that who does not reach it learns nothing of it, and refused as stored
    /// under the lock of its writing, so that it is lifted once - for a procedure that holds it and
    /// its session (`procedure::project::Lift`).
    ///
    /// # Errors
    /// `NotFound` if the caller does not reach it; `InvalidScope` for a project that is shared
    /// already or a scope a shared project does not lie in; `StoreError::Invalid` for a name that
    /// is none;
    /// otherwise whatever the store reports - `StoreError::Validation` for the name `own` or
    /// another user's scope, `NameTaken` where the name is taken.
    pub(crate) async fn lift(
        &self,
        ctx: &SecurityContext,
        name: &str,
        scope: Scope,
    ) -> ProjectResult<()> {
        let mut writing = self.project.write(ctx).await;
        let project = writing.reached().await?;
        if !project.is_own() || !matches!(scope, Scope::GlobalScope | Scope::UserScope { .. }) {
            return Err(ProjectError::InvalidScope);
        }
        let event = ProjectUpdateEvent::Lifted { name: name.to_string(), scope };
        let project = writing.apply(&event).await?;
        writing.announce_update(&event, &project);
        Ok(())
    }
}

#[async_trait]
impl SharedController for ProjectController {
    type Document = Project;
    type Shown = Project;

    fn id(&self) -> ProjectId {
        ProjectController::id(self)
    }

    fn shown(&self) -> Arc<Project> {
        self.load()
    }

    async fn reload(&self) -> StoreResult<()> {
        self.project.take_stored().await
    }
}

/// What the projects' controllers are made of: their store, where their changes are announced, the
/// access policy a change asks ahead of the store, the groups their access lists name, the users
/// their members are, and the groups of their participants, which follow them.
pub(super) struct ProjectLoader {
    stores: EntityStores,
    event_publisher: Arc<dyn EventPublisher>,
    access_policy: Arc<dyn AccessPolicy>,
    groups: Arc<dyn NamedGroups>,
    users: Arc<dyn NamedUsers>,
    participants: Arc<ParticipantGroups>,
}

impl ProjectLoader {
    /// The loader of the projects in `stores`, announced through `event_publisher`, asking
    /// `access_policy` ahead of the store.
    ///
    /// `groups` tells of the groups their lists name, `users` of the users their members are, and
    /// `participants` are the groups of their participants, which follow them.
    pub(super) fn new(
        stores: &EntityStores,
        event_publisher: Arc<dyn EventPublisher>,
        access_policy: Arc<dyn AccessPolicy>,
        groups: Arc<dyn NamedGroups>,
        users: Arc<dyn NamedUsers>,
        participants: Arc<ParticipantGroups>,
    ) -> Self {
        let stores = stores.clone();
        Self { stores, event_publisher, access_policy, groups, users, participants }
    }
}

#[async_trait]
impl ControllerLoader<ProjectController> for ProjectLoader {
    async fn load(&self, id: ProjectId) -> StoreResult<ProjectController> {
        let project = self.stores.projects.get(&SecurityContext::system(), id).await?;
        Ok(ProjectController::new(
            project,
            Arc::clone(&self.event_publisher),
            &self.stores,
            Arc::clone(&self.groups),
            Arc::clone(&self.users),
            Arc::clone(&self.access_policy),
            Arc::<ParticipantGroups>::clone(&self.participants),
        ))
    }
}
