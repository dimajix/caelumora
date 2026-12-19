//! The controllers this instance shares of one kind (`SharedControllers`, issues 121, 502, 659):
//! made by their kind's loader, held while they are used, handed out to whom may read what they
//! show, and reading their document anew on every change announced about it on the event bus, and
//! where the announcements were lost.

use super::registry::LiveRegistry;
use async_trait::async_trait;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::store::{NoEntity, StoreResult, Stored};
use caelumora_security::{Policies, SecurityContext};
use std::fmt::{self, Debug};
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::broadcast::Receiver;
use tracing::warn;

/// The id of the document a `SharedController` holds.
pub(super) type IdOf<C> = <<C as SharedController>::Document as Stored>::Id;

/// A controller this instance shares among all that use it - of an agent, a user, a workspace or
/// a project -, which follows the changes of its document made elsewhere. A personality is shared
/// too, but follows nothing: no change of one is announced, and it is read anew whenever it is
/// asked for (`ControllerManager::live_personality`).
#[async_trait]
pub(super) trait SharedController: Send + Sync + 'static {
    /// The kind of document it holds.
    type Document: Stored<Within = NoEntity>;

    /// What it is read as when it is handed out: its document, or what it holds with it - the
    /// user's profile, theirs where the record is the system's (issue 176).
    type Shown: Stored;

    /// The id of the document whose change `event` announces, if it is one this kind follows: by
    /// default an update of its document.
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

    /// Reads the document anew as stored, in the kernel's name and under the lock of its changes,
    /// so that a change of this instance under way is not set back: for a change announced about
    /// it, and for changes whose announcements were lost (issue 502). An announcement need not
    /// carry what it changed - a new access list does not -, and one of this instance's own changes
    /// coming back changes nothing.
    ///
    /// # Errors
    /// Whatever the store reports; it is then unchanged.
    async fn reload(&self) -> StoreResult<()>;
}

/// What makes the controllers of one kind: of what they are made, and how - the one recipe of its
/// kind, given to its `SharedControllers` as they are made.
#[async_trait]
pub(super) trait ControllerLoader<C: SharedController>: Send + Sync {
    /// The controller of `id`, made of its document as stored, read in the kernel's name.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the document no longer exists, or whatever else the store
    /// reports.
    async fn load(&self, id: IdOf<C>) -> StoreResult<C>;
}

/// The shared controllers of one kind in this instance: held weakly in their registry, made by
/// their kind's loader once however many ask at the same time, following the kind's events from
/// the start (`follow`), and handed out only to a context that may read what each shows, as its
/// store asks it (`controller`).
pub(super) struct SharedControllers<C: SharedController> {
    registry: Arc<LiveRegistry<IdOf<C>, C>>,
    loader: Box<dyn ControllerLoader<C>>,
    /// What the store asks of whoever reads what a controller shows, asked at every hand-out.
    policies: Policies,
}

impl<C: SharedController> Debug for SharedControllers<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = <C::Document as Stored>::KIND;
        f.debug_struct("SharedControllers").field("kind", &kind).finish_non_exhaustive()
    }
}

impl<C: SharedController> SharedControllers<C> {
    /// None yet, each made by `loader` as it is first asked for, and handed out as `policies` let
    /// read what it shows.
    pub(super) fn new(loader: impl ControllerLoader<C> + 'static, policies: &Policies) -> Self {
        Self { registry: Arc::default(), loader: Box::new(loader), policies: policies.clone() }
    }

    /// Follows `events` for the live controllers of its kind, in a task of its own, until the bus
    /// closes: the one an event is about (`SharedController::changed`), if one lives, reads its
    /// document anew; events the receiver fell behind on are made up for by reading every live
    /// one anew (issue 502). Called once, at the start, before any controller is loaded, so that
    /// nothing announced after a load is missed; an event that arrives while a controller is
    /// being loaded waits for it, since the registry is held meanwhile.
    pub(super) fn follow(&self, events: Receiver<Arc<GlobalEvent>>) {
        tokio::spawn(Self::following(Arc::clone(&self.registry), events));
    }

