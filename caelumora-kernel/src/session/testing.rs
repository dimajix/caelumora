//! What tests of the kernel need to build it as a binary does, and the fixtures the tests of
//! sessions, channels and the views share: one of each, for building a kernel, recording users,
//! storing and starting a session, and the views an actor of a running session navigates (issue
//! 315). The documents of a session, its channels and its users are the domain's
//! (`caelumora_domain::session::testing`, `channel::testing`, `user::testing`).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

pub use crate::testing::participant_runtime_in;

use crate::kernel::{ChannelRuntime, Kernel, ParticipantRuntime};
use crate::session::actor::user::ChannelWatch;
use crate::session::actor::Shown;
use crate::session::channel::{ChannelLoop, ThreadSpec};
use crate::session::procedure::participant::{LetGo, LetGoFromThread, TakeIn, TakeIntoThread};
use crate::session::procedure::{channel, persist as persist_new, thread, SessionAt};
use crate::session::{ChannelSpec, SessionError, SessionLoop};
use crate::testing::TestKernel;
use anyhow::{Error, Result};
use async_trait::async_trait;
use caelumora_api::component::NoParams;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::ActorId;
use caelumora_domain::actor::{ActorEvent, Rejection};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::testing::main_channel;
use caelumora_domain::channel::{Channel, ChannelId, HistoryAccess, ThreadId};
use caelumora_domain::config::{AppConfig, BackendConfig};
use caelumora_domain::digest::Digest;
use caelumora_domain::group::GroupId;
use caelumora_domain::lock::Key;
use caelumora_domain::message::{Message, MessageId};
use caelumora_domain::project::ProjectId;
use caelumora_domain::query::{FieldPath, Filter};
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{Grant, Subject};
use caelumora_domain::session::testing::make_session;
use caelumora_domain::session::Session;
use caelumora_domain::store::state::{ChainReader, Fold, PartKey, StateKey, StateKind};
use caelumora_domain::store::{EntityKind, Revision, StoreError, StoreResult};
use caelumora_domain::testing::eventually;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::workspace::WorkspaceId;
use caelumora_entity::compensation::CompensationLog;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_locks::testing::{SharedLocks, TestLocks};
use caelumora_locks::SessionLocks;
use caelumora_microkernel::Binding;
use caelumora_microkernel::{PluginBuilder, Reach, ServiceDecl, WiringError};
use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
use caelumora_security::Policies;
use caelumora_security::SecurityContext;
use caelumora_security::{AccessPolicy, Admission, Memberships, OwnershipPolicy};
use caelumora_store::directories::StoreDirectories;
use caelumora_store::documents::{Document, DocumentOf, DocumentStorage};
use caelumora_store::memory::MemoryStore;
use caelumora_store::testing::record_users;
use caelumora_store::Persistence;
use caelumora_store::{FoldedDocument, JournaledDocument, StateWrite};
use caelumora_store::{PersistenceBackend, Presence, StateStore};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time;
use uuid::Uuid;

/// A kernel under the ownership policy, which learns who belongs to a group from its store (issue
/// 23), with `rules` as the confidentiality policy beside it (issue 304) - what a test writes, it
/// writes through the kernel's stores, which check as the kernel does.
pub fn owned_kernel(rules: ConfidentialityRules) -> Arc<Kernel> {
    owned_kernel_under(Arc::new(rules))
}

/// As `owned_kernel`, with `confidentiality` as the confidentiality policy: a test's own, for what
/// the kernel decides by it (issue 516).
pub fn owned_kernel_under(confidentiality: Arc<dyn ConfidentialityPolicy>) -> Arc<Kernel> {
    let memory = Arc::new(MemoryStore::new());
    let (store, memberships) =
        owned_stores(Arc::<MemoryStore>::clone(&memory), memory, confidentiality);
    TestKernel { store, memberships, ..Default::default() }.build()
}

