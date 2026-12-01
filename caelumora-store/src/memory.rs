//! The backend in memory (issue 446): the documents of every kind and the states by their core
//! (issue 657), for tests and throwaway setups, gone when the process ends.

use crate::documents::{Document, DocumentOf, DocumentStorage};
use crate::history::{Histories, HistoryStore};
use crate::kept_chain::new_nodes;
use crate::transcript::{TranscriptStore, Transcripts};
use crate::{FoldedDocument, PersistenceBackend, Presence, StateStore, StateWrite, StoredDocument};
use async_trait::async_trait;
use caelumora_domain::actor::ActorId;
use caelumora_domain::chain::{Node, Order, Position};
use caelumora_domain::channel::ChannelId;
use caelumora_domain::digest::Digest;
use caelumora_domain::message::MessageId;
use caelumora_domain::query::{ordered_after, FieldPath, Filter};
use caelumora_domain::store::state::{ChainReader, Fold, FoldedItem, StateKey, StateKind};
use caelumora_domain::store::{EntityKind, Revision, StoreError, StoreResult};
use caelumora_domain::value::name::ScopedName;
use caelumora_security::Admission;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, RwLock};
use tracing::info;
use uuid::Uuid;

/// A backend in memory (issue 446): the documents of every kind, a storage per kind
/// (`MemoryDocuments`) opened when it is first asked for, and the states by their core (issue 657),
/// all of them under one lock, so that a put is written whole or not at all.
#[derive(Debug, Default)]
pub struct MemoryStore {
    /// The storage of every kind asked for, by its name.
    documents: RwLock<HashMap<EntityKind, Arc<MemoryDocuments>>>,
    states: RwLock<MemoryStates>,
}

/// A part of a state: the state's kind and key, and the part's name.
type PartOf = (StateKind, StateKey, &'static str);

/// The states as the memory store keeps them: each document whole - the journal is a store's on
/// disk -, and every part by the state it is of and its name.
#[derive(Debug, Default)]
struct MemoryStates {
    documents: HashMap<(StateKind, StateKey), KeptDocument>,
    chains: HashMap<PartOf, KeptNodes>,
    folded: HashMap<PartOf, KeptFolded>,
    kept: HashMap<PartOf, BTreeMap<Digest, Value>>,
}

/// A state's document, with whether it has work under way: the index of the work under way.
#[derive(Debug)]
struct KeptDocument {
    document: Value,
    under_way: bool,
}

/// A chain as the memory store keeps it: every node, by position, with the message it is about,
/// and its head.
#[derive(Debug, Default)]
struct KeptNodes {
    nodes: Vec<Node<Value>>,
    about: Vec<Option<MessageId>>,
    head: Value,
}

/// What is folded of a chain: its items by position, each with the message it is about, and its
/// document.
#[derive(Debug, Default)]
struct KeptFolded {
    items: BTreeMap<Position, (Option<MessageId>, Value)>,
    document: Option<FoldedDocument>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        info!("Creating memory store");
        Self::default()
    }
}

impl MemoryStates {
    /// Deletes every state and part whose key `goes`.
    fn delete(&mut self, goes: impl Fn(&StateKey) -> bool) {
        self.documents.retain(|(_, key), _| !goes(key));
        self.chains.retain(|(_, key, _), _| !goes(key));
        self.folded.retain(|(_, key, _), _| !goes(key));
        self.kept.retain(|(_, key, _), _| !goes(key));
    }
}

/// Opens the storage of a kind in memory, which cannot fail; a document is
/// kept with what it was told, so `document_of` is not needed. The store of
/// the states is the memory store itself, read by the read sides over its core.
impl PersistenceBackend for MemoryStore {
    fn documents(
        &self,
        kind: EntityKind,
        _document_of: DocumentOf,
    ) -> StoreResult<Arc<dyn DocumentStorage>> {
        let storage = write_lock(&self.documents, |all| {
            Arc::clone(all.entry(kind).or_insert_with(|| Arc::new(MemoryDocuments::new(kind))))
        });
        Ok(storage)
    }

