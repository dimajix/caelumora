//! The controllers this instance shares of one kind (`SharedControllers`).
//!
//! They are made by their kind's loader, held while they are used, and handed out to whom may read
//! what they show while their document is there. Each reads its document again on every change
//! announced about it on the event bus, its deletion and restoring among them, and all of them do
//! where the announcements were lost.

use crate::dependent::Dependent;
use crate::registry::LiveRegistry;
use async_trait::async_trait;
use caelumora_domain::event::{EntityChange, GlobalEvent};
use caelumora_domain::store::{NoEntity, StoreError, StoreResult, Stored};
use caelumora_security::{Policies, SecurityContext};
use std::fmt::{self, Debug};
use std::sync::{Arc, OnceLock};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tracing::warn;

/// The id of the document a `SharedController` holds.
pub type IdOf<C> = <<C as SharedController>::Document as Stored>::Id;

/// A controller this instance shares among all that use it, of any kind, which follows the changes
/// of its document made elsewhere, its deletion among them.
///
/// One whose document is deleted lives on while anything holds it, and answers as its kind says
/// of a deleted one; it is handed out to nobody until the document is restored.
///
/// What is shared but follows nothing, such as a personality of which no change is announced, is
/// kept in a `LiveRegistry` alone.
#[async_trait]
pub trait SharedController: Send + Sync + 'static {
    /// The kind of document it holds.
    type Document: Stored<Parent = NoEntity>;

    /// What it is read as when it is handed out: its document, or what it holds with it, such as a
    /// user's profile.
    type Shown: Stored;

    /// The id of the document whose change `event` announces, if it is one this kind follows
    /// besides its deletion and restoring, which every kind follows.
    ///
    /// By default it is an update of its document.
    fn changed(event: &GlobalEvent) -> Option<IdOf<Self>> {
        event
            .about::<Self::Document>()
            .filter(|(_, change)| change.changes_attributes())
            .map(|(id, _)| id)
    }

    /// The id of the document it holds.
    fn id(&self) -> IdOf<Self>;

    /// What it shows as it stands, which whoever it is handed to must be able to read.
    fn shown(&self) -> Arc<Self::Shown>;

    /// Whether its document was gone as it was last read again (`reload`).
    fn is_deleted(&self) -> bool;

    /// Reads the document again as stored, in the kernel's name and under the lock of its changes.
    ///
    /// The lock keeps a change of this instance under way from being set back. An announcement need
    /// not carry what it changed, as a new access list does not, and one of this instance's own
    /// changes coming back changes nothing. A document that is gone marks it deleted
    /// (`is_deleted`), and one that is there again no longer.
    ///
    /// # Errors
    /// Whatever else the store reports; it is then unchanged.
    async fn reload(&self) -> StoreResult<()>;
}

/// What makes the controllers of one kind: the one recipe of its kind, given to its
/// `SharedControllers` as they are made.
#[async_trait]
pub trait ControllerLoader<C: SharedController>: Send + Sync {
    /// The controller of `id`, made of its document as stored, read in the kernel's name.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the document does not exist, or whatever else the store reports.
    async fn load(&self, id: IdOf<C>) -> StoreResult<C>;
}

/// The shared controllers of one kind in this instance.
///
/// They are held weakly in their registry and made by their kind's loader once, however many ask at
/// the same time. They follow the kind's events from the first hand-out on (`follow`). Each is
/// handed out only while its document is there, to a context that may read what it shows, as its
/// store asks it (`controller`).
pub struct SharedControllers<C: SharedController> {
    registry: Arc<LiveRegistry<IdOf<C>, C>>,
    loader: Box<dyn ControllerLoader<C>>,
    /// What the store asks of whoever reads what a controller shows, asked at every hand-out.
    policies: Policies,
    /// Subscribes to the events the controllers follow.
    events: Box<dyn Fn() -> Receiver<Arc<GlobalEvent>> + Send + Sync>,
    /// Set once the controllers follow their events.
    followed: OnceLock<()>,
}

impl<C: SharedController> Debug for SharedControllers<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = <C::Document as Stored>::KIND;
        f.debug_struct("SharedControllers").field("kind", &kind).finish_non_exhaustive()
    }
}