/// The stores of the entities in `entities` and of the states in `states` under the ownership
/// policy, with `confidentiality` beside it, and the memberships the policy learns who belongs to a
/// group from, bound to what the groups of the stores tell (`TestKernel::memberships`): for a
/// kernel that checks as `owned_kernel`'s does, which a test names more of - the plugins of the
/// platform and of the agent side it runs with, what it writes before.
pub fn owned_stores(
    entities: Arc<dyn PersistenceBackend>,
    states: Arc<dyn PersistenceBackend>,
    confidentiality: Arc<dyn ConfidentialityPolicy>,
) -> (Persistence, Binding<dyn Memberships>) {
    let memberships = Binding::default();
    let access_policy: Arc<dyn AccessPolicy> =
        Arc::new(OwnershipPolicy::with_memberships(Arc::new(memberships.clone())));
    let policies = Policies::new(access_policy, confidentiality);
    let store = Persistence::new(entities, states, policies).expect("its states are kept");
    (store, memberships)
}

/// A kernel under no policy: everything is allowed (`TestKernel`).
pub fn test_kernel() -> Arc<Kernel> {
    TestKernel::default().build()
}

/// The runtime of the participant `actor` on `kernel`, in `channel` of `session`, which
/// runs in no session and is never attached - for tests that give the actor the policy, the
/// rules, the session and the channel of their own (issues 371, 374), acting in its own name
/// without roles (issue 516): its views read nothing elsewhere, its questions have nobody to be
/// put to, and it has no workspace.
pub fn detached_participant_in(
    kernel: Arc<Kernel>,
    session: Session,
    channel: Channel,
    actor: ActorId,
) -> ParticipantRuntime {
    ChannelRuntime::outside_a_session(kernel, session, channel).new_participant_runtime(actor)
}

/// Creates and starts `session` with its main channel.
pub async fn create(
    kernel: &Kernel,
    ctx: &SecurityContext,
    session: Session,
) -> Result<Arc<SessionLoop>> {
    let channels = vec![main_channel(&session)];
    kernel.create_session(ctx, session, channels).await
}

/// Stores `session` with `channels` on behalf of `ctx` as the kernel stores a brand-new one
/// (`session::procedure::persist`) - with a project of its own, each announced as it is made -,
/// without starting it: the session as stored, and `channels` then as stored, too. The channels
/// keep the participants they name, without their joins in their histories (the domain's
/// `channel::testing::founded`).
pub async fn persist(
    kernel: &Kernel,
    ctx: &SecurityContext,
    session: Session,
    channels: &mut [Channel],
) -> Session {
    // In a project of its own, made with it.
    let mut session = Session { project: ProjectId::new(), ..session };
    let storing = persist_new(kernel, ctx, &mut session, channels);
    storing.await.expect("the session is stored");
    session
}

/// Stores the session `session` runs as lying in the shared project `project`, shared with its
/// participants for reading, or with `None`, its own project lifted, in a new project of its own,
/// in the system's name, asking nothing: for a test whose case begins so. The project it left
/// stays shared with its participants.
pub async fn lay_in(kernel: &Kernel, session: &SessionLoop, project: Option<ProjectId>) {
    let system = SecurityContext::system();
    let controller = session.controller();
    let to = match project {
        Some(project) => {
            let participants = Subject::Group(GroupId::of_session(session.id()));
            let projects = kernel.project_manager();
            let shared = projects.controller(&system, project).await.expect("the project is there");
            let sharing = shared.share(&system, participants, Grant::Read);
            sharing.await.expect("the project is shared");
            project
        }
        None => {
            let owns = kernel.session_manager().own_projects();
            owns.make_anew(&controller.load()).await.expect("an own project is made").id
        }
    };
    let held = TestLocks::default();
    let locks = held.holding(Key::Session(session.id()));
    let locked = locks.locked(Key::Session(session.id())).expect("held");
    controller.set_project(&locked, &system, to).await.expect("the session lies there");
}