    fn state_store(self: Arc<Self>) -> StoreResult<Arc<dyn StateStore>> {
        Ok(self)
    }

    fn history_store(self: Arc<Self>) -> StoreResult<Arc<dyn HistoryStore>> {
        Ok(Arc::new(Histories::over(self)))
    }

    fn transcript_store(self: Arc<Self>) -> StoreResult<Arc<dyn TranscriptStore>> {
        Ok(Arc::new(Transcripts::over(self)))
    }
}

// A poisoned lock is used anyway: the locks are held only by the closures
// passed here, none of which can leave a map half-changed.
fn read_lock<T, F, R>(lock: &RwLock<T>, f: F) -> R
where
    F: FnOnce(&T) -> R,
{
    match lock.read() {
        Ok(guard) => f(&guard),
        Err(poisoned) => f(poisoned.get_ref()),
    }
}

fn write_lock<T, F, R>(lock: &RwLock<T>, f: F) -> R
where
    F: FnOnce(&mut T) -> R,
{
    match lock.write() {
        Ok(mut guard) => f(&mut guard),
        Err(mut poisoned) => f(poisoned.get_mut()),
    }
}

/// The documents of one kind in memory (issue 446), each kept as it was
/// told, by its id.
#[derive(Debug)]
struct MemoryDocuments {
    kind: EntityKind,
    documents: RwLock<HashMap<Uuid, Document>>,
}

impl MemoryDocuments {
    fn new(kind: EntityKind) -> Self {
        Self { kind, documents: Default::default() }
    }

    /// Refuses a write in place of the document `id` of `documents` unless
    /// it is at the revision `read` (issue 492).
    fn at_revision(
        &self,
        documents: &HashMap<Uuid, Document>,
        id: Uuid,
        read: Revision,
    ) -> StoreResult<()> {
        match documents.get(&id) {
            Some(stored) if stored.revision == read => Ok(()),
            _ => Err(StoreError::Outdated { entity: self.kind.name(), id: id.to_string() }),
        }
    }

    /// Refuses `document` if another of `documents` that is not deleted has
    /// its name (issue 250).
    fn name_free(
        &self,
        documents: &HashMap<Uuid, Document>,
        document: &Document,
    ) -> StoreResult<()> {
        let Some(name) = document.name.as_ref().filter(|_| document.removal_id.is_none()) else {
            return Ok(());
        };
        match documents.values().any(|other| {
            other.id != document.id
                && other.removal_id.is_none()
                && other.name.as_ref() == Some(name)
        }) {
            false => Ok(()),
            true => Err(StoreError::NameTaken { entity: self.kind.name() }),
        }
    }
}

#[async_trait]
impl DocumentStorage for MemoryDocuments {
    async fn get(&self, id: Uuid) -> StoreResult<Option<Value>> {
        Ok(read_lock(&self.documents, |all| all.get(&id).map(|document| document.body.clone())))
    }

    /// Narrowed by the admission as far as told without the groups
    /// (`Admission::may_admit`): an entry for a group lets a document
    /// through, for the store to decide.
    async fn scan(
        &self,
        filter: Option<&Filter<FieldPath>>,
        admission: Option<&Admission>,
        presence: Presence,
        after: Option<Uuid>,
        limit: usize,
    ) -> StoreResult<Vec<(Uuid, Value)>> {
        Ok(read_lock(&self.documents, |all| {
            let meeting = all
                .values()
                .filter(|document| {
                    presence.holds_mark(document.removal_id)
                        && filter.is_none_or(|filter| filter.matches(&document.body))
                })
                .filter(|document| {
                    admission
                        .is_none_or(|admission| admission.may_admit(&document.security_attributes))
                })
                .map(|document| (document.id, document))
                .collect();
            ordered_after(meeting, after)
                .take(limit)
                .map(|(id, document)| (id, document.body.clone()))
                .collect()
        }))
    }

    async fn named(&self, name: &ScopedName) -> StoreResult<Option<Value>> {
        Ok(read_lock(&self.documents, |all| {
            all.values()
                .find(|document| {
                    document.removal_id.is_none() && document.name.as_ref() == Some(name)
                })
                .map(|document| document.body.clone())
        }))
    }

