//! The cascade of a holder, written once (issue 639, *Decided*), as `procedure::holder` would be:
//! generic over the holder, it asks the domain what lies in it and goes through the three
//! relations - what lies in its scopes (`ScopedEntities`), what lies within it apart from them (a
//! project's sessions, `Within`), and, by the holder's `Lifecycle`, its companions and what is
//! kept behind it.

use crate::companions::{OwnProject, ParticipantGroups};
use crate::domain::{
    Agent, Channel, Ctx, Group, Holder, LiesIn, Project, Removal, Scope, Scoped, Session,
    StoreError,
};
use crate::holders::ScopeHolders;
use crate::lifecycle::{Announced, KeptBehind, Lifecycle};
use crate::store::Store;
use async_trait::async_trait;
use futures::future::BoxFuture;
use std::future::Future;
use std::sync::Arc;

/// What the cascade fails with.
#[derive(Debug, PartialEq, Eq)]
pub enum CascadeError {
    Store(StoreError),
    /// What is left in the holder's scopes that the caller may not delete, counted.
    ScopeNotEmpty(Scope, usize),
}

impl From<StoreError> for CascadeError {
    fn from(error: StoreError) -> Self {
        CascadeError::Store(error)
    }
}

pub type CascadeResult<T> = Result<T, CascadeError>;

