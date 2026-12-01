//! The stores (issues 93, 323, 517): the entities of every kind behind one checked interface
//! (`EntityStore`), opened from a backend (`Persistence`), and the state, the histories and the
//! transcripts of what runs (`StateStore`). A stored entity is deleted by a mark (`Removal`, issue
//! 164), which the store hands out with what was deleted (`Deleted`). What an entity is to be
//! stored and how a store fails (`caelumora_domain::store`), and what a query of a list asks
//! (`caelumora_domain::query`), are the domain's.

pub(crate) mod access;
pub mod directories;
pub mod documents;
pub mod history;
pub mod kept_chain;
pub mod memberships;
pub mod memory;
pub mod sessions;
mod states;
#[cfg(any(test, feature = "test-support"))]
pub mod suite;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod transcript;

use crate::documents::{CheckedStore, Document, DocumentOf, DocumentStorage};
use crate::history::{Histories, HistoryStore};
use crate::memory::MemoryStore;
use crate::transcript::{TranscriptStore, Transcripts};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentChannelState, AgentId, Personality};
use caelumora_domain::chain::Position;
use caelumora_domain::channel::{Channel, ChannelId, ChannelState};
use caelumora_domain::component::ComponentBundle;
use caelumora_domain::digest::Digest;
use caelumora_domain::group::Group;
use caelumora_domain::message::MessageId;
use caelumora_domain::project::Project;
use caelumora_domain::query::{FieldPath, Filter, Page, Query};
use caelumora_domain::removal::{Removal, RemovalId};
use caelumora_domain::session::Session;
use caelumora_domain::store::state::{
    AddedNodes, ChainReader, Fold, FoldedItem, State, StateKey, StateKind,
};
use caelumora_domain::store::{EntityKind, StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_domain::template::SessionTemplate;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::user::{User, UserChannelState, UserId, UserProfile};
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::workspace::Workspace;
use caelumora_security::{Policies, SecurityContext, Verb};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Debug;
use std::future::Future;
use std::ops::Range;
use std::ptr;
use std::sync::Arc;
use std::sync::{Mutex, PoisonError};

/// Which of a kind's entities an operation of a store is about (issue 459): those there, or those
/// deleted - kept marked so that it can be told later that they were there, who deleted them and
/// when (issue 164) -, whichever deletion or with one (issue 478). Reading the deleted is asked by
/// a verb of its own (`Presence::verb`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Present,
    Deleted,
    /// Those deleted with the deletion of this id: what went with it (issue 469).
    DeletedWith(RemovalId),
}

impl Presence {
    /// Whether `value` is among them, by its mark (`StoreRecord::deleted`).
    pub(crate) fn holds<T: Stored>(self, value: &T) -> bool {
        self.holds_mark(value.record().deleted().map(|removal| removal.id))
    }

    /// Whether a document with the mark of the deletion `removal_id` - `None` if it is there - is
    /// among them: what a storage compares the marks of its documents with
    /// (`Document::removal_id`).
    pub(crate) fn holds_mark(self, removal_id: Option<RemovalId>) -> bool {
        removal_id.is_some() == self.marked()
            && self.removal_id().is_none_or(|id| removal_id == Some(id))
    }

    /// Whether they carry the mark of a deletion, whichever: what a storage that compares the mark
    /// in parts compares first, and `removal_id` next.
    pub fn marked(self) -> bool {
        self != Self::Present
    }

    /// The deletion whose mark they carry, if they are those of one.
    pub fn removal_id(self) -> Option<RemovalId> {
        match self {
            Self::DeletedWith(id) => Some(id),
            Self::Present | Self::Deleted => None,
        }
    }

    /// What reading one of them asks: `Get`, or `ReadDeleted`.
    pub(crate) fn verb(self) -> Verb {
        match self {
            Self::Present => Verb::Get,
            Self::Deleted | Self::DeletedWith(_) => Verb::ReadDeleted,
        }
    }
}

/// Something deleted as the store hands it out (issues 164, 472): the entity as it is stored, and
/// the mark it is sure to carry - which deletion, who and when -, and so what went with it (issues
/// 469, 478).
/// The entity carries the mark as well, as it is stored; `removal` is the one to read, which
/// needs no check.
#[derive(Debug, Clone, PartialEq)]
pub struct Deleted<T> {
    pub entity: T,
    pub removal: Removal,
}

impl<T: Stored> Deleted<T> {
    /// `entity` as deleted, if it carries the mark.
    pub(crate) fn of(entity: T) -> Option<Self> {
        let removal = entity.record().deleted()?.clone();
        Some(Self { entity, removal })
    }
}