    async fn insert(&self, document: Document) -> StoreResult<()> {
        write_lock(&self.documents, |all| {
            if all.contains_key(&document.id) {
                return Err(StoreError::Conflict(format!(
                    "{} {} already exists",
                    self.kind, document.id
                )));
            }
            self.name_free(all, &document)?;
            all.insert(document.id, document);
            Ok(())
        })
    }

    async fn replace(&self, document: Document, read: Revision) -> StoreResult<()> {
        write_lock(&self.documents, |all| {
            self.at_revision(all, document.id, read)?;
            self.name_free(all, &document)?;
            all.insert(document.id, document);
            Ok(())
        })
    }

    async fn remove(&self, id: Uuid, read: Revision) -> StoreResult<bool> {
        write_lock(&self.documents, |all| {
            if !all.contains_key(&id) {
                return Ok(false);
            }
            self.at_revision(all, id, read)?;
            Ok(all.remove(&id).is_some())
        })
    }
}

/// The states by their core, every write under the one lock.
#[async_trait]
impl StateStore for MemoryStore {
    fn declared(&self) -> bool {
        true
    }

    async fn document(
        &self,
        kind: StateKind,
        key: StateKey,
    ) -> StoreResult<Option<StoredDocument>> {
        Ok(read_lock(&self.states, |states| {
            let kept = states.documents.get(&(kind, key))?;
            Some(StoredDocument { snapshot: kept.document.clone(), journal: Vec::new() })
        }))
    }

    /// Every chain's nodes checked to fit before anything is written.
    async fn write(&self, kind: StateKind, key: StateKey, write: StateWrite) -> StoreResult<()> {
        write_lock(&self.states, |states| {
            let mut chains = Vec::new();
            for (name, added) in write.chains {
                let end = states.chains.get(&(kind, key, name)).map_or(0, |kept| kept.nodes.len());
                let nodes = added.nodes.into_iter().map(|(node, about)| {
                    let Node { seq, digest, parent, entry } = node;
                    Node { seq, digest, parent, entry: (entry, about) }
                });
                let new =
                    new_nodes(Position::START.after(end as u64), nodes.collect()).map_err(|e| {
                        StoreError::Backend(format!("what the {name} of {key} added: {e}"))
                    })?;
                chains.push((name, new, added.head));
            }
            for (name, new, head) in chains {
                let kept = states.chains.entry((kind, key, name)).or_default();
                for Node { seq, digest, parent, entry: (entry, about) } in new {
                    kept.nodes.push(Node { seq, digest, parent, entry });
                    kept.about.push(about);
                }
                kept.head = head;
            }
            for (name, values) in write.kept {
                let kept = states.kept.entry((kind, key, name)).or_default();
                for (digest, value) in values {
                    kept.entry(digest).or_insert(value);
                }
            }
            for (name, folded) in write.folded {
                let kept = states.folded.entry((kind, key, name)).or_default();
                for FoldedItem { at, about, item } in folded.items {
                    kept.items.insert(at, (about, item));
                }
                kept.document = Some(folded.document);
            }
            let document = KeptDocument { document: write.document, under_way: write.under_way };
            states.documents.insert((kind, key), document);
            Ok(())
        })
    }

