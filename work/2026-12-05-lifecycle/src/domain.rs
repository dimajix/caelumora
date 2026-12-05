//! The domain as far as the lifecycle needs it, standing in for `caelumora-domain`: scopes, the
//! kinds with the bounds they have there (`Within`, `Scoped`), and what lies in a holder
//! (`Holder`, `LiesIn`) - the one place that says it (issue 639, *Decided*).

use std::fmt;
use std::hash::Hash;
use std::sync::Arc;

pub type SessionId = u32;
pub type ChannelId = u32;
pub type ProjectId = u32;
pub type AgentId = u32;
pub type UserId = u32;

/// A name space something lies in, as `caelumora_domain::scope::Scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Global,
    User(UserId),
    Session(SessionId),
    Channel(SessionId, ChannelId),
    Project(ProjectId),
}

impl Scope {
    /// Whether `other` lies in this scope or within it: a session's holds its channels'.
    pub fn contains(&self, other: &Scope) -> bool {
        match (self, other) {
            (Scope::Global, _) => true,
            (Scope::Session(s), Scope::Channel(t, _)) => s == t,
            _ => self == other,
        }
    }
}

/// The mark of a deletion; what goes with something carries its mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removal(pub u32);

/// What a store answers, as `caelumora_domain::store::StoreError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    NotFound(&'static str),
    PermissionDenied(&'static str),
    Backend(String),
}

pub type StoreResult<T> = Result<T, StoreError>;

/// In whose name something is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctx {
    System,
    User(UserId),
}

/// No entity: what a kind lies in when it lies in none.
pub struct NoEntity;

/// A stored kind, as `caelumora_domain::store::Stored`, with what the store asks of it.
pub trait Stored: Clone + fmt::Debug + Send + Sync + 'static {
    const KIND: &'static str;
    type Id: Copy + Eq + Hash + fmt::Debug + Send + Sync + 'static;
    /// The entity it lies in, if any - a channel in its session.
    type Within;
    fn id(&self) -> Self::Id;
    /// Who owns it: who may delete, restore and purge it besides the system.
    fn owner(&self) -> Ctx;
}

/// A kind with a name in a scope, as `caelumora_domain::scope::Scoped`.
pub trait Scoped: Stored {
    fn scope(&self) -> Scope;
}

/// A condition on the documents of a kind, as `caelumora_domain::query::Filter`.
pub struct Filter<T>(Arc<dyn Fn(&T) -> bool + Send + Sync>);

impl<T> Filter<T> {
    pub fn new(condition: impl Fn(&T) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(condition))
    }

    pub fn meets(&self, document: &T) -> bool {
        (self.0)(document)
    }
}

impl<T: Scoped> Filter<T> {
    /// What lies in `scope` or within it.
    pub fn lying_within(scope: Scope) -> Self {
        Filter::new(move |document: &T| scope.contains(&document.scope()))
    }
}

/// A document that holds a scope - a session, a channel, a project -: what lies in it goes with
/// it.
pub trait Holder: Stored {
    /// The scope it holds.
    fn holds(&self) -> Scope;
}

/// A kind that lies in holders of kind `H`, found by a condition of its own.
pub trait LiesIn<H: Holder>: Stored + Sized {
    /// What of the kind lies in `holder`.
    fn lying_in(holder: &H) -> Filter<Self>;
}

/// Every kind with a scope lies in a holder by its scope - the one generic implementation, beside
/// which a kind without a scope says where it lies itself (`Session` in a `Project`).
impl<T: Scoped, H: Holder> LiesIn<H> for T {
    fn lying_in(holder: &H) -> Filter<T> {
        Filter::lying_within(holder.holds())
    }
}

/// A session: no scope of its own to lie in; it lies in a project, which can change.
#[derive(Debug, Clone)]
pub struct Session {
    pub id: SessionId,
    pub owner: UserId,
    pub project: ProjectId,
    pub channels: Vec<ChannelId>,
}

impl Stored for Session {
    const KIND: &'static str = "session";
    type Id = SessionId;
    type Within = NoEntity;
    fn id(&self) -> SessionId {
        self.id
    }
    fn owner(&self) -> Ctx {
        Ctx::User(self.owner)
    }
}

impl Holder for Session {
    fn holds(&self) -> Scope {
        Scope::Session(self.id)
    }
}

/// A session lies in the project it names: a value of its document, not a scope (T8).
impl LiesIn<Project> for Session {
    fn lying_in(project: &Project) -> Filter<Session> {
        let id = project.id;
        Filter::new(move |session: &Session| session.project == id)
    }
}

/// A channel: lies in its session (`Within = Session`), its name in its session's scope.
#[derive(Debug, Clone)]
pub struct Channel {
    pub id: ChannelId,
    pub session: SessionId,
    pub owner: UserId,
}

impl Stored for Channel {
    const KIND: &'static str = "channel";
    type Id = ChannelId;
    type Within = Session;
    fn id(&self) -> ChannelId {
        self.id
    }
    fn owner(&self) -> Ctx {
        Ctx::User(self.owner)
    }
}

impl Scoped for Channel {
    fn scope(&self) -> Scope {
        Scope::Session(self.session)
    }
}

impl Holder for Channel {
    fn holds(&self) -> Scope {
        Scope::Channel(self.session, self.id)
    }
}

/// A project: a shared one in the global scope or a user's, a session's own in its scope.
#[derive(Debug, Clone)]
pub struct Project {
    pub id: ProjectId,
    pub owner: UserId,
    pub scope: Scope,
}

impl Stored for Project {
    const KIND: &'static str = "project";
    type Id = ProjectId;
    type Within = NoEntity;
    fn id(&self) -> ProjectId {
        self.id
    }
    fn owner(&self) -> Ctx {
        Ctx::User(self.owner)
    }
}

impl Scoped for Project {
    fn scope(&self) -> Scope {
        self.scope
    }
}

impl Holder for Project {
    fn holds(&self) -> Scope {
        Scope::Project(self.id)
    }
}

/// The group of the participants of a holder, lying in its scope; one per holder.
#[derive(Debug, Clone)]
pub struct Group {
    pub of: Scope,
}

impl Group {
    /// The group of `holder`'s participants.
    pub fn of<H: Holder>(holder: &H) -> Self {
        Self { of: holder.holds() }
    }
}

impl Stored for Group {
    const KIND: &'static str = "group";
    type Id = Scope;
    type Within = NoEntity;
    fn id(&self) -> Scope {
        self.of
    }
    fn owner(&self) -> Ctx {
        Ctx::System
    }
}

impl Scoped for Group {
    fn scope(&self) -> Scope {
        self.of
    }
}

/// An agent, a member of the scope it lies in.
#[derive(Debug, Clone)]
pub struct Agent {
    pub id: AgentId,
    pub owner: UserId,
    pub scope: Scope,
}

impl Stored for Agent {
    const KIND: &'static str = "agent";
    type Id = AgentId;
    type Within = NoEntity;
    fn id(&self) -> AgentId {
        self.id
    }
    fn owner(&self) -> Ctx {
        Ctx::User(self.owner)
    }
}

impl Scoped for Agent {
    fn scope(&self) -> Scope {
        self.scope
    }
}
