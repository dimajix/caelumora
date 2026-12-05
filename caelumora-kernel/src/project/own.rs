//! `OwnProject`: a session's own project as a companion of the session's lifecycle (issues 467,
//! 639) - made with the session, of the id it names, deleted with its mark, restored before it and
//! purged after what lies behind it, in the kernel's name, each by the lifecycle of projects, which
//! keeps the group of its members with it. The own project is the one lying in the session's scope
//! under its fixed name (`Project::own_name`); once lifted into a shared one, it is the session's
//! no longer.

use crate::lifecycle::{Companion, Lifecycle};
use async_trait::async_trait;
use caelumora_domain::project::Project;
use caelumora_domain::query::{Filter, Query};
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::scope::ScopeField;
use caelumora_domain::session::Session;
use caelumora_domain::store::{StoreResult, StoreResultExt, Stored};
use caelumora_security::SecurityContext;
use caelumora_store::Deleted;
use std::sync::Arc;

/// A session's own project, kept by the lifecycle of projects.
pub(crate) struct OwnProject(Arc<Lifecycle<Project>>);

impl OwnProject {
    /// The own projects of sessions, kept by `projects`.
    pub(crate) fn new(projects: &Arc<Lifecycle<Project>>) -> Self {
        Self(Arc::clone(projects))
    }

    /// The own project of `session` as it is, if it is there and not deleted.
    async fn live(&self, session: &Session) -> StoreResult<Option<Project>> {
        let system = SecurityContext::system();
        let own = Project::own_name(session.id);
        self.0.store().find_by_name(&system, &own).await.optional()
    }

    /// What lies in the scope of `session`: of projects, its own.
    fn lying_in(session: &Session) -> Query<ScopeField> {
        Query::filtered(Filter::lying_within(&Scope::SessionScope { session_id: session.id }))
    }
}

#[async_trait]
impl Companion<Session> for OwnProject {
    /// Makes the own project `session` is made with (`Session::own_project`), with the group of its
    /// members - of the id the session names, which is a new one as long as the session is new:
    /// whoever makes a session names a project of its own, never a shared one, which it is moved
    /// into once it is made (`procedure::session::move_to`).
    async fn make(&self, session: &Session) -> StoreResult<()> {
        let mut own = session.own_project();
        self.0.create(&SecurityContext::system(), &mut own).await
    }

    /// Marks the own project of `session` deleted with `removal`, with the group of its members.
    async fn delete(&self, session: &Session, removal: &Removal) -> StoreResult<()> {
        if let Some(own) = self.live(session).await? {
            self.0.delete(&SecurityContext::system(), &own, removal).await?;
        }
        Ok(())
    }

    /// Restores the own project of `session` that was deleted with it - carrying `removal` -, with
    /// the group of its members.
    async fn restore(&self, session: &Session, removal: &Removal) -> StoreResult<()> {
        let system = SecurityContext::system();
        let store = self.0.store();
        let lying_in = Self::lying_in(session);
        for own in store.list_deleted_with(&system, removal.id, &lying_in).await?.items {
            self.0.restore(&system, own.id).await?;
        }
        Ok(())
    }

    /// Removes the own project of `session` for good, with the group of its members - what lay in
    /// its scope is the session's purge's to have removed before, which goes through the scopes of
    /// the deleted own projects: a session is purged once it was deleted, its own project with it,
    /// or discarded as it was made, before anything was put there.
    async fn purge(&self, session: &Session) -> StoreResult<()> {
        let system = SecurityContext::system();
        let mut owns: Vec<Project> = self.live(session).await?.into_iter().collect();
        let deleted = self.0.store().list_deleted(&system, &Self::lying_in(session)).await?.items;
        owns.extend(deleted.into_iter().map(|Deleted { entity, .. }| entity));
        for own in owns {
            self.0.purge_for_good(own.id()).await?;
        }
        Ok(())
    }
}