/// How to undo the steps done, the last first, as `procedure::Compensation`.
#[derive(Default)]
pub struct Compensation(Vec<BoxFuture<'static, CascadeResult<()>>>);

impl Compensation {
    pub fn record(&mut self, undo: impl Future<Output = CascadeResult<()>> + Send + 'static) {
        self.0.push(Box::pin(undo));
    }

    pub async fn undo(self) {
        for undo in self.0.into_iter().rev() {
            let _ = undo.await;
        }
    }
}

/// Carries `part` out with a compensation of its own, undone at once if it fails.
pub async fn all_or_nothing<T>(
    part: impl AsyncFnOnce(&mut Compensation) -> CascadeResult<T>,
) -> CascadeResult<T> {
    let mut log = Compensation::default();
    let done = part(&mut log).await;
    if done.is_err() {
        log.undo().await;
    }
    done
}

/// A kind that lies in scopes, as `ScopedEntities` goes through it: by the holder's scopes.
#[async_trait]
pub trait ScopedKind: Send + Sync {
    /// Deletes what lies in `scope` as far as `ctx` may; answers how many are left.
    async fn delete_lying_in(&self, ctx: Ctx, scope: Scope, removal: Removal) -> usize;
    /// Restores what lies in `scope` and carries `removal`, as far as `ctx` may.
    async fn restore_lying_in(&self, ctx: Ctx, scope: Scope, removal: Removal);
    /// Purges what lies in `scope` and is deleted, in the kernel's name.
    async fn purge_lying_in(&self, scope: Scope) -> CascadeResult<()>;
}

#[async_trait]
impl<T: Scoped<Within = crate::domain::NoEntity>> ScopedKind for Lifecycle<T> {
    async fn delete_lying_in(&self, ctx: Ctx, scope: Scope, removal: Removal) -> usize {
        let mut left = 0;
        for entity in self.store().list(&crate::domain::Filter::lying_within(scope)) {
            if self.delete(ctx, &entity, removal).await.is_err() {
                left += 1;
            }
        }
        left
    }

    async fn restore_lying_in(&self, ctx: Ctx, scope: Scope, removal: Removal) {
        let lying = crate::domain::Filter::lying_within(scope);
        for entity in self.store().list_deleted(Some(removal), &lying) {
            let _ = self.restore(ctx, entity.id()).await;
        }
    }

    async fn purge_lying_in(&self, scope: Scope) -> CascadeResult<()> {
        let lying = crate::domain::Filter::lying_within(scope);
        for entity in self.store().list_deleted(None, &lying) {
            self.purge(Ctx::System, entity.id()).await?;
        }
        Ok(())
    }
}

/// What lies within a holder apart from its scopes, and goes with it as a whole: a project's
/// sessions, each deleted whole or not at all.
#[async_trait]
pub trait Within<H: Holder>: Send + Sync {
    async fn delete_within(&self, kernel: &Kernel, ctx: Ctx, holder: &H, removal: Removal)
    -> usize;
    async fn restore_within(&self, kernel: &Kernel, ctx: Ctx, holder: &H, removal: Removal);
    async fn purge_within(&self, kernel: &Kernel, holder: &H) -> CascadeResult<()>;
}

/// The sessions of a project, found by the domain (`LiesIn<Project> for Session`), each by its own
/// cascade.
pub struct SessionsOf;

#[async_trait]
impl Within<Project> for SessionsOf {
    async fn delete_within(
        &self,
        kernel: &Kernel,
        ctx: Ctx,
        project: &Project,
        removal: Removal,
    ) -> usize {
        let mut left = 0;
        for session in kernel.sessions.store().list(&Session::lying_in(project)) {
            let deleted =
                all_or_nothing(async |log| delete(log, kernel, ctx, &session, removal).await);
            if !matches!(deleted.await, Ok(true)) {
                left += 1;
            }
        }
        left
    }

    async fn restore_within(&self, kernel: &Kernel, ctx: Ctx, project: &Project, removal: Removal) {
        let lying_in = Session::lying_in(project);
        for session in kernel.sessions.store().list_deleted(Some(removal), &lying_in) {
            let _ =
                all_or_nothing(async |log| restore::<Session>(log, kernel, ctx, session.id).await)
                    .await;
        }
    }

    async fn purge_within(&self, kernel: &Kernel, project: &Project) -> CascadeResult<()> {
        let lying_in = Session::lying_in(project);
        for session in kernel.sessions.store().list_deleted(None, &lying_in) {
            purge::<Session>(kernel, Ctx::System, session.id).await?;
        }
        Ok(())
    }
}

/// A holder the cascade goes through: its lifecycle as the kernel holds it, and what lies within
/// it apart from its scopes.
pub trait Cascaded: Holder {
    fn lifecycle(kernel: &Kernel) -> &Lifecycle<Self>;
    fn within(_kernel: &Kernel) -> Vec<&dyn Within<Self>> {
        Vec::new()
    }
}

impl Cascaded for Session {
    fn lifecycle(kernel: &Kernel) -> &Lifecycle<Session> {
        &kernel.sessions
    }
}

impl Cascaded for Channel {
    fn lifecycle(kernel: &Kernel) -> &Lifecycle<Channel> {
        &kernel.channels
    }
}

impl Cascaded for Project {
    fn lifecycle(kernel: &Kernel) -> &Lifecycle<Project> {
        &kernel.projects
    }
    fn within(_kernel: &Kernel) -> Vec<&dyn Within<Project>> {
        vec![&SessionsOf]
    }
}

/// The scopes `holder` holds: its own, and its companions' - a session's own project's.
async fn scopes<H: Cascaded>(kernel: &Kernel, holder: &H) -> CascadeResult<Vec<Scope>> {
    let mut scopes = vec![holder.holds()];
    for companion in H::lifecycle(kernel).companions() {
        scopes.extend(companion.holds(holder).await?);
    }
    Ok(scopes)
}

/// Deletes `holder` with what lies in it; refuses with `ScopeNotEmpty` what is left.
pub async fn delete<H: Cascaded>(
    log: &mut Compensation,
    kernel: &Kernel,
    ctx: Ctx,
    holder: &H,
    removal: Removal,
) -> CascadeResult<bool> {
    let lifecycle = H::lifecycle(kernel);
    if !lifecycle.delete(ctx, holder, removal).await? {
        return Ok(false);
    }
    {
        let (kernel, id) = (kernel.handle(), holder.id());
        log.record(async move {
            H::lifecycle(&kernel).restore(Ctx::System, id).await.map(drop)?;
            Ok(())
        });
    }
    let mut left = 0;
    for within in H::within(kernel) {
        left += within.delete_within(kernel, ctx, holder, removal).await;
    }
    for scope in scopes(kernel, holder).await? {
        for member in &kernel.scoped {
            left += member.delete_lying_in(ctx, scope, removal).await;
        }
    }
    if left > 0 {
        return Err(CascadeError::ScopeNotEmpty(holder.holds(), left));
    }
    Ok(true)
}

/// Restores `id` and what was deleted with it, as far as `ctx` may.
pub async fn restore<H: Cascaded>(
    log: &mut Compensation,
    kernel: &Kernel,
    ctx: Ctx,
    id: H::Id,
) -> CascadeResult<H> {
    let lifecycle = H::lifecycle(kernel);
    let (_, removal, _) = lifecycle.store().get_deleted(id)?;
    let holder = lifecycle.restore(ctx, id).await?;
    {
        let (kernel, restored) = (kernel.handle(), holder.clone());
        log.record(async move {
            H::lifecycle(&kernel).delete(Ctx::System, &restored, removal).await.map(drop)?;
            Ok(())
        });
    }
    for within in H::within(kernel) {
        within.restore_within(kernel, ctx, &holder, removal).await;
    }
    for scope in scopes(kernel, &holder).await? {
        for member in &kernel.scoped {
            member.restore_lying_in(ctx, scope, removal).await;
        }
    }
    Ok(holder)
}

/// Purges the deleted `id` with what lies in it.
pub async fn purge<H: Cascaded>(kernel: &Kernel, ctx: Ctx, id: H::Id) -> CascadeResult<bool> {
    let removing = async |holder: &H| {
        for within in H::within(kernel) {
            within.purge_within(kernel, holder).await.map_err(store_error)?;
        }
        for scope in scopes(kernel, holder).await.map_err(store_error)? {
            for member in &kernel.scoped {
                member.purge_lying_in(scope).await.map_err(store_error)?;
            }
        }
        Ok(())
    };
    Ok(H::lifecycle(kernel).purge_with(ctx, id, removing).await?)
}

fn store_error(error: CascadeError) -> StoreError {
    match error {
        CascadeError::Store(e) => e,
        CascadeError::ScopeNotEmpty(..) => StoreError::Backend("not empty".to_string()),
    }
}

/// The kernel as far as the cascade reaches it: the lifecycles, the members of scopes.
pub struct Kernel {
    pub announced: Arc<Announced>,
    pub sessions: Arc<Lifecycle<Session>>,
    pub channels: Arc<Lifecycle<Channel>>,
    pub projects: Arc<Lifecycle<Project>>,
    pub groups: Arc<Lifecycle<Group>>,
    pub agents: Arc<Lifecycle<Agent>>,
    pub scoped: Vec<Arc<dyn ScopedKind>>,
}

impl Kernel {
    /// The kernel with its lifecycles made as the builder would make them.
    pub fn new() -> Arc<Self> {
        let announced = Arc::new(Announced::default());
        let holders = Arc::new(ScopeHolders {
            sessions: Store::new(),
            channels: Store::new(),
            projects: Store::new(),
        });
        let groups = Arc::new(Lifecycle::new(&Store::new(), &announced));
        let participants = Arc::new(ParticipantGroups(Arc::clone(&groups)));
        let channels = Arc::new(
            Lifecycle::new(&holders.channels, &announced)
                .with_companion(Arc::clone(&participants) as _),
        );
        let projects = Arc::new(
            Lifecycle::new(&holders.projects, &announced)
                .with_companion(Arc::clone(&participants) as _),
        );
        let channels_behind: Arc<dyn KeptBehind<Session>> =
            Arc::<Lifecycle<Channel>>::clone(&channels);
        let sessions = Arc::new(
            Lifecycle::new(&holders.sessions, &announced)
                .keeping_behind(vec![channels_behind])
                .with_companion(participants)
                .with_companion(Arc::new(OwnProject(Arc::clone(&projects)))),
        );
        let agents = Arc::new(Lifecycle::new(&Store::new(), &announced).guarded(&holders));
        let scoped: Vec<Arc<dyn ScopedKind>> = vec![Arc::<Lifecycle<Agent>>::clone(&agents)];
        Arc::new(Self { announced, sessions, channels, projects, groups, agents, scoped })
    }

    /// The kernel as an undo holds it.
    fn handle(&self) -> Arc<Kernel> {
        Arc::new(Kernel {
            announced: Arc::clone(&self.announced),
            sessions: Arc::clone(&self.sessions),
            channels: Arc::clone(&self.channels),
            projects: Arc::clone(&self.projects),
            groups: Arc::clone(&self.groups),
            agents: Arc::clone(&self.agents),
            scoped: self.scoped.clone(),
        })
    }
}

/// What a channel lies in: its session (by its scope, the generic `LiesIn`), checked here so that
/// the prototype holds the bound with the channel as holder and as what lies in one.
pub fn channels_of(kernel: &Kernel, session: &Session) -> Vec<Channel> {
    kernel.channels.store().list(&<Channel as LiesIn<Session>>::lying_in(session))
}