impl<C: SharedController> SharedControllers<C> {
    /// A set held in `registry`, following what `events` subscribes to from its first hand-out on.
    ///
    /// `registry` is a dependent of the kind's lifecycle, so that the controllers that live take in
    /// a deletion or a restoring made in this instance before it is announced
    /// (`Dependent::follow_removal`). Of a kind no lifecycle deletes, as users, it is a registry of
    /// its own that no lifecycle holds.
    /// Each controller is made by `loader` as it is first asked for, and handed out as `policies`
    /// let read what it shows. `events` is asked once, within a Tokio runtime.
    pub fn new(
        registry: Arc<LiveRegistry<IdOf<C>, C>>,
        loader: impl ControllerLoader<C> + 'static,
        policies: &Policies,
        events: impl Fn() -> Receiver<Arc<GlobalEvent>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            registry,
            loader: Box::new(loader),
            policies: policies.clone(),
            events: Box::new(events),
            followed: OnceLock::new(),
        }
    }

    /// The controller of `id`, handed to `ctx` only if it may read what it shows.
    ///
    /// The controller is the one that lives, or made once by the loader however many ask at the
    /// same time. One that lives is handed out while its document is there, as it last read it
    /// (`SharedController::is_deleted`). Whether `ctx` may read is asked at every hand-out, also of
    /// one that lives already, as the store asks it (`caelumora_store::require_readable`). This is
    /// the one way a controller leaves the set: a read in the kernel's own name says so with
    /// `SecurityContext::system()`.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the document does not exist, deleted ones included, and equally if
    /// `ctx` may not read what it shows; whatever else the store reports.
    pub async fn controller(&self, ctx: &SecurityContext, id: IdOf<C>) -> StoreResult<Arc<C>> {
        self.follow();
        let controller = self.registry.get_or_load(id.clone(), || self.loader.load(id)).await?;
        if controller.is_deleted() {
            let entity = <C::Document as Stored>::KIND.name();
            return Err(StoreError::NotFound { entity, id: controller.id().to_string() });
        }
        caelumora_store::require_readable(&self.policies, ctx, &*controller.shown()).await?;
        Ok(controller)
    }

    /// Has the live controllers follow their events, in a task of its own, until the bus closes.
    ///
    /// The live controller an event is about reads its document again: a change its kind follows
    /// (`SharedController::changed`), or that its document was deleted or restored. Where the
    /// receiver fell behind, every live controller reads its document again.
    ///
    /// They follow once, before any controller is loaded, so that nothing announced after a load is
    /// missed. An event that arrives while a controller is loaded waits for it, since the registry
    /// is held meanwhile.
    fn follow(&self) {
        self.followed.get_or_init(|| {
            tokio::spawn(Self::following(Arc::clone(&self.registry), (self.events)()));
        });
    }

    /// What `follow` runs: each event read until the bus closes.
    async fn following(
        registry: Arc<LiveRegistry<IdOf<C>, C>>,
        mut events: Receiver<Arc<GlobalEvent>>,
    ) {
        loop {
            match events.recv().await {
                Ok(event) => Self::reload_changed(&registry, &event).await,
                Err(RecvError::Lagged(lost)) => {
                    let kind = <C::Document as Stored>::KIND;
                    warn!(%kind, "The controllers lost {lost} events and are read again");
                    Self::catch_up(&registry).await;
                }
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// Has the live controller whose change `event` announces read its document again, if one
    /// lives: a change its kind follows (`SharedController::changed`), or that its document was
    /// deleted or restored.
    async fn reload_changed(registry: &LiveRegistry<IdOf<C>, C>, event: &GlobalEvent) {
        let presence = event
            .about::<C::Document>()
            .filter(|(_, change)| matches!(change, EntityChange::Deleted | EntityChange::Restored))
            .map(|(id, _)| id);
        let Some(id) = C::changed(event).or(presence) else { return };
        reload_live(registry, &id).await;
    }

    /// Has every live controller read its document again as stored.
    ///
    /// One that cannot be read is logged and stays as it was.
    async fn catch_up(registry: &LiveRegistry<IdOf<C>, C>) {
        for controller in registry.all_live().await {
            if let Err(e) = controller.reload().await {
                let kind = <C::Document as Stored>::KIND;
                warn!(%kind, id = %controller.id(), "It could not be read again: {e}");
            }
        }
    }
}

/// Has the controller of `id` that lives, if one does, read its document again, without holding
/// `registry`; one that cannot be read is logged and stays as it was.
async fn reload_live<C: SharedController>(registry: &LiveRegistry<IdOf<C>, C>, id: &IdOf<C>) {
    if let Some(controller) = registry.live(id).await {
        if let Err(e) = controller.reload().await {
            let kind = <C::Document as Stored>::KIND;
            warn!(%kind, %id, "Its document could not be read again: {e}");
        }
    }
}

/// The controllers that live of a kind follow, as a dependent of its lifecycle, each deletion and
/// restoring made in this instance before it is announced: whoever learns of it is handed out no
/// controller of a deleted document, and finds the one held knowing it (`is_deleted`). They keep
/// nothing to purge.
#[async_trait]
impl<C: SharedController> Dependent<C::Document> for LiveRegistry<IdOf<C>, C> {
    async fn purge(&self, _entity: &C::Document) -> StoreResult<()> {
        Ok(())
    }

    async fn follow_removal(&self, entity: &IdOf<C>) {
        reload_live(self, entity).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::Lifecycle;
    use arc_swap::ArcSwap;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{Agent, AgentId};
    use caelumora_domain::project::{Project, ProjectId};
    use caelumora_domain::removal::Removal;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreResultExt;
    use caelumora_domain::testing::eventually;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_security::OwnershipPolicy;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStore, EntityStores, Persistence};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::broadcast::{self, Sender};
    use tokio::task;
    use uuid::Uuid;

    /// A controller of a document of kind `T` as a test holds it: the document as last read,
    /// whether it was gone, and how often it was read again.
    struct Held<T> {
        document: ArcSwap<T>,
        store: Arc<dyn EntityStore<T>>,
        deleted: AtomicBool,
        reloads: AtomicUsize,
    }

    impl<T> Held<T> {
        /// How often it read its document again.
        fn reloads(&self) -> usize {
            self.reloads.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl<T: Stored<Parent = NoEntity>> SharedController for Held<T> {
        type Document = T;
        type Shown = T;

        fn id(&self) -> T::Id {
            self.document.load().id()
        }

        fn shown(&self) -> Arc<T> {
            self.document.load_full()
        }

        fn is_deleted(&self) -> bool {
            self.deleted.load(Ordering::SeqCst)
        }

        async fn reload(&self) -> StoreResult<()> {
            let read = self.store.get(&SecurityContext::system(), self.id()).await.optional()?;
            self.deleted.store(read.is_none(), Ordering::SeqCst);
            if let Some(read) = read {
                self.document.store(Arc::new(read));
            }
            self.reloads.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// What makes a test's controllers of kind `T`, of `store`, counting how often it made one.
    struct Loader<T> {
        store: Arc<dyn EntityStore<T>>,
        loads: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl<T: Stored<Parent = NoEntity>> ControllerLoader<Held<T>> for Loader<T> {
        async fn load(&self, id: T::Id) -> StoreResult<Held<T>> {
            task::yield_now().await;
            let document = self.store.get(&SecurityContext::system(), id).await?;
            self.loads.fetch_add(1, Ordering::SeqCst);
            Ok(Held {
                document: ArcSwap::from_pointee(document),
                store: Arc::clone(&self.store),
                deleted: AtomicBool::new(false),
                reloads: AtomicUsize::new(0),
            })
        }
    }

    /// The shared controllers of `store`, handed out as `policies` let and following `events`, and
    /// how often their loader made one.
    fn shared<T: Stored<Parent = NoEntity>>(
        store: &Arc<dyn EntityStore<T>>,
        policies: &Policies,
        events: &Sender<Arc<GlobalEvent>>,
    ) -> (SharedControllers<Held<T>>, Arc<AtomicUsize>) {
        let loads = Arc::new(AtomicUsize::new(0));
        let loader = Loader { store: Arc::clone(store), loads: Arc::clone(&loads) };
        let events = events.clone();
        (
            SharedControllers::new(Arc::default(), loader, policies, move || events.subscribe()),
            loads,
        )
    }

    /// The agent `name` of `owner`, stored in `stores`.
    async fn agent(stores: &EntityStores, name: &str, owner: ActorId) -> Agent {
        stored_agent(stores, name, make_personality(name), owner).await
    }

    /// Announces on `events` that agent `id` was renamed.
    fn renamed(events: &Sender<Arc<GlobalEvent>>, id: AgentId) {
        let name = Name::new("renamed").unwrap();
        events.send(Arc::new(GlobalEvent::renamed::<Agent>(&id, &name))).unwrap();
    }

    /// A controller is made once however many ask at the same time, and handed out only to whom may
    /// read what it shows, at every hand-out; the kernel reads in its own name, and one whose
    /// document is not there is not found.
    #[tokio::test]
    async fn a_controller_is_made_once_and_handed_out_to_whom_may_read_it() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let owner = ActorId::User(UserId::new());
        let helper = agent(&stores, "helper", owner).await;
        let (events, _) = broadcast::channel(16);
        let (controllers, loads) = shared(&stores.agents, &policies, &events);
        let system = SecurityContext::system();

        let (first, second) = tokio::join!(
            controllers.controller(&system, helper.id),
            controllers.controller(&system, helper.id)
        );
        let (first, second) = (first.unwrap(), second.unwrap());
        assert!(Arc::ptr_eq(&first, &second), "both are given the one that lives");
        assert_eq!(loads.load(Ordering::SeqCst), 1, "made once");

        let theirs = controllers.controller(&SecurityContext::new(owner), helper.id).await;
        assert!(Arc::ptr_eq(&theirs.unwrap(), &first), "its owner reads it");
        let stranger = SecurityContext::new(ActorId::User(UserId::new()));
        let refused = controllers.controller(&stranger, helper.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though it lives");
        let none = controllers.controller(&system, AgentId::new()).await;
        assert!(matches!(none, Err(StoreError::NotFound { .. })), "of no agent");
        assert_eq!(loads.load(Ordering::SeqCst), 1, "nothing made of what is not there");
    }

    /// A live controller reads its document again on every change announced about it,
    /// and on none of another id or of another kind's document of the same id.
    #[tokio::test]
    async fn a_live_controller_reads_anew_what_is_announced_about_it() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let owner = ActorId::User(UserId::new());
        let (events, _) = broadcast::channel(16);
        let (controllers, _) = shared(&stores.agents, &policies, &events);
        assert_eq!(events.receiver_count(), 0, "following nothing before the first hand-out");
        let system = SecurityContext::system();
        let helper = agent(&stores, "helper", owner).await;
        let last = agent(&stores, "last", owner).await;
        let helper = controllers.controller(&system, helper.id).await.unwrap();
        let last = controllers.controller(&system, last.id).await.unwrap();
        assert_eq!(events.receiver_count(), 1, "following once, however many are handed out");

        let same_id = ProjectId::from(Uuid::from(helper.id()));
        let name = Name::new("renamed").unwrap();
        events.send(Arc::new(GlobalEvent::renamed::<Project>(&same_id, &name))).unwrap();
        renamed(&events, AgentId::new());
        renamed(&events, helper.id());
        // Read in order: once the last is read again, so is everything before it.
        renamed(&events, last.id());

        eventually(Duration::from_secs(2), "the last change is read", async || {
            (last.reloads() == 1).then_some(())
        })
        .await;
        assert_eq!(helper.reloads(), 1, "for the one change announced about it");
    }

    /// A kind that lost announcements has every live controller of it read again, and no controller
    /// of another kind, which follows by a subscription of its own.
    #[tokio::test]
    async fn a_kind_that_lost_announcements_reads_its_own_anew_and_no_others() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let owner = ActorId::User(UserId::new());
        let (agent_events, _) = broadcast::channel(1);
        let (project_events, _) = broadcast::channel(16);
        let (agents, _) = shared(&stores.agents, &policies, &agent_events);
        let (projects, _) = shared(&stores.projects, &policies, &project_events);
        let system = SecurityContext::system();
        let helper = agent(&stores, "helper", owner).await;
        let other = agent(&stores, "other", owner).await;
        let mut project = Project::own_of(SessionId::new(), owner);
        project.security_attributes = SecurityAttributes::owned_by(owner);
        stores.projects.create(&system, &mut project).await.unwrap();
        let helper = agents.controller(&system, helper.id).await.unwrap();
        let other = agents.controller(&system, other.id).await.unwrap();
        let project = projects.controller(&system, project.id).await.unwrap();

        // More than the agents' subscription holds: it falls behind, and keeps the last alone.
        renamed(&agent_events, AgentId::new());
        renamed(&agent_events, AgentId::new());
        renamed(&agent_events, helper.id());

        // Caught up, then read again for the last: everything of the lag is done.
        eventually(Duration::from_secs(2), "read anew, and for its own change", async || {
            (helper.reloads() == 2).then_some(())
        })
        .await;
        assert_eq!(other.reloads(), 1, "every live one of the kind read anew");
        assert_eq!(project.reloads(), 0, "none of another kind");
    }

    /// A controller whose document is deleted lives on for whoever holds it, knows it is deleted,
    /// and is handed out to nobody; restored, it is handed out again, the same one.
    #[tokio::test]
    async fn a_deleted_document_is_handed_out_to_nobody_until_it_is_restored() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let owner = ActorId::User(UserId::new());
        let (events, _) = broadcast::channel(16);
        let (controllers, loads) = shared(&stores.agents, &policies, &events);
        let system = SecurityContext::system();
        let helper = agent(&stores, "helper", owner).await;
        let held = controllers.controller(&system, helper.id).await.unwrap();

        stores.agents.delete(&system, helper.id, &Removal::now(owner)).await.unwrap();
        events.send(Arc::new(GlobalEvent::deleted::<Agent>(&helper.address()))).unwrap();

        eventually(Duration::from_secs(2), "it learns of its deletion", async || {
            held.is_deleted().then_some(())
        })
        .await;
        let refused = controllers.controller(&system, helper.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though it lives");
        assert_eq!(held.shown().name, helper.name, "it shows the document as it last stood");

        stores.agents.restore(&system, helper.id).await.unwrap();
        events.send(Arc::new(GlobalEvent::restored::<Agent>(&helper.address()))).unwrap();

        eventually(Duration::from_secs(2), "it learns of its restoring", async || {
            (!held.is_deleted()).then_some(())
        })
        .await;
        let again = controllers.controller(&system, helper.id).await.unwrap();
        assert!(Arc::ptr_eq(&again, &held), "the one that lives");
        assert_eq!(loads.load(Ordering::SeqCst), 1, "made once");
    }

    /// A deletion and a restoring made through the kind's lifecycle are taken in by the controller
    /// that lives as they are made, with no announcement read: its registry is a dependent of the
    /// lifecycle.
    #[tokio::test]
    async fn a_deletion_through_the_lifecycle_is_taken_in_as_it_is_made() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let owner = ActorId::User(UserId::new());
        let registry = Arc::new(LiveRegistry::default());
        let dependent: Arc<dyn Dependent<Agent>> =
            Arc::<LiveRegistry<AgentId, Held<Agent>>>::clone(&registry);
        let agents =
            Lifecycle::permitting(&stores.agents, Arc::new(())).with_dependents(vec![dependent]);
        let loader = Loader { store: Arc::clone(&stores.agents), loads: Arc::default() };
        let (events, _) = broadcast::channel(16);
        let subscribe = move || events.subscribe();
        let controllers = SharedControllers::new(registry, loader, &policies, subscribe);
        let system = SecurityContext::system();
        let helper = agent(&stores, "helper", owner).await;
        let held = controllers.controller(&system, helper.id).await.unwrap();

        let deleted = agents.delete(&system, &helper, &Removal::now(owner)).await.unwrap();
        assert!(deleted, "deleted");
        assert!(held.is_deleted(), "taken in as it is deleted");
        let refused = controllers.controller(&system, helper.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "handed out to nobody");

        agents.restore(&system, helper.id).await.unwrap();
        assert!(!held.is_deleted(), "taken in as it is restored");
        let again = controllers.controller(&system, helper.id).await.unwrap();
        assert!(Arc::ptr_eq(&again, &held), "the one that lives");
    }

    /// A deletion whose announcement was lost is found as the kind's controllers catch up.
    #[tokio::test]
    async fn a_deletion_whose_announcement_was_lost_is_found_by_catching_up() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(policies.clone())).unwrap();
        let owner = ActorId::User(UserId::new());
        let (events, _) = broadcast::channel(1);
        let (controllers, _) = shared(&stores.agents, &policies, &events);
        let system = SecurityContext::system();
        let helper = agent(&stores, "helper", owner).await;
        let held = controllers.controller(&system, helper.id).await.unwrap();

        stores.agents.delete(&system, helper.id, &Removal::now(owner)).await.unwrap();
        renamed(&events, AgentId::new());
        renamed(&events, AgentId::new());

        eventually(Duration::from_secs(2), "found deleted as it is read again", async || {
            held.is_deleted().then_some(())
        })
        .await;
        let refused = controllers.controller(&system, helper.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "handed out to nobody");
    }
}