    /// The controller of `id` - the one that lives, or made once by the loader, however many ask
    /// at the same time -, handed to `ctx` only if it may read what it shows
    /// (`caelumora_store::require_readable`, issue 659), at every hand-out, also of one that lives
    /// already. The one way a controller leaves it: the kernel reading for itself says so, with
    /// `SecurityContext::system()`.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the document no longer exists, and equally if `ctx` may not read
    /// what it shows; whatever else the store reports.
    pub(super) async fn controller(
        &self,
        ctx: &SecurityContext,
        id: IdOf<C>,
    ) -> StoreResult<Arc<C>> {
        let controller = self.registry.get_or_load(id.clone(), || self.loader.load(id)).await?;
        caelumora_store::require_readable(&self.policies, ctx, &*controller.shown()).await?;
        Ok(controller)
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

    /// Has the live controller `event` announces a change of read it anew, if one lives.
    async fn reload_changed(registry: &LiveRegistry<IdOf<C>, C>, event: &GlobalEvent) {
        let Some(id) = C::changed(event) else { return };
        // Read anew without holding the registry.
        if let Some(controller) = registry.live(&id).await {
            if let Err(e) = controller.reload().await {
                let kind = <C::Document as Stored>::KIND;
                warn!(%kind, %id, "A change made elsewhere could not be taken over: {e}");
            }
        }
    }

    /// Has every live controller read anew as stored. One that cannot be read is logged and stays
    /// as it was.
    async fn catch_up(registry: &LiveRegistry<IdOf<C>, C>) {
        for controller in registry.all_live().await {
            if let Err(e) = controller.reload().await {
                let kind = <C::Document as Stored>::KIND;
                warn!(%kind, id = %controller.id(), "It could not be read again: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arc_swap::ArcSwap;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::{Agent, AgentId};
    use caelumora_domain::project::{Project, ProjectId};
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::StoreError;
    use caelumora_domain::user::UserId;
    use caelumora_domain::value::name::Name;
    use caelumora_security::OwnershipPolicy;
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStore, EntityStores, Persistence};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::broadcast::{self, Sender};
    use tokio::{task, time};
    use uuid::Uuid;

    /// A controller of a document of kind `T` as a test holds it: the document as last read, and
    /// how often it was read anew.
    struct Held<T> {
        document: ArcSwap<T>,
        store: Arc<dyn EntityStore<T>>,
        reloads: AtomicUsize,
    }

    impl<T> Held<T> {
        /// How often it read its document anew.
        fn reloads(&self) -> usize {
            self.reloads.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl<T: Stored<Within = NoEntity>> SharedController for Held<T> {
        type Document = T;
        type Shown = T;

        fn id(&self) -> T::Id {
            self.document.load().id()
        }

        fn shown(&self) -> Arc<T> {
            self.document.load_full()
        }

        async fn reload(&self) -> StoreResult<()> {
            let read = self.store.get(&SecurityContext::system(), self.id()).await?;
            self.document.store(Arc::new(read));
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
    impl<T: Stored<Within = NoEntity>> ControllerLoader<Held<T>> for Loader<T> {
        async fn load(&self, id: T::Id) -> StoreResult<Held<T>> {
            task::yield_now().await;
            let document = self.store.get(&SecurityContext::system(), id).await?;
            self.loads.fetch_add(1, Ordering::SeqCst);
            Ok(Held {
                document: ArcSwap::from_pointee(document),
                store: Arc::clone(&self.store),
                reloads: AtomicUsize::new(0),
            })
        }
    }

    /// The shared controllers of `store`, handed out as `policies` let, and how often their loader
    /// made one.
    fn shared<T: Stored<Within = NoEntity>>(
        store: &Arc<dyn EntityStore<T>>,
        policies: &Policies,
    ) -> (SharedControllers<Held<T>>, Arc<AtomicUsize>) {
        let loads = Arc::new(AtomicUsize::new(0));
        let loader = Loader { store: Arc::clone(store), loads: Arc::clone(&loads) };
        (SharedControllers::new(loader, policies), loads)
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

    /// Waits until `done` holds, as the following works in a task of its own.
    async fn eventually(done: impl Fn() -> bool) {
        time::timeout(Duration::from_secs(2), async {
            while !done() {
                time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("in time");
    }

    /// Issue 659: a controller is made once however many ask at the same time, and handed out only
    /// to whom may read what it shows - at every hand-out, also of one that lives already -, the
    /// kernel reading in its own name; one whose document is not there is not found.
    #[tokio::test]
    async fn a_controller_is_made_once_and_handed_out_to_whom_may_read_it() {
        let policies = Policies::by_default_rules(Arc::new(OwnershipPolicy::new()));
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let owner = ActorId::User(UserId::new());
        let helper = agent(&stores, "helper", owner).await;
        let (controllers, loads) = shared(&stores.agents, &policies);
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

    /// Issue 121: once it follows, a live controller reads its document anew on every change
    /// announced about it - none of another id, nor of another kind's document of the same id.
    #[tokio::test]
    async fn a_live_controller_reads_anew_what_is_announced_about_it() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let owner = ActorId::User(UserId::new());
        let (events, receiver) = broadcast::channel(16);
        let (controllers, _) = shared(&stores.agents, &policies);
        controllers.follow(receiver);
        let system = SecurityContext::system();
        let helper = agent(&stores, "helper", owner).await;
        let last = agent(&stores, "last", owner).await;
        let helper = controllers.controller(&system, helper.id).await.unwrap();
        let last = controllers.controller(&system, last.id).await.unwrap();

        let same_id = ProjectId::from(Uuid::from(helper.id()));
        let name = Name::new("renamed").unwrap();
        events.send(Arc::new(GlobalEvent::renamed::<Project>(&same_id, &name))).unwrap();
        renamed(&events, AgentId::new());
        renamed(&events, helper.id());
        // Read in order: once the last is read anew, so is everything before it.
        renamed(&events, last.id());

        eventually(|| last.reloads() == 1).await;
        assert_eq!(helper.reloads(), 1, "for the one change announced about it");
    }

    /// Issues 502 and 694: a kind that lost announcements has every live controller of it read
    /// anew, and no controller of another kind, which follows by a subscription of its own.
    #[tokio::test]
    async fn a_kind_that_lost_announcements_reads_its_own_anew_and_no_others() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let owner = ActorId::User(UserId::new());
        let (agent_events, agent_receiver) = broadcast::channel(1);
        let (_project_events, project_receiver) = broadcast::channel(16);
        let (agents, _) = shared(&stores.agents, &policies);
        let (projects, _) = shared(&stores.projects, &policies);
        agents.follow(agent_receiver);
        projects.follow(project_receiver);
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

        // Caught up, then read anew for the last: everything of the lag is done.
        eventually(|| helper.reloads() == 2).await;
        assert_eq!(other.reloads(), 1, "every live one of the kind read anew");
        assert_eq!(project.reloads(), 0, "none of another kind");
    }
}