/// Has `session`, which runs, hold `workspace`, stored and held by its loop
/// (`SessionAt::set_workspace`) in the system's name, asking nothing: for a test whose case begins
/// so.
pub async fn hold_workspace(session: &Arc<SessionLoop>, workspace: WorkspaceId) {
    let held = TestLocks::default();
    let locks = held.holding(Key::Session(session.id()));
    let locked = locks.locked(Key::Session(session.id())).expect("held");
    let running = SessionAt::Running(Arc::clone(session));
    let system = SecurityContext::system();
    let attaching = running.set_workspace(&locked, &system, Some(workspace));
    let attached = attaching.await.expect("the workspace is attached");
    // Kept: nothing takes it back.
    CompensationLog::default().keep("attaching a workspace", attached);
}

/// A running session owned by a user who takes part in it, with that
/// user's context and a second user of the session.
pub async fn running_session_of_a_user(
    kernel: &Kernel,
) -> (Arc<SessionLoop>, SecurityContext, ActorId) {
    let (owner, other) = (make_user("owner"), make_user("other"));
    let (owner_id, other_id) = (ActorId::User(owner.id), ActorId::User(other.id));
    let mut session = make_session("with-users", owner.id);
    session.participants = record_users(kernel.entity_stores(), &[&owner, &other]).await;
    let ctx = SecurityContext::new(owner_id);
    let session_loop = create(kernel, &ctx, session).await.expect("the session starts");
    (session_loop, ctx, other_id)
}

pub fn spec(name: &str, participants: Vec<ActorId>) -> ChannelSpec {
    ChannelSpec { participants, ..ChannelSpec::new(name) }
}

/// The message and the reason of the next `EventRejected` `events` show: why the channel did not
/// let in what their user sent (issue 304).
pub async fn rejection(events: &mut ChannelWatch) -> (Option<MessageId>, Rejection) {
    time::timeout(Duration::from_secs(5), async {
        loop {
            if let ActorEvent::EventRejected { message, reason, .. } =
                events.recv().await.expect("the channel is running").event
            {
                return (message, reason);
            }
        }
    })
    .await
    .expect("the channel tells why it did not let it in")
}

/// Whether `watch` shows within `within` that a run of its user's actor ended (`Shown::Ended`,
/// issue 386).
pub async fn ended(watch: &mut ChannelWatch, within: Duration) -> bool {
    time::timeout(within, async { while !matches!(watch.next().await, Ok(Shown::Ended)) {} })
        .await
        .is_ok()
}

/// The history of `channel` once it holds at least `count` messages.
pub async fn history_of(channel: &ChannelLoop, count: usize) -> Vec<Message> {
    let reached = async || Some(channel.history().await).filter(|history| history.len() >= count);
    eventually(Duration::from_secs(5), &format!("{count} messages in the history"), reached).await
}

/// A kernel whose entities are kept in memory, and whose documents of `kind` fail to be replaced -
/// marked deleted, restored or changed - once `passing` is set to how many may pass first: counted
/// down past zero, it never fails again. For tests of what an operation sets back when a step of it
/// cannot be stored.
pub fn failing_kernel(kind: EntityKind) -> (Arc<Kernel>, Arc<AtomicUsize>) {
    failing_kernel_configured(kind, AppConfig::default())
}

/// The kernel `failing_kernel` makes, built with `config` - with the storages of workspaces a test
/// makes one in, say.
pub fn failing_kernel_configured(
    kind: EntityKind,
    config: AppConfig,
) -> (Arc<Kernel>, Arc<AtomicUsize>) {
    let (store, passing) = failing_store(kind);
    (TestKernel { store, config, ..Default::default() }.build(), passing)
}

