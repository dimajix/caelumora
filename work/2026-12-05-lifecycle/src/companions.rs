//! The companions (issue 639, *Decided*): the groups of participants lying in the scope of a
//! holder, and a session's own project - each a `Companion` of the holder's `Lifecycle`, in the
//! kernel's name, all or none.

use crate::domain::Channel;
use crate::domain::{Ctx, Group, Holder, LiesIn, Project, Removal, Scope, Session, StoreResult};
use crate::lifecycle::{Companion, KeptBehind, Lifecycle};
use async_trait::async_trait;
use std::sync::Arc;

/// The groups of the participants lying in a holder's scope - a session's own and its channels',
/// a channel's, a project's -, as one companion of every holder.
pub struct ParticipantGroups(pub Arc<Lifecycle<Group>>);

#[async_trait]
impl<H: Holder> Companion<H> for ParticipantGroups {
    async fn make(&self, holder: &H) -> StoreResult<()> {
        self.0.create(Ctx::System, &Group::of(holder)).await
    }

    async fn delete(&self, holder: &H, removal: Removal) -> StoreResult<()> {
        let mut deleted: Vec<Group> = Vec::new();
        for group in self.0.store().list(&<Group as LiesIn<H>>::lying_in(holder)) {
            if let Err(e) = self.0.delete(Ctx::System, &group, removal).await {
                for group in deleted.iter().rev() {
                    let _ = self.0.restore(Ctx::System, group.of).await;
                }
                return Err(e);
            }
            deleted.push(group);
        }
        Ok(())
    }

    async fn restore(&self, holder: &H, removal: Removal) -> StoreResult<()> {
        let lying_in = <Group as LiesIn<H>>::lying_in(holder);
        let mut restored = Vec::new();
        for group in self.0.store().list_deleted(Some(removal), &lying_in) {
            match self.0.restore(Ctx::System, group.of).await {
                Ok(group) => restored.push(group),
                Err(e) => {
                    for group in restored.iter().rev() {
                        let _ = self.0.delete(Ctx::System, group, removal).await;
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    async fn purge(&self, holder: &H) -> StoreResult<()> {
        self.0.purge_for_good(holder.holds()).await.map(drop)
    }
}

/// The id of the own project of `session`, as the prototype makes it.
pub fn own_project_id(session: &Session) -> u32 {
    session.id + 1000
}

/// A session's own project, with the group of its members (its own companion), as the session's
/// companion (issue 467, answer 10 of the architecture review).
pub struct OwnProject(pub Arc<Lifecycle<Project>>);

impl OwnProject {
    /// The own projects of `session`, live and deleted - what lies in its scope.
    fn of(&self, session: &Session) -> Vec<Project> {
        let lying_in = <Project as LiesIn<Session>>::lying_in(session);
        let mut own = self.0.store().list(&lying_in);
        own.extend(self.0.store().list_deleted(None, &lying_in));
        own
    }
}

#[async_trait]
impl Companion<Session> for OwnProject {
    async fn make(&self, session: &Session) -> StoreResult<()> {
        let own = Project {
            id: own_project_id(session),
            owner: session.owner,
            scope: Scope::Session(session.id),
        };
        self.0.create(Ctx::System, &own).await
    }

    async fn delete(&self, session: &Session, removal: Removal) -> StoreResult<()> {
        let lying_in = <Project as LiesIn<Session>>::lying_in(session);
        for own in self.0.store().list(&lying_in) {
            self.0.delete(Ctx::System, &own, removal).await?;
        }
        Ok(())
    }

    async fn restore(&self, session: &Session, removal: Removal) -> StoreResult<()> {
        let lying_in = <Project as LiesIn<Session>>::lying_in(session);
        for own in self.0.store().list_deleted(Some(removal), &lying_in) {
            self.0.restore(Ctx::System, own.id).await?;
        }
        Ok(())
    }

    async fn purge(&self, session: &Session) -> StoreResult<()> {
        for own in self.of(session) {
            self.0.purge_for_good(own.id).await?;
        }
        Ok(())
    }

    async fn holds(&self, session: &Session) -> StoreResult<Vec<Scope>> {
        Ok(self.of(session).iter().map(Holder::holds).collect())
    }
}

/// The channels of a session lie behind it: hidden with it, purged with it - each with what lies
/// behind it and its companions, by its own lifecycle.
#[async_trait]
impl KeptBehind<Session> for Lifecycle<Channel> {
    async fn remove_behind(&self, session: &Session) -> StoreResult<()> {
        let lying_in = <Channel as LiesIn<Session>>::lying_in(session);
        let mut channels = self.store().list(&lying_in);
        channels.extend(self.store().list_deleted(None, &lying_in));
        for channel in channels {
            self.purge_for_good(channel.id).await?;
        }
        Ok(())
    }
}
