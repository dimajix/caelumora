//! The holders of scopes - sessions, channels, projects -: whether one is there for whoever puts
//! something into its scope, as `caelumora_kernel::scoped::ScopeHolders`.

use crate::domain::{Channel, Ctx, Project, Scope, Session, StoreError, StoreResult};
use crate::lifecycle::ScopeGuard;
use crate::store::Store;
use async_trait::async_trait;
use std::sync::Arc;

pub struct ScopeHolders {
    pub sessions: Arc<Store<Session>>,
    pub channels: Arc<Store<Channel>>,
    pub projects: Arc<Store<Project>>,
}

#[async_trait]
impl ScopeGuard for ScopeHolders {
    async fn require(&self, _ctx: Ctx, scope: &Scope) -> StoreResult<()> {
        match *scope {
            Scope::Session(session) => self.sessions.get(session).map(drop),
            Scope::Channel(session, channel) => {
                if self.channels.get(channel)?.session != session {
                    return Err(StoreError::NotFound("channel"));
                }
                self.sessions.get(session).map(drop)
            }
            Scope::Project(project) => self.projects.get(project).map(drop),
            Scope::Global | Scope::User(_) => Ok(()),
        }
    }
}