/// The stores of `failing_kernel`, whose entities are kept in memory, and whose documents of `kind`
/// fail to be replaced once the counter answered is set to how many may pass first.
pub fn failing_store(kind: EntityKind) -> (Persistence, Arc<AtomicUsize>) {
    let passing = Arc::new(AtomicUsize::new(usize::MAX));
    let entities =
        Arc::new(FailingBackend { inner: MemoryStore::new(), kind, passing: Arc::clone(&passing) });
    let store =
        Persistence::new(entities, Arc::new(MemoryStore::new()), Policies::permitting_all())
            .unwrap();
    (store, passing)
}

/// A kernel whose stores another process shares (issue 554), as `SharedStore` makes them.
pub fn shared_kernel() -> (Arc<Kernel>, Arc<SharedLocks>) {
    let (kernel, locks) = shared_test_kernel();
    (kernel.build(), locks)
}

/// The `TestKernel` `shared_kernel` builds, with what holds its sessions.
pub fn shared_test_kernel() -> (TestKernel, Arc<SharedLocks>) {
    let shared = SharedStore::default();
    let mut config = AppConfig::default();
    SharedStore::configure(&mut config);
    let beside = shared.clone();
    let platform = vec![Arc::new(beside) as _];
    (TestKernel { config, platform, ..Default::default() }, Arc::clone(&shared.locks))
}

/// The type of the backends `SharedStore` brings, which a configuration names as its entity store.
const SHARED: &str = "shared";

/// What makes the stores of a test kernel behave as the home store does, as a plugin: another
/// process shares them (issue 554), their holds of sessions `locks` - what tests tell them the
/// other holds, and what they held and let go of -, and they tell where they keep what lies in a
/// scope (`HomeLikeDirectories`, issue 577). Its backends are made beside the entity store a
/// configuration names `shared` (`configure`), as those of `home` are (issue 657).
#[derive(Debug, Default, Clone)]
pub struct SharedStore {
    /// What holds the sessions, which the test tells what the other process holds.
    pub locks: Arc<SharedLocks>,
}

impl SharedStore {
    /// Names `shared` the entity store of `config`, so that the kernel makes the backends of a
    /// `SharedStore` beside it. `shared` names no store: a test gives its stores apart
    /// (`TestKernel::store`), and a kernel built from such a configuration is refused.
    pub fn configure(config: &mut AppConfig) {
        config.persistence.entity_store = BackendConfig::new(SHARED, json!({}));
    }
}

impl caelumora_microkernel::Plugin for SharedStore {
    fn name(&self) -> &'static str {
        "shared_store"
    }

    /// Registers the service `shared_store`, which brings its backends.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let backends = Arc::new(self.clone());
        let reach = Reach::SERVICES;
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn BackendFactories<dyn SessionLocks>>(
                    Arc::<SharedStore>::clone(&backends),
                    reach,
                )
                .offers::<dyn BackendFactories<dyn StoreDirectories>>(backends, reach),
        )
    }
}

impl BackendFactories<dyn SessionLocks> for SharedStore {
    fn register(&self, backends: &mut Backends<dyn SessionLocks>) -> Result<(), RegisteredTwice> {
        let locks = Arc::clone(&self.locks);
        backends.register(SHARED, move |_, _: NoParams, _| Ok(Arc::<SharedLocks>::clone(&locks)))
    }
}

impl BackendFactories<dyn StoreDirectories> for SharedStore {
    fn register(
        &self,
        backends: &mut Backends<dyn StoreDirectories>,
    ) -> Result<(), RegisteredTwice> {
        backends.register(SHARED, |_, _: NoParams, _| Ok(Arc::new(HomeLikeDirectories)))
    }
}

/// Where the stores of a `SharedStore` keep what lies in a scope, as the home store tells it:
/// below `/data`, a session in `sessions/<id>`, a channel in `channels/<id>` of its session's.
#[derive(Debug)]
struct HomeLikeDirectories;

#[async_trait]
impl StoreDirectories for HomeLikeDirectories {
    fn data_dir(&self) -> &Path {
        Path::new("/data")
    }