/// The entities of one kind (issues 93, 323): every kind has the same
/// operations, checked the same way (`access`), and is kept by a
/// store of its own. `create` refuses an entity that exists (`Conflict`),
/// `update` one that does not (`NotFound`); `delete` says whether there was
/// one to delete. What has a name unique of its kind in its scope
/// (`Stored::unique_name`, issue 250) is created, renamed and restored only
/// under a name no other one of its kind that is not deleted has there,
/// also one the caller may not read (`NameTaken`), and is found by it
/// (`find_by_name`) - `NotFound` for a kind without one.
///
/// Deleting marks (issue 164): `delete` sets the mark it is given - which deletion, who, when - and
/// keeps the entity. A deletion makes its mark once and gives it to everything that goes with what
/// it deletes (issue 469); the mark names the caller, another only if the caller is the system
/// (`Validation`). What is marked is not there for `get`, `list`, `update` and `delete`, also not
/// for the system, and its id is not free for `create`; nothing new or changed may carry the mark
/// (`Validation`). What was deleted is reached by operations of its own: `get_deleted` and
/// `list_deleted` read it (`ReadDeleted`), each with its mark (`Deleted`), and `list_deleted_with`
/// what was deleted with one deletion (issue 478); `restore` takes the mark away (`Restore`) and
/// returns what it restored, and `purge` removes what was deleted for good (`Purge`) - only what is
/// marked, so that a purge never takes what was restored. Where something lies behind an entity - a
/// workspace's place, an artifact's content -, its purge is begun first (`begin_purge`): from then
/// on no restoring takes it back, while what lies behind it is removed before `purge` (issue 492).
/// Such a purge goes through `EntityStore::purge_behind`, which keeps that order.
///
/// Every write is judged on the revision that was read (issue 492), and writes the one after it:
/// `create` a new entity, which carries the first, as the one after it (issue 500); `update`
/// writes `value` in place of the revision it carries, and `Outdated` says that it is no longer
/// the stored one - the caller reads again and changes again. A copy never stored is so never
/// written in place of one created meanwhile. `delete`, `restore` and `purge` read what they
/// write themselves, and do so again if it was changed meanwhile; no caller sees that.
#[async_trait]
pub trait EntityStore<T: Stored>: Debug + Send + Sync {
    /// Stores the new entity `value` as the revision after the one it carries; `value` then
    /// carries the one it was written as.
    async fn create(&self, ctx: &SecurityContext, value: &mut T) -> StoreResult<()>;
    async fn get(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T>;
    /// Changes the entity into `value`, which carries the revision it was read at, noted as changed
    /// now (`Stored::touch`) - also when it is then not written; `value` then carries the revision
    /// it was written as. `Outdated` if it is no longer the stored one.
    async fn update(&self, ctx: &SecurityContext, value: &mut T) -> StoreResult<()>;
    async fn delete(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        removal: &Removal,
    ) -> StoreResult<bool>;
    async fn list(&self, ctx: &SecurityContext, query: &Query<T::Field>) -> StoreResult<Page<T>>;
    async fn restore(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<T>;
    /// Begins the purge of the deleted entity `id`, asked as `purge` asks: it says so from then
    /// on (`StoreRecord::purging`), and `restore` refuses it, so that what lies behind it can be
    /// removed before `purge` removes it - and again, if that failed, by a purge begun once more.
    /// Answers the entity with its purge begun; `None` if there is nothing deleted the caller could
    /// see.
    async fn begin_purge(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<Option<T>>;
    async fn purge(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<bool>;
    async fn get_deleted(&self, ctx: &SecurityContext, id: T::Id) -> StoreResult<Deleted<T>>;
    async fn list_deleted(
        &self,
        ctx: &SecurityContext,
        query: &Query<T::Field>,
    ) -> StoreResult<Page<Deleted<T>>>;
    /// Those meeting `query` that were deleted with the deletion `removal_id` - that carry its
    /// mark -, read as `list_deleted` reads.
    async fn list_deleted_with(
        &self,
        ctx: &SecurityContext,
        removal_id: RemovalId,
        query: &Query<T::Field>,
    ) -> StoreResult<Page<T>>;
    /// The one of `name`, in exactly that scope, among what the caller may
    /// read (issue 178).
    async fn find_by_name(&self, ctx: &SecurityContext, name: &ScopedName) -> StoreResult<T>;
}

impl<T: Stored> dyn EntityStore<T> + '_ {
    /// Changes entity `id` on behalf of `ctx` as `change` says (issue 492): read as `ctx` reaches
    /// it, handed to `change`, which answers what it makes of it and the entity changed, and
    /// written on the revision it was read at - which is where the permission is asked; written
    /// meanwhile elsewhere, read again and changed once more. Answers what `change` answered, and
    /// the entity as written.
    ///
    /// `change` is given the entity and gives it back, rather than changing it in place, so that
    /// it may ask what it needs of others, asynchronously, as it changes it.
    ///
    /// # Errors
    /// What reading, `change` or writing fails with; nothing is written then.
    pub async fn change<R, E, F>(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        mut change: impl FnMut(T) -> F + Send,
    ) -> Result<(R, T), E>
    where
        E: From<StoreError>,
        F: Future<Output = Result<(R, T), E>> + Send,
    {
        loop {
            let read = self.get(ctx, id.clone()).await?;
            let (answer, mut changed) = change(read).await?;
            if self.update(ctx, &mut changed).await.written()?.is_some() {
                return Ok((answer, changed));
            }
        }
    }

    /// Purges the deleted entity `id` on behalf of `ctx`, what lies behind it first: its purge
    /// begun (`EntityStore::begin_purge`), so that no restoring takes it back while that goes
    /// (issue 492), then `remove_behind` given the entity, then the entity. The one order of every
    /// purge of what has something behind it (issue 497); each caller answers in its own errors.
    /// `false` if there was nothing deleted the caller could see.
    ///
    /// # Errors
    /// What `remove_behind` reports, or whatever the store reports; if it fails once the purge is
    /// begun, the entity stays deleted, its purge begun, so that the next purge tries again.
    pub async fn purge_behind<E: From<StoreError>>(
        &self,
        ctx: &SecurityContext,
        id: T::Id,
        remove_behind: impl AsyncFnOnce(&T) -> Result<(), E>,
    ) -> Result<bool, E> {
        let Some(entity) = self.begin_purge(ctx, id.clone()).await? else { return Ok(false) };
        remove_behind(&entity).await?;
        Ok(self.purge(ctx, id).await?)
    }
}

/// The stores of the entities (issue 323), one per kind of the kernel, which the kernel is given
/// and hands to the managers that keep each kind. A plugin's kinds are not among them: it asks the
/// builder for their stores itself (`KernelBuilder::entity_store`).
#[derive(Debug, Clone)]
pub struct EntityStores {
    pub workspaces: Arc<dyn EntityStore<Workspace>>,
    pub groups: Arc<dyn EntityStore<Group>>,
    pub projects: Arc<dyn EntityStore<Project>>,
    pub session_templates: Arc<dyn EntityStore<SessionTemplate>>,
    pub user_profiles: Arc<dyn EntityStore<UserProfile>>,
    pub personalities: Arc<dyn EntityStore<Personality>>,
    pub users: Arc<dyn EntityStore<User>>,
    pub agents: Arc<dyn EntityStore<Agent>>,
    pub channels: Arc<dyn EntityStore<Channel>>,
    pub sessions: Arc<dyn EntityStore<Session>>,
    pub component_bundles: Arc<dyn EntityStore<ComponentBundle>>,
}

impl EntityStores {
    /// The stores of the kernel's kinds in `persistence`, every access checked by `policies`.
    ///
    /// # Errors
    /// If one cannot be opened.
    pub fn open(persistence: &Persistence, policies: &Policies) -> StoreResult<Self> {
        Ok(Self {
            workspaces: persistence.entity_store(policies)?,
            groups: persistence.entity_store(policies)?,
            projects: persistence.entity_store(policies)?,
            session_templates: persistence.entity_store(policies)?,
            user_profiles: persistence.entity_store(policies)?,
            personalities: persistence.entity_store(policies)?,
            users: persistence.entity_store(policies)?,
            agents: persistence.entity_store(policies)?,
            channels: persistence.entity_store(policies)?,
            sessions: persistence.entity_store(policies)?,
            component_bundles: persistence.entity_store(policies)?,
        })
    }
}

/// A backend of the stores (issues 446, 448) - the memory, the JSON files -:
/// where they keep what they keep, without asking anything - the documents
/// of every kind (`DocumentStorage`), the states and the histories and
/// transcripts they hold. It offers each store by a method of its own and is
/// none of them, so that a backend that keeps only the one part refuses the
/// other. The checks are the `Persistence`'s, which is made of a backend of
/// the entities and a backend of the states, and checks a store by the policies it is opened by.
#[async_trait]
pub trait PersistenceBackend: Debug + Send + Sync {
    /// The storage of the documents of `kind`, opened once - asked again,
    /// the same one, so that whoever writes a kind writes one storage.
    /// `document_of` tells a document of the kind as a storage that keeps
    /// bodies alone reads it back.
    ///
    /// # Errors
    /// If the storage cannot be opened, or the backend keeps no entities.
    fn documents(
        &self,
        kind: EntityKind,
        document_of: DocumentOf,
    ) -> StoreResult<Arc<dyn DocumentStorage>>;

    /// The store of the states - the backend itself, if it is one.
    ///
    /// # Errors
    /// If it cannot be opened, or the backend keeps no states.
    fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>>;

    /// The read side of the histories the states hold (issue 379), which
    /// reads what the state store of the same backend writes.
    ///
    /// # Errors
    /// As `state_store`.
    fn history_store(self: Arc<Self>) -> StoreResult<Arc<dyn HistoryStore>>;

    /// The read side of the agents' transcripts the states hold (issue
    /// 380), which reads what the state store of the same backend writes.
    ///
    /// # Errors
    /// As `state_store`.
    fn transcript_store(self: Arc<Self>) -> StoreResult<Arc<dyn TranscriptStore>>;

    /// Makes the backend ready to be used (issue 447): once, at start, after every plugin
    /// registered - so after the kinds of the kernel and of the plugins were opened -, and before
    /// anything reads or writes. A database connects here, applies its migrations and makes what
    /// the kinds opened need, so that what is wrong with it fails the start; a kind opened later is
    /// the backend's to make ready when it is first used. Nothing, unless a backend says otherwise.
    ///
    /// # Errors
    /// If the backend cannot be made ready.
    async fn open(&self) -> StoreResult<()> {
        Ok(())
    }
}

/// The stores (issues 323, 446, 448, 449): of the entities of every kind and of the states, over
/// the backend of the entities and the backend of the states - one, or two. It holds no policies:
/// the store of a kind is checked by the policies whoever opens it gives, the same way for every
/// backend (`CheckedStore`) - the kernel's by its own. It refuses a kind whose name another kind
/// has already, since the name is what a kind is kept, asked about and announced by (`EntityKind`).
/// The three state stores are taken from the backend of the states when it is made, together, since
/// they read what one another writes.
#[derive(Debug, Clone)]
pub struct Persistence {
    /// What the entities are kept in.
    entities: Arc<dyn PersistenceBackend>,
    /// What the states are kept in - the same as the entities, or another.
    states: Arc<dyn PersistenceBackend>,
    state_store: Arc<dyn StateStore>,
    history_store: Arc<dyn HistoryStore>,
    transcript_store: Arc<dyn TranscriptStore>,
    /// The type of each kind opened, by its name.
    kinds: Arc<Mutex<HashMap<EntityKind, TypeKey>>>,
}

impl Persistence {
    /// The stores of the entities in `entities` and of the states in `states`.
    ///
    /// # Errors
    /// If `states` keeps no states, or its state stores cannot be opened.
    pub fn new(
        entities: Arc<dyn PersistenceBackend>,
        states: Arc<dyn PersistenceBackend>,
    ) -> StoreResult<Self> {
        Ok(Self {
            state_store: Arc::clone(&states).state_store()?,
            history_store: Arc::clone(&states).history_store()?,
            transcript_store: Arc::clone(&states).transcript_store()?,
            entities,
            states,
            kinds: Default::default(),
        })
    }

    /// The stores of the entities and of the states, both in `backend`.
    ///
    /// # Errors
    /// As `new`.
    pub fn over(backend: Arc<dyn PersistenceBackend>) -> StoreResult<Self> {
        Self::new(Arc::clone(&backend), backend)
    }

    /// Stores in memory, the entities and the states in one - for tests and throwaway setups.
    /// Unlike `over`, it cannot fail: the memory store is the state store itself, read by the read
    /// sides over its core.
    pub fn in_memory() -> Self {
        let memory = Arc::new(MemoryStore::new());
        Self {
            entities: Arc::<MemoryStore>::clone(&memory),
            states: Arc::<MemoryStore>::clone(&memory),
            state_store: Arc::<MemoryStore>::clone(&memory),
            history_store: Arc::new(Histories::over(Arc::<MemoryStore>::clone(&memory))),
            transcript_store: Arc::new(Transcripts::over(memory)),
            kinds: Default::default(),
        }
    }

    /// Makes its backends ready to be used (`PersistenceBackend::open`):
    /// once, at start, after every kind was opened - the backend of the
    /// states first, then that of the entities, if it is another instance.
    ///
    /// # Errors
    /// If a backend cannot be made ready.
    pub async fn open(&self) -> StoreResult<()> {
        self.states.open().await?;
        if !ptr::addr_eq(Arc::as_ptr(&self.entities), Arc::as_ptr(&self.states)) {
            self.entities.open().await?;
        }
        Ok(())
    }

    /// The store of the states.
    pub fn state_store(&self) -> Arc<dyn StateStore> {
        Arc::clone(&self.state_store)
    }

    /// The read side of the histories the states hold (issue 379), kept
    /// where the states are.
    pub fn history_store(&self) -> Arc<dyn HistoryStore> {
        Arc::clone(&self.history_store)
    }

    /// The read side of the agents' transcripts the states hold (issue
    /// 380), kept where the states are.
    pub fn transcript_store(&self) -> Arc<dyn TranscriptStore> {
        Arc::clone(&self.transcript_store)
    }

    /// The store of the kind `T`, every access checked by `policies`: over the one storage of the
    /// kind its backend keeps, whoever opens it, and by whichever policies.
    ///
    /// # Errors
    /// `StoreError::Conflict` if another kind has the name of `T`; whatever opening its storage
    /// fails with.
    pub fn entity_store<T: Stored>(
        &self,
        policies: &Policies,
    ) -> StoreResult<Arc<dyn EntityStore<T>>> {
        let kind = TypeKey::of::<T>();
        {
            let mut kinds = self.kinds.lock().unwrap_or_else(PoisonError::into_inner);
            let named = *kinds.entry(T::KIND).or_insert(kind);
            if named.id != kind.id {
                return Err(StoreError::Conflict(format!(
                    "the kinds {} and {} are both named '{}'",
                    named.name(),
                    kind.name(),
                    T::KIND
                )));
            }
        }
        let storage = self.entities.documents(T::KIND, Document::read::<T>)?;
        Ok(Arc::new(CheckedStore::<T>::new(storage, policies)))
    }
}

/// The runtime state (issue 193), as a backend keeps it (issue 657): every state of a kind under
/// its key (`StateKind`, `StateKey`) - its document, journaled, the chains it holds apart and what
/// is folded of them as they are written, its values kept by digest -, and the index of the work
/// under way. It knows no kind of state: what a state holds, and how it is written and loaded, the
/// state declares (`State`), and the typed methods on `dyn StateStore` read and write it by that,
/// the same for every backend (`get`, `put`). A put takes the state mutably, writes what it added
/// in one `write`, and on `Ok` has marked it stored (`Journaled::mark_stored`); on `Err` nothing is
/// marked: the changes stay pending, and the next put includes them - writing what is there already
/// again changes nothing. So what is pending is never what a store has.
///
/// Every state has exactly one writer, and its puts never overlap (issue 215): a store may keep
/// only what changed since the state was last stored, which is known of the one instance that
/// stored it, not of another. Two writers of one state, even one after the other, would store the
/// changes of the one onto what the other stored.
///
/// Until every backend keeps the states by their declaration (`declared`), one that does not
/// implements the methods of each kind instead, and its methods of the core fail - but
/// `under_way`, `delete_channel` and `delete_held_by`, which every backend answers.
#[async_trait]
pub trait StateStore: Debug + Sync + Send {
    /// Whether it keeps the states by their declaration, by the methods of the core; not, unless a
    /// backend says so.
    fn declared(&self) -> bool {
        false
    }

    /// The document of the state `key` of `kind` as stored: its snapshot and the changes journaled
    /// after it, oldest first; `None` if none is.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn document(
        &self,
        _kind: StateKind,
        _key: StateKey,
    ) -> StoreResult<Option<StoredDocument>> {
        Err(kept_by_kind())
    }

    /// Writes what a put of the state `key` of `kind` brings (`StateWrite`): its parts' additions,
    /// then its document, with whether it has work under way - in one transaction where the backend
    /// has them, else in that order, so that a document never names what is not written. A node, an
    /// item or a value kept there already is written again without effect. Where no document of the
    /// state is stored, what a crash left of its parts is gone before - and not read until then.
    ///
    /// # Errors
    /// If it cannot be written, or a chain's nodes do not fit what is kept of it.
    async fn write(&self, _kind: StateKind, _key: StateKey, _write: StateWrite) -> StoreResult<()> {
        Err(kept_by_kind())
    }

    /// What is kept of the chain `chain` of the state `key` of `kind`; an empty chain if nothing
    /// is.
    ///
    /// # Errors
    /// If the backend keeps no chains.
    fn chain(
        &self,
        _kind: StateKind,
        _key: StateKey,
        _chain: &'static str,
    ) -> StoreResult<Box<dyn ChainReader + '_>> {
        Err(kept_by_kind())
    }

    /// The values of the part `part` of the state `key` of `kind` with the digests `digests`,
    /// those kept.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn kept(
        &self,
        _kind: StateKind,
        _key: StateKey,
        _part: &'static str,
        _digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        Err(kept_by_kind())
    }