    fn chain(
        &self,
        kind: StateKind,
        key: StateKey,
        chain: &'static str,
    ) -> StoreResult<Box<dyn ChainReader + '_>> {
        Ok(Box::new(MemoryChain { states: &self.states, part: (kind, key, chain) }))
    }

    async fn kept(
        &self,
        kind: StateKind,
        key: StateKey,
        part: &'static str,
        digests: &[Digest],
    ) -> StoreResult<BTreeMap<Digest, Value>> {
        Ok(read_lock(&self.states, |states| {
            let Some(kept) = states.kept.get(&(kind, key, part)) else { return BTreeMap::new() };
            let found =
                digests.iter().filter_map(|digest| Some((*digest, kept.get(digest)?.clone())));
            found.collect()
        }))
    }

    async fn items(
        &self,
        kind: StateKind,
        key: StateKey,
        chain: &'static str,
        about: Option<&[MessageId]>,
    ) -> StoreResult<Vec<(Position, Value)>> {
        Ok(read_lock(&self.states, |states| {
            let Some(kept) = states.folded.get(&(kind, key, chain)) else { return Vec::new() };
            let asked = kept.items.iter().filter(|(_, (of, _))| {
                about.is_none_or(|about| of.is_some_and(|of| about.contains(&of)))
            });
            asked.map(|(at, (_, item))| (*at, item.clone())).collect()
        }))
    }

    /// Judges `filter` on every item.
    async fn items_before(
        &self,
        kind: StateKind,
        key: StateKey,
        chain: &'static str,
        range: Range<Position>,
        filter: Option<&Filter<FieldPath>>,
        limit: usize,
    ) -> StoreResult<Vec<(Position, Value)>> {
        Ok(read_lock(&self.states, |states| {
            let kept = states.folded.get(&(kind, key, chain));
            let Some(kept) = kept.filter(|_| range.start < range.end) else { return Vec::new() };
            let newest = kept.items.range(range).rev();
            let meeting = newest.filter(|(_, (_, item))| filter.is_none_or(|f| f.matches(item)));
            meeting.take(limit).map(|(at, (_, item))| (*at, item.clone())).collect()
        }))
    }

    async fn folded(
        &self,
        kind: StateKind,
        key: StateKey,
        chain: &'static str,
    ) -> StoreResult<Option<FoldedDocument>> {
        Ok(read_lock(&self.states, |states| {
            states.folded.get(&(kind, key, chain)).and_then(|kept| kept.document.clone())
        }))
    }

    /// Under the one lock, the nodes read and what is folded of them written.
    async fn refold(
        &self,
        kind: StateKind,
        key: StateKey,
        chain: &'static str,
        fold: &dyn Fold,
    ) -> StoreResult<()> {
        write_lock(&self.states, |states| {
            let nodes = states.chains.get(&(kind, key, chain)).map_or(&[][..], |kept| &kept.nodes);
            let folded = fold.of(nodes).map_err(|e| {
                StoreError::Backend(format!("the {chain} of {key} cannot be folded: {e}"))
            })?;
            let items = folded.items.into_iter().map(|kept| (kept.at, (kept.about, kept.item)));
            let end = nodes.last().map_or(Position::START, |node| node.seq.next());
            let document = FoldedDocument { document: folded.document, end };
            let kept = KeptFolded { items: items.collect(), document: Some(document) };
            states.folded.insert((kind, key, chain), kept);
            Ok(())
        })
    }

    /// The documents kept are the index: each knows whether it has work under way.
    async fn under_way(&self, kind: StateKind) -> StoreResult<Vec<ChannelId>> {
        let channels: HashSet<ChannelId> = read_lock(&self.states, |states| {
            let of_kind = states.documents.iter().filter(|((of, _), _)| *of == kind);
            let under_way = of_kind.filter(|(_, kept)| kept.under_way);
            under_way.map(|((_, key), _)| key.channel()).collect()
        });
        Ok(channels.into_iter().collect())
    }

    async fn delete_channel(&self, channel: ChannelId) -> StoreResult<()> {
        write_lock(&self.states, |states| states.delete(|key| key.channel() == channel));
        Ok(())
    }

    async fn delete_held_by(&self, holder: ActorId) -> StoreResult<()> {
        write_lock(&self.states, |states| states.delete(|key| key.holder() == Some(holder)));
        Ok(())
    }
}

/// A chain of a state the memory store keeps, read under its lock call by call.
struct MemoryChain<'a> {
    states: &'a RwLock<MemoryStates>,
    part: PartOf,
}

impl MemoryChain<'_> {
    /// What `read` reads of the chain kept; `empty` if none is.
    fn read<R>(&self, empty: R, read: impl FnOnce(&KeptNodes) -> R) -> R {
        read_lock(self.states, |states| states.chains.get(&self.part).map_or(empty, read))
    }
}