    async fn directory_of(&self, scope: &Scope) -> StoreResult<PathBuf> {
        let sessions = self.data_dir().join("sessions");
        Ok(match scope {
            Scope::SessionScope { session_id } => sessions.join(session_id.to_string()),
            Scope::ChannelScope { session_id, channel_id } => {
                sessions.join(format!("{session_id}/channels/{channel_id}"))
            }
            _ => self.data_dir().to_path_buf(),
        })
    }
}

/// A backend of the entities in memory whose documents of `kind` are not
/// replaced - marked deleted, restored or changed - once, after as many
/// as `passing` let through: counted down past zero, never again.
#[derive(Debug)]
struct FailingBackend {
    inner: MemoryStore,
    kind: EntityKind,
    passing: Arc<AtomicUsize>,
}

impl PersistenceBackend for FailingBackend {
    fn documents(
        &self,
        kind: EntityKind,
        document_of: DocumentOf,
    ) -> StoreResult<Arc<dyn DocumentStorage>> {
        let documents = self.inner.documents(kind, document_of)?;
        if kind != self.kind {
            return Ok(documents);
        }
        Ok(Arc::new(FailingDocuments { inner: documents, passing: Arc::clone(&self.passing) }))
    }

    fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>> {
        Err(StoreError::Backend("the entities alone".to_string()))
    }
}

#[derive(Debug)]
struct FailingDocuments {
    inner: Arc<dyn DocumentStorage>,
    passing: Arc<AtomicUsize>,
}

#[async_trait]
impl DocumentStorage for FailingDocuments {
    async fn get(&self, id: Uuid) -> StoreResult<Option<Value>> {
        self.inner.get(id).await
    }
    async fn scan(
        &self,
        filter: Option<&Filter<FieldPath>>,
        admission: Option<&Admission>,
        presence: Presence,
        after: Option<Uuid>,
        limit: usize,
    ) -> StoreResult<Vec<(Uuid, Value)>> {
        self.inner.scan(filter, admission, presence, after, limit).await
    }
    async fn named(&self, name: &ScopedName) -> StoreResult<Option<Value>> {
        self.inner.named(name).await
    }
    async fn insert(&self, document: Document) -> StoreResult<()> {
        self.inner.insert(document).await
    }
    async fn replace(&self, document: Document, read: Revision) -> StoreResult<()> {
        if self.passing.fetch_sub(1, Ordering::SeqCst) == 0 {
            return Err(StoreError::Backend("failing".to_string()));
        }
        self.inner.replace(document, read).await
    }
    async fn remove(&self, id: Uuid, read: Revision) -> StoreResult<bool> {
        self.inner.remove(id, read).await
    }
}

/// A store of the states over `store` whose writes fail while it is told to fail (`fail`): for
/// tests of what a step sets back when what it records of a channel's state cannot be stored - as a
/// kernel's store of the states, too (`PersistenceBackend`).
#[derive(Debug)]
pub struct FailingStates {
    store: Arc<MemoryStore>,
    failing: AtomicBool,
}

impl FailingStates {
    /// The store of the states over `store`, failing nothing yet.
    pub fn over(store: &Arc<MemoryStore>) -> Arc<Self> {
        Arc::new(Self { store: Arc::clone(store), failing: AtomicBool::new(false) })
    }

    /// Lets its writes fail from now on, or no longer.
    pub fn fail(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }
}

impl PersistenceBackend for FailingStates {
    fn documents(
        &self,
        kind: EntityKind,
        document_of: DocumentOf,
    ) -> StoreResult<Arc<dyn DocumentStorage>> {
        self.store.documents(kind, document_of)
    }

    fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>> {
        Ok(self)
    }
}

#[async_trait]
impl StateStore for FailingStates {
    async fn document(
        &self,
        kind: StateKind,
        key: StateKey,
    ) -> StoreResult<Option<JournaledDocument>> {
        self.store.document(kind, key).await
    }