    /// The items folded of the chain `chain` of the state `key` of `kind` about one of `about`,
    /// every one for `None`, in the order of their positions.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn items(
        &self,
        _kind: StateKind,
        _key: StateKey,
        _chain: &'static str,
        _about: Option<&[MessageId]>,
    ) -> StoreResult<Vec<(Position, Value)>> {
        Err(kept_by_kind())
    }

    /// The items folded of the chain `chain` of the state `key` of `kind` at the positions `range`
    /// holds, newest first, those that meet `filter` as far as the backend judges it - every one,
    /// if it judges none -, at most `limit`: what a page reads in batches until it is filled.
    ///
    /// # Errors
    /// If what is kept cannot be read, or `Validation` if `filter` cannot judge an item.
    async fn items_before(
        &self,
        _kind: StateKind,
        _key: StateKey,
        _chain: &'static str,
        _range: Range<Position>,
        _filter: Option<&Filter<FieldPath>>,
        _limit: usize,
    ) -> StoreResult<Vec<(Position, Value)>> {
        Err(kept_by_kind())
    }

    /// The document folded of the chain `chain` of the state `key` of `kind`, with up to where it
    /// is folded; `None` if nothing is.
    ///
    /// # Errors
    /// If what is kept cannot be read.
    async fn folded(
        &self,
        _kind: StateKind,
        _key: StateKey,
        _chain: &'static str,
    ) -> StoreResult<Option<FoldedDocument>> {
        Err(kept_by_kind())
    }

    /// Folds the chain `chain` of the state `key` of `kind` anew by `fold`, from every node kept,
    /// and puts that in place of everything folded of it (`HistoryStore::rebuild`): in one
    /// transaction, or under one lock, so that no put comes between the reading and the writing.
    ///
    /// # Errors
    /// If it cannot be read or written, or `Backend` if a node is not of the chain's kind.
    async fn refold(
        &self,
        _kind: StateKind,
        _key: StateKey,
        _chain: &'static str,
        _fold: &dyn Fold,
    ) -> StoreResult<()> {
        Err(kept_by_kind())
    }

    /// The channels in which a state of `kind` stored has work under way
    /// (`State::has_work_under_way`, issue 388), each once, in no particular order: what a restart
    /// starts again. Read from the index, without loading a state.
    ///
    /// # Errors
    /// If the index cannot be read.
    async fn under_way(&self, kind: StateKind) -> StoreResult<Vec<ChannelId>>;

    /// Deletes the states of a channel that no longer exists: its own and that of everyone held in
    /// it, with their parts. Nothing to delete is not an error (issue 09).
    ///
    /// # Errors
    /// If they cannot be deleted.
    async fn delete_channel(&self, channel: ChannelId) -> StoreResult<()>;

    /// Deletes the states `holder` holds in every channel, with their parts - those of an agent
    /// purged for good (issue 164). Nothing to delete is not an error.
    ///
    /// # Errors
    /// If they cannot be deleted; `Backend` for a holder that is no agent, until the backend keeps
    /// the states by their declaration.
    async fn delete_held_by(&self, holder: ActorId) -> StoreResult<()>;

    /// An agent in a channel, of either kind (issue 206); `None` if never stored.
    async fn get_agent_channel_state(
        &self,
        _agent_id: AgentId,
        _channel_id: ChannelId,
    ) -> StoreResult<Option<AgentChannelState>> {
        Err(kept_by_declaration())
    }

    /// Stores the agent's state in the channel, and keeps the index of the work under way with it
    /// (issue 388).
    async fn put_agent_channel_state(
        &self,
        _agent_id: AgentId,
        _channel_id: ChannelId,
        _state: &mut AgentChannelState,
    ) -> StoreResult<()> {
        Err(kept_by_declaration())
    }

    /// A channel's own state; `None` if never stored.
    async fn get_channel_state(&self, _channel_id: ChannelId) -> StoreResult<Option<ChannelState>> {
        Err(kept_by_declaration())
    }

    async fn put_channel_state(
        &self,
        _channel_id: ChannelId,
        _state: &mut ChannelState,
    ) -> StoreResult<()> {
        Err(kept_by_declaration())
    }

    /// A user in a channel (issue 404): up to where they read it; `None` if never stored.
    async fn get_user_channel_state(
        &self,
        _user_id: UserId,
        _channel_id: ChannelId,
    ) -> StoreResult<Option<UserChannelState>> {
        Err(kept_by_declaration())
    }

    async fn put_user_channel_state(
        &self,
        _user_id: UserId,
        _channel_id: ChannelId,
        _state: &mut UserChannelState,
    ) -> StoreResult<()> {
        Err(kept_by_declaration())
    }
}

