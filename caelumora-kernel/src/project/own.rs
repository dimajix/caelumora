//! `OwnProject`: a session's own project, found, made and kept in step with the session.
//!
//! It is the one that lies in the session's scope (`Holding<Session> for Project`), under its fixed
//! name (`Project::own_name`). Once lifted into a shared one, it is the session's no longer. The
//! procedures find it here, and make a new one here for a session whose own was lifted.
//!
//! The lifecycle of sessions keeps it as a dependent part, in the kernel's name:
//!
//! - made with the session, of the id it names;
//! - deleted with its mark, and restored before it;
//! - purged after the session's dependents.
//!
//! Each is done by the lifecycle of projects, which keeps the group of its members with it.

use async_trait::async_trait;
use caelumora_domain::project::Project;
use caelumora_domain::query::Query;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::{Holder, Holding, Scope};
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreResult, Stored};
use caelumora_entity::lifecycle::{DependentPart, Lifecycle};
use caelumora_security::SecurityContext;
use caelumora_store::Deleted;
use std::sync::Arc;

/// A session's own project, kept by the lifecycle of projects.
#[derive(Debug)]
pub(crate) struct OwnProject(Arc<Lifecycle<Project>>);

impl OwnProject {
    /// The own projects of sessions, kept by `projects`.
    pub(crate) fn new(projects: &Arc<Lifecycle<Project>>) -> Self {
        Self(Arc::clone(projects))
    }

    /// Makes a new own project for `session`, whose own was lifted (issue 467) - with the group of
    /// its members, in the kernel's name -, for the procedure that moves the session into it.
    ///
    /// # Errors
    /// Whatever the store reports; as `Lifecycle::create`.
    pub(crate) async fn make_anew(&self, session: &Session) -> StoreResult<Project> {
        self.made(session.new_own_project()).await
    }

    /// Discards `own`, made a moment ago by `make_anew`, for a procedure that failed after it
    /// (`Lifecycle::discard`).
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn discard(&self, own: &Project) -> StoreResult<()> {
        self.0.discard(own).await
    }

    /// The own project of `session`, if it is there - none once it was lifted (issue 467) -, read
    /// in the kernel's name.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn find(&self, session: &Session) -> StoreResult<Option<Project>> {
        let system = SecurityContext::system();
        let lying_in = Query::filtered(Project::lying_in(session));
        Ok(self.0.store().list(&system, &lying_in).await?.items.into_iter().next())
    }

    /// The own project of `session` deleted with it - carrying `removal` -, read in the kernel's
    /// name.
    ///
    /// # Errors
    /// Whatever the store reports.
    pub(crate) async fn deleted_with(
        &self,
        session: &Session,
        removal: &Removal,
    ) -> StoreResult<Option<Project>> {
        let system = SecurityContext::system();
        let lying_in = Query::filtered(Project::lying_in(session));
        let deleted = self.0.store().list_deleted_with(&system, removal.id, &lying_in).await?;
        Ok(deleted.items.into_iter().next())
    }

    /// `own`, made in the kernel's name with the group of its members.
    async fn made(&self, mut own: Project) -> StoreResult<Project> {
        self.0.create(&SecurityContext::system(), &mut own).await?;
        Ok(own)
    }

    /// The own projects of `session`, live and deleted, as they lie in its scope.
    async fn of(&self, session: &Session) -> StoreResult<Vec<Project>> {
        let system = SecurityContext::system();
        let lying_in = Query::filtered(Project::lying_in(session));
        let mut owns = self.0.store().list(&system, &lying_in).await?.items;
        let deleted = self.0.store().list_deleted(&system, &lying_in).await?.items;
        owns.extend(deleted.into_iter().map(|Deleted { entity, .. }| entity));
        Ok(owns)
    }
}

#[async_trait]
impl DependentPart<Session> for OwnProject {
    /// Makes the own project `session` is made with (`Session::own_project`), with the group of its
    /// members - of the id the session names, which is a new one as long as the session is new:
    /// whoever makes a session names a project of its own, never a shared one, which it is moved
    /// into once it is made (`procedure::session::move_to`).
    async fn make(&self, session: &Session) -> StoreResult<()> {
        self.made(session.own_project()).await.map(drop)
    }

    /// Marks the own project of `session` deleted with `removal`, with the group of its members.
    async fn delete(&self, session: &Session, removal: &Removal) -> StoreResult<()> {
        if let Some(own) = self.find(session).await? {
            self.0.delete(&SecurityContext::system(), &own, removal).await?;
        }
        Ok(())
    }

    /// Restores the own project of `session` that was deleted with it - carrying `removal` -, with
    /// the group of its members.
    async fn restore(&self, session: &Session, removal: &Removal) -> StoreResult<()> {
        if let Some(own) = self.deleted_with(session, removal).await? {
            self.0.restore(&SecurityContext::system(), own.id).await?;
        }
        Ok(())
    }

    /// Removes the own project of `session` for good, with the group of its members - what lay in
    /// its scope is the session's purge's to have removed before, which goes through the scopes of
    /// the deleted own projects: a session is purged once it was deleted, its own project with it,
    /// or discarded as it was made, before anything was put there.
    async fn purge(&self, session: &Session) -> StoreResult<()> {
        for own in self.of(session).await? {
            self.0.purge_for_good(own.id()).await?;
        }
        Ok(())
    }

    /// The scope of the own project of `session`, live or deleted: what lies in it goes with the
    /// session (issue 467).
    async fn holds(&self, session: &Session) -> StoreResult<Vec<Scope>> {
        Ok(self.of(session).await?.iter().map(Holder::holds).collect())
    }
}