    async fn write(&self, kind: StateKind, key: StateKey, write: StateWrite) -> StoreResult<()> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(StoreError::Backend("the store fails".to_string()));
        }
        self.store.write(kind, key, write).await
    }

    fn chain(&self, chain: PartKey) -> Box<dyn ChainReader + '_> {
        self.store.chain(chain)
    }

    async fn kept(
        &self,
        part: PartKey,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        self.store.kept(part, digests).await
    }

    async fn items(
        &self,
        chain: PartKey,
        about: Option<&[MessageId]>,
    ) -> StoreResult<Vec<(Position, Value)>> {
        self.store.items(chain, about).await
    }

    async fn items_before(
        &self,
        chain: PartKey,
        range: Range<Position>,
        filter: Option<&Filter<FieldPath>>,
        limit: usize,
    ) -> StoreResult<Vec<(Position, Value)>> {
        self.store.items_before(chain, range, filter, limit).await
    }

    async fn folded(&self, chain: PartKey) -> StoreResult<Option<FoldedDocument>> {
        self.store.folded(chain).await
    }

    async fn refold(&self, chain: PartKey, fold: &dyn Fold) -> StoreResult<()> {
        self.store.refold(chain, fold).await
    }

    async fn under_way(&self, kind: StateKind) -> StoreResult<Vec<ChannelId>> {
        self.store.under_way(kind).await
    }

    async fn delete_channel(&self, channel: ChannelId) -> StoreResult<()> {
        self.store.delete_channel(channel).await
    }

    async fn delete_held_by(&self, holder: ActorId) -> StoreResult<()> {
        self.store.delete_held_by(holder).await
    }
}

/// What the tests do with a session's participants, channels and threads as the entry points do:
/// each a procedure of `session::procedure::participant`, `channel` or `thread`, under the verb
/// the entry points ask for, failing as the building blocks fail (`SessionError::untyped`) - or,
/// creating or restoring a channel, as it does not run afterwards.
impl SessionLoop {
    /// Takes `participant` in on behalf of `context`, as `TakeIn::added` does.
    ///
    /// # Errors
    /// As `TakeIn::added`.
    pub async fn add_participant(
        &self,
        context: &SecurityContext,
        participant: ActorId,
        into: Option<(ChannelId, HistoryAccess)>,
    ) -> Result<()> {
        let adding = TakeIn::added(context, self.id(), participant, into);
        self.procedures().run(adding).await.map_err(SessionError::untyped)
    }

    /// Takes `participant` in by their own act, as `TakeIn::joining` does.
    ///
    /// # Errors
    /// As `TakeIn::joining`.
    pub async fn join(
        &self,
        context: &SecurityContext,
        participant: ActorId,
        into: Option<ChannelId>,
    ) -> Result<()> {
        let joining = TakeIn::joining(context, self.id(), participant, into);
        self.procedures().run(joining).await.map_err(SessionError::untyped)
    }

    /// Lets `participant` go from the session on behalf of `context`, as `LetGo::removed` does.
    ///
    /// # Errors
    /// As `LetGo::removed`.
    pub async fn remove_participant(
        &self,
        context: &SecurityContext,
        participant: ActorId,
    ) -> Result<()> {
        let removing = LetGo::removed(context, self.id(), participant, None);
        self.procedures().run(removing).await.map_err(SessionError::untyped)
    }

    /// Takes `participant` out of the session by their own act, as `LetGo::leaving` does.
    ///
    /// # Errors
    /// As `LetGo::leaving`.
    pub async fn leave(&self, context: &SecurityContext, participant: ActorId) -> Result<()> {
        let leaving = LetGo::leaving(context, self.id(), participant, None);
        self.procedures().run(leaving).await.map_err(SessionError::untyped)
    }