/// What a backend that keeps the states by their kinds answers a method of the core with.
fn kept_by_kind() -> StoreError {
    StoreError::Backend("the backend keeps the states by their kinds, not by the core".to_string())
}

/// What a backend that keeps the states by their declaration answers a method of a kind with.
fn kept_by_declaration() -> StoreError {
    StoreError::Backend("the backend keeps the states by their declaration".to_string())
}

/// A state's document as a backend keeps it (`StateStore::document`): the state as it was last
/// written whole, and what changed since, each a put's changes (`Journaled::changes`) as written.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDocument {
    /// The state as it was last written whole.
    pub snapshot: Value,
    /// What changed since, oldest first: each line the changes of one put, as written.
    pub journal: Vec<Value>,
}

/// The document folded of a chain as a backend keeps it (`StateStore::folded`), with the position
/// after the last node folded (`end`), which the store sets, not a `Fold`.
#[derive(Debug, Clone, PartialEq)]
pub struct FoldedDocument {
    /// The document, as written.
    pub document: Value,
    /// Up to where the chain is folded.
    pub end: Position,
}

/// What one put of a state writes (`StateStore::write`), its parts by their names in the order the
/// state declares them.
#[derive(Debug, Clone, PartialEq)]
pub struct StateWrite {
    /// The state whole, as it is written: what a backend keeps as its snapshot.
    pub document: Value,
    /// What changed since it was stored, as it is written: what a backend keeps as a line of its
    /// journal, if it keeps one. A backend keeps the one or the other.
    pub changes: Value,
    /// Whether it has work under way (`State::has_work_under_way`).
    pub under_way: bool,
    /// The values each part kept by digest added.
    pub kept: Vec<(&'static str, Vec<(Digest, Value)>)>,
    /// The nodes each chain added, and its head.
    pub chains: Vec<(&'static str, AddedNodes)>,
    /// What each chain folded of the nodes new to the store (`Fold`).
    pub folded: Vec<(&'static str, FoldedWrite)>,
}

/// What a put writes of what a chain folds (`Fold`): the items it changed or added, and the chain's
/// document with up to where the chain is folded then - the position after the last node folded,
/// which the store keeps, so that what a crash left unfolded is folded later.
#[derive(Debug, Clone, PartialEq)]
pub struct FoldedWrite {
    /// The items changed or added.
    pub items: Vec<FoldedItem>,
    /// The chain's document, and up to where it is folded.
    pub document: FoldedDocument,
}

/// What a caller does with the states of every kind (issue 657), told by `State`.
impl dyn StateStore + '_ {
    /// The state of kind `S` stored under `key`; `None` if none is.
    ///
    /// # Errors
    /// What reading it fails with.
    pub async fn get<S: State + per_kind::PerKind>(&self, key: S::Key) -> StoreResult<Option<S>> {
        match self.declared() {
            true => states::get(self, key).await,
            false => S::get_from(self, key).await,
        }
    }

    /// Stores `state` under `key` and, once all of it is written, marks it stored.
    ///
    /// # Errors
    /// What writing it fails with; nothing is marked then, and the next put writes it again.
    pub async fn put<S: State + per_kind::PerKind>(
        &self,
        key: S::Key,
        state: &mut S,
    ) -> StoreResult<()> {
        match self.declared() {
            true => states::put(self, key, state).await,
            false => S::put_into(self, key, state).await,
        }
    }
}

/// Until every backend keeps the states by their declaration (issue 657): the methods of each kind
/// of state the typed methods of `StateStore` are answered by in a backend that does not.
mod per_kind {
    use super::StateStore;
    use async_trait::async_trait;
    use caelumora_domain::agent::{AgentChannelState, AgentId};
    use caelumora_domain::channel::{ChannelId, ChannelState};
    use caelumora_domain::store::state::State;
    use caelumora_domain::store::StoreResult;
    use caelumora_domain::user::{UserChannelState, UserId};

    /// A kind of state by the methods of its own the store has for it.
    #[async_trait]
    pub trait PerKind: State + Sized {
        async fn get_from(store: &dyn StateStore, key: Self::Key) -> StoreResult<Option<Self>>;
        async fn put_into(
            store: &dyn StateStore,
            key: Self::Key,
            state: &mut Self,
        ) -> StoreResult<()>;
    }

    #[async_trait]
    impl PerKind for ChannelState {
        async fn get_from(store: &dyn StateStore, key: ChannelId) -> StoreResult<Option<Self>> {
            store.get_channel_state(key).await
        }

        async fn put_into(
            store: &dyn StateStore,
            key: ChannelId,
            state: &mut Self,
        ) -> StoreResult<()> {
            store.put_channel_state(key, state).await
        }
    }

    #[async_trait]
    impl PerKind for AgentChannelState {
        async fn get_from(
            store: &dyn StateStore,
            (agent, channel): (AgentId, ChannelId),
        ) -> StoreResult<Option<Self>> {
            store.get_agent_channel_state(agent, channel).await
        }

        async fn put_into(
            store: &dyn StateStore,
            (agent, channel): (AgentId, ChannelId),
            state: &mut Self,
        ) -> StoreResult<()> {
            store.put_agent_channel_state(agent, channel, state).await
        }
    }

    #[async_trait]
    impl PerKind for UserChannelState {
        async fn get_from(
            store: &dyn StateStore,
            (user, channel): (UserId, ChannelId),
        ) -> StoreResult<Option<Self>> {
            store.get_user_channel_state(user, channel).await
        }

        async fn put_into(
            store: &dyn StateStore,
            (user, channel): (UserId, ChannelId),
            state: &mut Self,
        ) -> StoreResult<()> {
            store.put_user_channel_state(user, channel, state).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryStore;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::define_id;
    use caelumora_domain::query::NoField;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::security::{Secured, SecurityAttributes};
    use caelumora_domain::session::testing::bare_session;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::{NoEntity, StoreRecord};
    use caelumora_domain::value::name::Name;
    use caelumora_security::{OwnershipPolicy, SecurityContext};
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Serialize};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// The store notes when an entity was changed as it writes it - and leaves what is stored as it
    /// was where it refuses the write.
    #[tokio::test]
    async fn an_entity_written_is_noted_as_changed_then() {
        let stores = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all());
        let sessions = &stores.unwrap().sessions;
        let system = SecurityContext::system();
        let long_ago = DateTime::<Utc>::UNIX_EPOCH;
        let mut session = Session { updated_at: long_ago, ..bare_session(SessionId::new()) };
        sessions.create(&system, &mut session).await.unwrap();
        let mut outdated = session.clone();

        sessions.update(&system, &mut session).await.unwrap();
        assert!(session.updated_at > long_ago, "noted as changed now");
        let stored = sessions.get(&system, session.id).await.unwrap();
        assert_eq!(stored.updated_at, session.updated_at, "as stored");

        let refused = sessions.update(&system, &mut outdated).await;
        assert!(matches!(refused, Err(StoreError::Outdated { .. })), "{refused:?}");
        let after = sessions.get(&system, session.id).await.unwrap();
        assert_eq!(after.updated_at, session.updated_at, "not by a write it refused");
    }

    /// A change of an entity written meanwhile elsewhere is made again on the entity as stored,
    /// and overwrites nothing (issue 492).
    #[tokio::test]
    async fn a_change_written_meanwhile_elsewhere_is_made_again() {
        let stores = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all());
        let sessions = &stores.unwrap().sessions;
        let system = &SecurityContext::system();
        let mut session = bare_session(SessionId::new());
        sessions.create(system, &mut session).await.unwrap();
        let tries = &AtomicUsize::new(0);

        let (tried, changed) = sessions
            .change(system, session.id, |mut read: Session| async move {
                let tried = tries.fetch_add(1, Ordering::SeqCst) + 1;
                if tried == 1 {
                    let mut elsewhere = read.clone();
                    elsewhere.name = Name::new("elsewhere")?;
                    sessions.update(system, &mut elsewhere).await?;
                }
                read.name = Name::new(format!("{} and here", read.name))?;
                Ok::<_, StoreError>((tried, read))
            })
            .await
            .unwrap();

        assert_eq!(tried, 2, "made again once it was written meanwhile");
        assert_eq!(changed.name.to_string(), "elsewhere and here", "on what was written");
        let stored = sessions.get(system, session.id).await.unwrap();
        assert_eq!(stored.name, changed.name, "as stored");

        let refused = sessions
            .change(system, session.id, |_: Session| async {
                Err::<((), Session), _>(StoreError::Validation("refused".to_string()))
            })
            .await;
        assert!(matches!(refused, Err(StoreError::Validation(_))), "{refused:?}");
        let after = sessions.get(system, session.id).await.unwrap();
        assert_eq!(after.record.revision(), stored.record.revision(), "nothing written");
    }

    #[tokio::test]
    async fn list_sessions_works() {
        let mut session1 =
            Session { name: Name::new("session1").unwrap(), ..bare_session(SessionId::new()) };
        let mut session2 =
            Session { name: Name::new("session2").unwrap(), ..bare_session(SessionId::new()) };
        let store = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .sessions;
        let ctx = SecurityContext::default();

        store.create(&ctx, &mut session1).await.unwrap();
        store.create(&ctx, &mut session2).await.unwrap();

        let sessions = store.list(&ctx, &Query::all()).await.map(|page| page.items).unwrap();
        assert_eq!(sessions.len(), 2);
        assert!(sessions.iter().any(|s| s.id == session1.id));
        assert!(sessions.iter().any(|s| s.id == session2.id));
    }

    define_id!(NoteId);

    /// A kind of a plugin's (issue 323).
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Note {
        id: NoteId,
        security_attributes: SecurityAttributes,
        /// What the store keeps of it beside its content.
        #[serde(flatten)]
        record: StoreRecord,
    }

    impl Secured for Note {
        fn security_attributes(&self) -> &SecurityAttributes {
            &self.security_attributes
        }
    }

    impl Stored for Note {
        const KIND: EntityKind = EntityKind::new("note");
        type Id = NoteId;
        type Within = NoEntity;
        type Field = NoField;

        fn id(&self) -> NoteId {
            self.id
        }

        fn address(&self) -> NoteId {
            self.id()
        }

        fn record(&self) -> &StoreRecord {
            &self.record
        }

        fn record_mut(&mut self) -> &mut StoreRecord {
            &mut self.record
        }
    }

    /// A new note of the system's.
    fn new_note() -> Note {
        Note {
            id: NoteId::new(),
            security_attributes: SecurityAttributes::systems(),
            record: StoreRecord::default(),
        }
    }

    /// What a caller of `EntityStore::purge_behind` answers in: its own errors beside the store's.
    #[derive(Debug)]
    enum Behind {
        Unremovable,
        Store(
            #[expect(dead_code, reason = "shown by `Debug` alone, when a test fails")] StoreError,
        ),
    }

    impl From<StoreError> for Behind {
        fn from(error: StoreError) -> Self {
            Self::Store(error)
        }
    }

    /// Issue 497: a purge with something behind it removes that between beginning the purge and
    /// purging; if removing fails, the caller's error comes back as it was given, and the entity
    /// stays deleted, its purge begun, so that no restoring takes it back.
    #[tokio::test]
    async fn what_lies_behind_goes_between_beginning_the_purge_and_purging() {
        let notes = Persistence::in_memory()
            .entity_store::<Note>(&Policies::permitting_all())
            .expect("the store of notes opens");
        let system = SecurityContext::system();
        let mut note = new_note();
        notes.create(&system, &mut note).await.unwrap();
        let removed = Mutex::new(Vec::new());
        let remove = async |behind: &Note| {
            removed.lock().unwrap().push(behind.id);
            Ok::<_, Behind>(())
        };

        assert!(!notes.purge_behind(&system, note.id, remove).await.unwrap());
        assert!(removed.lock().unwrap().is_empty(), "nothing removed for what is not deleted");

        notes.delete(&system, note.id, &Removal::now(ActorId::System)).await.unwrap();
        let failed = notes.purge_behind(&system, note.id, async |_| Err(Behind::Unremovable)).await;
        assert!(matches!(failed, Err(Behind::Unremovable)), "the caller's error: {failed:?}");
        let left = notes.get_deleted(&system, note.id).await.expect("still deleted");
        assert!(left.entity.record().purging(), "its purge begun");
        assert!(notes.restore(&system, note.id).await.is_err(), "not to be restored");

        let remove = async |behind: &Note| {
            assert!(behind.record().purging(), "removed once its purge is begun");
            removed.lock().unwrap().push(behind.id);
            Ok::<_, Behind>(())
        };
        assert!(notes.purge_behind(&system, note.id, remove).await.unwrap());
        assert_eq!(*removed.lock().unwrap(), vec![note.id], "what lies behind it, removed");
        let gone = notes.get_deleted(&system, note.id).await;
        assert!(matches!(gone, Err(StoreError::NotFound { .. })), "purged: {gone:?}");
    }

    /// A kind named as the kernel's groups are.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    struct Impostor(Note);

    impl Secured for Impostor {
        fn security_attributes(&self) -> &SecurityAttributes {
            &self.0.security_attributes
        }
    }

    impl Stored for Impostor {
        const KIND: EntityKind = Group::KIND;
        type Id = NoteId;
        type Within = NoEntity;
        type Field = NoField;

        fn id(&self) -> NoteId {
            self.0.id
        }

        fn address(&self) -> NoteId {
            self.id()
        }

        fn record(&self) -> &StoreRecord {
            self.0.record()
        }

        fn record_mut(&mut self) -> &mut StoreRecord {
            self.0.record_mut()
        }
    }

    /// A kind is kept in one storage of its backend however it is opened, by whichever policies
    /// (issue 449), and no two kinds share a name.
    #[tokio::test]
    async fn a_kind_is_kept_in_one_storage_however_it_is_opened_and_no_two_kinds_of_one_name() {
        let memory = Arc::new(MemoryStore::new());
        let backend = Persistence::over(Arc::<MemoryStore>::clone(&memory)).unwrap();
        let notes = backend.entity_store::<Note>(&Policies::permitting_all()).unwrap();
        let mut note = new_note();
        notes.create(&SecurityContext::system(), &mut note).await.unwrap();
        let owners = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let again = backend.entity_store::<Note>(&owners).unwrap();
        assert!(
            again.get(&SecurityContext::system(), note.id).await.is_ok(),
            "the same storage, opened again by other policies"
        );
        EntityStores::open(&backend, &Policies::permitting_all()).unwrap();
        let refused = backend
            .entity_store::<Impostor>(&Policies::permitting_all())
            .expect_err("named as the groups are");
        assert!(
            matches!(&refused, StoreError::Conflict(why) if why.contains("'group'")),
            "{refused}"
        );
        let other = Persistence::over(memory).unwrap();
        assert!(
            other
                .entity_store::<Note>(&Policies::permitting_all())
                .unwrap()
                .get(&SecurityContext::system(), note.id)
                .await
                .is_ok(),
            "one storage of a kind in a backend"
        );
    }
}