#[async_trait]
impl ChainReader for MemoryChain<'_> {
    async fn head(&self) -> StoreResult<Value> {
        Ok(self.read(Value::Null, |kept| kept.head.clone()))
    }

    async fn end(&self) -> StoreResult<Position> {
        Ok(self.read(Position::START, |kept| Position::START.after(kept.nodes.len() as u64)))
    }

    async fn nodes(
        &self,
        range: Range<Position>,
        order: Order,
        limit: Option<usize>,
    ) -> StoreResult<Vec<Node<Value>>> {
        Ok(self.read(Vec::new(), |kept| {
            let held = kept.nodes.iter().filter(|node| range.contains(&node.seq));
            let mut nodes: Vec<Node<Value>> = held.cloned().collect();
            if order == Order::NewestFirst {
                nodes.reverse();
            }
            nodes.truncate(limit.unwrap_or(usize::MAX));
            nodes
        }))
    }

    async fn about(&self, messages: &[MessageId]) -> StoreResult<Vec<Node<Value>>> {
        Ok(self.read(Vec::new(), |kept| {
            let about = kept.nodes.iter().zip(&kept.about);
            let found = about.filter(|(_, of)| of.is_some_and(|of| messages.contains(&of)));
            found.map(|(node, _)| node.clone()).collect()
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::suite;
    use crate::{EntityStores, Persistence};
    use caelumora_domain::group::GroupId;
    use caelumora_domain::query::Query;
    use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
    use caelumora_domain::user::UserId;
    use caelumora_security::{OwnershipPolicy, Policies, SecurityContext};

    /// The stores of a memory store, permitting everything.
    fn permitting() -> EntityStores {
        EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all()).unwrap()
    }

    /// The stores of a memory store, as the owners' policy checks them.
    fn owners() -> EntityStores {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        EntityStores::open(&Persistence::in_memory(), &policies).unwrap()
    }

    #[tokio::test]
    async fn behaves_as_an_entity_store() {
        suite::entity_store_behaves(&permitting()).await;
    }

    /// A scan hands out what the admission may admit (issue 332): what
    /// the owner, a user or a role admits, and whatever names a group, for
    /// the store to decide - nothing else.
    #[tokio::test]
    async fn a_scan_is_narrowed_by_the_admission() {
        let documents = MemoryDocuments::new(EntityKind::new("folder"));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let kept = [
            SecurityAttributes::owned_by(bob),
            SecurityAttributes::owned_by(alice).granting(Subject::Actor(bob), Grant::Read),
            SecurityAttributes::owned_by(alice)
                .granting(Subject::Group(GroupId::new()), Grant::Read),
            SecurityAttributes::owned_by(alice),
            SecurityAttributes::owned_by(alice).granting(Subject::Actor(bob), Grant::Join),
        ];
        let mut ids = Vec::new();
        for security_attributes in kept {
            let id = Uuid::new_v4();
            documents
                .insert(Document {
                    id,
                    revision: Default::default(),
                    name: None,
                    removal_id: None,
                    security_attributes,
                    body: Value::Null,
                })
                .await
                .unwrap();
            ids.push(id);
        }
        let bobs =
            Admission { actors: vec![bob], grant: Some(Grant::Read), ..Admission::default() };
        let mut scanned: Vec<Uuid> = documents
            .scan(None, Some(&bobs), Presence::Present, None, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let mut admitted = ids[..3].to_vec();
        scanned.sort();
        admitted.sort();
        assert_eq!(
            scanned, admitted,
            "his own, shared with him, shared with a group - not hers, nor what lets him join"
        );
        assert_eq!(
            documents.scan(None, None, Presence::Present, None, 10).await.unwrap().len(),
            5,
            "without an admission, all of them"
        );
    }

    #[tokio::test]
    async fn lists_what_check_decides() {
        let (memberships, access_policy) = suite::admitting_policy();
        let store = Persistence::in_memory();
        let policies = Policies::by_default_rules(Arc::clone(&access_policy));
        let folders = store.entity_store::<suite::Folder>(&policies).unwrap();
        suite::lists_admit_what_check_decides(
            &EntityStores::open(&store, &policies).unwrap(),
            folders.as_ref(),
            &memberships,
            access_policy.as_ref(),
        )
        .await;
    }

    #[tokio::test]
    async fn answers_queries() {
        let store = Persistence::in_memory();
        suite::queries_behave(&EntityStores::open(&store, &Policies::permitting_all()).unwrap())
            .await;
        suite::queries_reach_parts(
            store.entity_store::<suite::Folder>(&Policies::permitting_all()).unwrap().as_ref(),
        )
        .await;
    }

    /// A limit counts what the caller may read (issue 293): the policy is
    /// asked as the list is read, and a page is filled from further on.
    #[tokio::test]
    async fn a_limit_counts_what_the_caller_may_read() {
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::confidentiality::Classification;
        use caelumora_domain::scope::Scope;
        use caelumora_domain::workspace::Workspace;
        let store = owners().workspaces;
        let (alice, bob) = (UserId::new(), UserId::new());
        let mut hers = Vec::new();
        for (index, owner) in [alice, bob, bob, alice, bob, alice].into_iter().enumerate() {
            let name =
                ScopedName::new(format!("w{index}"), Scope::UserScope { user_id: owner }).unwrap();
            let mut workspace =
                Workspace::new(name, "main", Classification::CHANNEL_DEFAULT, owner);
            store.create(&SecurityContext::system(), &mut workspace).await.unwrap();
            if owner == alice {
                hers.push(workspace.id);
            }
        }
        hers.sort();
        let ctx =
            SecurityContext::new(ActorId::User(alice), Default::default(), Default::default());
        let mut read = Vec::new();
        let mut query = Query::all().limited(1);
        loop {
            let page = store.list(&ctx, &query).await.unwrap();
            read.extend(page.items.iter().map(|w| w.id));
            match page.next {
                Some(cursor) => {
                    assert_eq!(
                        page.items.len(),
                        1,
                        "every page that goes on is full, however many of bob's lie between"
                    );
                    query = Query::all().limited(1).after(cursor);
                }
                // The last page may be empty: what followed was bob's.
                None => break,
            }
        }
        assert_eq!(read, hers, "hers alone, in the order of their ids");
    }

    #[tokio::test]
    async fn behaves_as_a_state_store() {
        suite::state_store_behaves(&MemoryStore::new()).await;
        suite::states_are_deleted_by_their_holder(&MemoryStore::new()).await;
    }

    #[tokio::test]
    async fn keeps_the_index_of_the_work_under_way() {
        suite::work_under_way_is_indexed(&MemoryStore::new()).await;
    }

    #[tokio::test]
    async fn keeps_the_histories_of_the_states() {
        let store = Arc::new(MemoryStore::new());
        let histories = Histories::over(Arc::<MemoryStore>::clone(&store));
        let transcripts = Transcripts::over(Arc::<MemoryStore>::clone(&store));
        suite::history_store_behaves(&*store, &histories).await;
        suite::transcript_store_behaves(&*store, &transcripts).await;
        suite::transcripts_keep_a_branch_per_thread(&*store).await;
        suite::given_store_behaves(&*store, &transcripts).await;
        suite::a_put_sent_again_changes_nothing(&*store, &histories, &transcripts).await;
    }

    #[tokio::test]
    async fn keeps_what_is_deleted_marked() {
        suite::deleting_marks(&permitting()).await;
    }

    #[tokio::test]
    async fn writes_are_judged_on_their_revision() {
        suite::writes_are_judged_on_their_revision(&permitting()).await;
        suite::storage_judges_writes_on_their_revision(&MemoryStore::new()).await;
    }

    #[tokio::test]
    async fn purges_are_begun() {
        suite::purges_are_begun(&permitting()).await;
    }

    #[tokio::test]
    async fn keeps_names_unique() {
        suite::names_are_unique(&permitting()).await;
        suite::names_are_unique_beyond_what_is_read(&owners()).await;
    }
}