    /// Creates the channel `spec` asks for on behalf of `context`, as `channel::Create` does.
    ///
    /// # Errors
    /// As `channel::Create`; or if the channel does not run in the session afterwards.
    pub async fn create_channel(
        &self,
        context: &SecurityContext,
        spec: ChannelSpec,
    ) -> Result<Arc<ChannelLoop>> {
        let creating = channel::Create::new(context, self.id(), spec);
        let id = self.procedures().run(creating).await.map_err(SessionError::untyped)?;
        self.channel(id).ok_or_else(|| Error::msg("the channel does not run"))
    }

    /// Deletes channel `id` on behalf of `context`, as `channel::Delete` does.
    ///
    /// # Errors
    /// As `channel::Delete`.
    pub async fn delete_channel(&self, context: &SecurityContext, id: ChannelId) -> Result<bool> {
        let deleting = channel::Delete::new(context, self.id(), id);
        self.procedures().run(deleting).await.map_err(SessionError::untyped)
    }

    /// Restores the deleted channel `id` on behalf of `context`, as `channel::Restore` does.
    ///
    /// # Errors
    /// As `channel::Restore`; or if the channel does not run in the session afterwards.
    pub async fn restore_channel(
        &self,
        context: &SecurityContext,
        id: ChannelId,
    ) -> Result<Arc<ChannelLoop>> {
        let restoring = channel::Restore::new(context, self.id(), id);
        self.procedures().run(restoring).await.map_err(SessionError::untyped)?;
        self.channel(id).ok_or_else(|| Error::msg("the channel does not run"))
    }

    /// Opens a thread of `channel` as `spec` says on behalf of `context`, as `thread::Open` does.
    ///
    /// # Errors
    /// As `thread::Open`.
    pub async fn open_thread(
        &self,
        context: &SecurityContext,
        channel: ChannelId,
        spec: ThreadSpec,
    ) -> Result<ThreadId> {
        let opening = thread::Open::new(context, self.id(), channel, spec);
        self.procedures().run(opening).await.map_err(SessionError::untyped)
    }

    /// Takes `participant` into `thread` of `channel` on behalf of `context`, who may change the
    /// channel, as `TakeIntoThread::added` does.
    ///
    /// # Errors
    /// As `TakeIntoThread`.
    pub async fn take_into_thread(
        &self,
        context: &SecurityContext,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Result<()> {
        let taking_in = TakeIntoThread::added(context, self.id(), channel, thread, participant);
        self.procedures().run(taking_in).await.map_err(SessionError::untyped)
    }

    /// Lets `participant` go from `thread` of `channel` on behalf of `context`, who may change the
    /// channel, as `LetGoFromThread::removed` does.
    ///
    /// # Errors
    /// As `LetGoFromThread`.
    pub async fn let_go_from_thread(
        &self,
        context: &SecurityContext,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Result<()> {
        let letting_go = LetGoFromThread::removed(context, self.id(), channel, thread, participant);
        self.procedures().run(letting_go).await.map_err(SessionError::untyped)
    }

    /// Takes `participant` - whom `context` acts for, or their own agent - into `thread` of
    /// `channel` by their own act, as `TakeIntoThread::joining` does.
    ///
    /// # Errors
    /// As `TakeIntoThread`.
    pub async fn join_thread(
        &self,
        context: &SecurityContext,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Result<()> {
        let joining = TakeIntoThread::joining(context, self.id(), channel, thread, participant);
        self.procedures().run(joining).await.map_err(SessionError::untyped)
    }

    /// Takes `participant` - whom `context` acts for, or their own agent - out of `thread` of
    /// `channel` by their own act, as `LetGoFromThread::leaving` does.
    ///
    /// # Errors
    /// As `LetGoFromThread`.
    pub async fn leave_thread(
        &self,
        context: &SecurityContext,
        channel: ChannelId,
        thread: ThreadId,
        participant: ActorId,
    ) -> Result<()> {
        let leaving = LetGoFromThread::leaving(context, self.id(), channel, thread, participant);
        self.procedures().run(leaving).await.map_err(SessionError::untyped)
    }
}
