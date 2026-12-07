//! `MemoryController`: the one writer of an agent's memory in this instance (issue 677) - it reads
//! the memory, hands out the numbers of its new entries and applies the changes of a turn to it,
//! one commit after another. Its manager keeps the lifecycle of memories and hands the controllers
//! out, one per agent served in this instance.
//!
//! An agent takes part in several channels, and agents of user or global scope in several
//! sessions, each with an actor of its own, whose turns commit to the one memory of the agent. The
//! controller keeps the number the next entry gets and a lock under which one commit after another
//! is checked and applied to the memory as it is stored then, so that no turn overwrites another's
//! changes. The number is handed out when a turn remembers, not when it completes: several turns
//! may remember at the same time, and each needs its number at once to tell the model. It begins
//! from the memory as stored, read in the kernel's name - a number tells nothing of what is
//! remembered -, and is raised to what a commit finds stored, so that it never falls behind what
//! another process wrote. A commit stored is then announced, without what it changed, to whoever
//! may read the memory - its owner -, as every writer of a document announces what it stored.

use crate::memory::{AgentMemory, AgentMemoryId, MemoryChange, MemoryId, MemoryOrigin};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::event::{Announcing, GlobalEvent};
use caelumora_domain::message::MessageId;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_kernel::event::EventBus;
use caelumora_kernel::lifecycle::Lifecycle;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use tokio::sync::{Mutex, OnceCell};
use tracing::debug;

/// The writer of one agent's memory in this instance: its numbers and its lock.
pub(crate) struct MemoryController {
    agent: AgentId,
    /// The memories made, each made announced.
    memories: Arc<Lifecycle<AgentMemory>>,
    /// The agents, whose owners their memories belong to.
    agents: Arc<dyn EntityStore<Agent>>,
    /// Where a commit to a memory made is announced.
    events: Arc<EventBus>,
    /// The number the next entry gets, once begun.
    next_id: AtomicU32,
    /// Set once the number was begun from the memory as stored.
    begun: OnceCell<()>,
    /// Held while a commit is checked, applied and stored.
    write: Mutex<()>,
}

impl fmt::Debug for MemoryController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryController").field("agent", &self.agent).finish_non_exhaustive()
    }
}

impl MemoryController {
    /// The writer of the memory of `agent`, kept by `memories`, of the agents `agents` holds,
    /// announcing what it stores on `events`. Made by the `MemoryManager`, one per agent.
    pub(crate) fn new(
        agent: AgentId,
        memories: &Arc<Lifecycle<AgentMemory>>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: &Arc<EventBus>,
    ) -> Self {
        Self {
            agent,
            memories: Arc::clone(memories),
            agents: Arc::clone(agents),
            events: Arc::clone(events),
            next_id: AtomicU32::new(0),
            begun: OnceCell::new(),
            write: Mutex::new(()),
        }
    }

    /// The memory as it is stored, read in `context`; while it remembers nothing, an empty one of
    /// the agent's owner, read in the kernel's name (issue 641) - nobody's for an agent that is
    /// gone, which the store makes for nobody -, as it is made once it remembers something
    /// (`apply`).
    ///
    /// # Errors
    /// Whatever the store reports, but that there is none.
    pub(crate) async fn read(&self, context: &SecurityContext) -> StoreResult<AgentMemory> {
        let agent = self.agent;
        let stored =
            self.memories.store().get(context, AgentMemoryId::of(agent)).await.optional()?;
        match stored {
            Some(memory) => Ok(memory),
            None => {
                let theirs = self.agents.get(&SecurityContext::system(), agent).await.optional()?;
                let owner =
                    theirs.map_or(ActorId::None, |agent| agent.security_attributes.owner_id);
                Ok(AgentMemory::new(agent, owner))
            }
        }
    }

    /// A number for a new entry, never handed out before.
    ///
    /// # Errors
    /// Whatever the store reports as the memory is read to begin the numbers.
    pub(crate) async fn reserve_id(&self) -> StoreResult<MemoryId> {
        self.begin().await?;
        Ok(MemoryId(self.next_id.fetch_add(1, Ordering::SeqCst)))
    }

    /// Whether `id` was handed out for a new entry (`reserve_id`).
    ///
    /// # Errors
    /// As `reserve_id`.
    pub(crate) async fn is_reserved(&self, id: MemoryId) -> StoreResult<bool> {
        self.begin().await?;
        Ok(id.0 < self.next_id.load(Ordering::SeqCst))
    }

    /// Has `check` judge the memory as it is stored now - a copy of it -, read in `context` under
    /// the lock, and applies the changes it answers, made at `origin` in a turn that ended with
    /// message `after`, and stores them, in `context`: one commit after another. A memory not
    /// stored yet is made (`read`). Changed meanwhile by another process (`StoreError::Outdated`,
    /// issue 492) - or made, where it was not stored yet -, the memory is read again and judged
    /// again, and the changes `check` then answers applied to it, as every writer of a document
    /// writes. Nothing is changed if `check` refuses or storing fails. What is stored is announced:
    /// `created` for a memory made, `updated` without what changed for one changed.
    ///
    /// # Errors
    /// What `check` answers, or whatever the store reports - `PermissionDenied` for the work of
    /// another than the agent's owner, which makes it none (issue 641), `Validation` for an agent
    /// that is gone -; `Conflict` for a memory that is stored but cannot be read in `context`.
    pub(crate) async fn apply<E, Judged>(
        &self,
        context: &SecurityContext,
        origin: MemoryOrigin,
        after: MessageId,
        mut check: impl FnMut(AgentMemory) -> Judged,
    ) -> Result<(), E>
    where
        E: From<StoreError>,
        Judged: Future<Output = Result<Vec<MemoryChange>, E>>,
    {
        self.begin().await?;
        let agent = self.agent;
        let _writing = self.write.lock().await;
        let mut taken = false;
        loop {
            let mut memory = self.read(context).await?;
            // What was never stored carries the revision before the first.
            let made = memory.record.revision() == Default::default();
            if made && taken {
                let unread = format!("the memory of agent {agent} cannot be read to change it");
                return Err(StoreError::Conflict(unread).into());
            }
            self.next_id.fetch_max(memory.chain.next_id().0, Ordering::SeqCst);
            let changes = check(memory.clone()).await?;
            if changes.is_empty() {
                return Ok(());
            }
            let count = changes.len();
            for MemoryChange(change) in changes {
                memory.chain.push(change, origin.clone(), after);
            }
            // Made, it is announced by its lifecycle; changed, here, without what changed.
            let written = if made {
                self.memories.create(context, &mut memory).await.created()?
            } else {
                let written = self.memories.store().update(context, &mut memory).await.written()?;
                if written.is_some() {
                    let event = GlobalEvent::updated::<AgentMemory>(&memory.address(), &());
                    self.events.announce(event, &memory);
                }
                written
            };
            if written.is_some() {
                debug!("Applied {} changes to the memory of agent {}", count, agent);
                return Ok(());
            }
            taken = made;
        }
    }

    /// Begins the numbers from the memory as stored, read in the kernel's name, once.
    async fn begin(&self) -> StoreResult<()> {
        self.begun
            .get_or_try_init(async || {
                let next_id = self.read(&SecurityContext::system()).await?.chain.next_id().0;
                self.next_id.fetch_max(next_id, Ordering::SeqCst);
                Ok::<_, StoreError>(())
            })
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::MemoryManager;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::ledger::Change;
    use caelumora_domain::user::UserId;
    use caelumora_kernel::event::SubscriptionTopic;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::{AccessPolicy, ActionType, OwnershipPolicy, Policies, Verb};
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStores, Persistence};
    use serde_json::Value;
    use std::future;
    use std::sync::Mutex as StdMutex;

    /// The keeper of the memories `memories` holds, of the agents `agents` holds, announcing on
    /// `events`, by a lifecycle of its own.
    fn keeper(
        memories: &Arc<dyn EntityStore<AgentMemory>>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> MemoryManager {
        let lifecycle = Lifecycle::permitting(memories, Arc::<EventBus>::clone(&events));
        MemoryManager::new(lifecycle, agents, events)
    }

    /// The change that remembers `text` as entry `id`.
    fn remember(id: MemoryId, text: &str) -> MemoryChange {
        let classification = Classification::CHANNEL_DEFAULT;
        MemoryChange(Change::Add { id, text: text.to_string(), classification })
    }

    /// The changes `changes`, answered by a check that judges nothing.
    fn judged(changes: Vec<MemoryChange>) -> impl FnMut(AgentMemory) -> Ready {
        move |_| future::ready(Ok(changes.clone()))
    }

    type Ready = future::Ready<StoreResult<Vec<MemoryChange>>>;

    /// The memories and the agents of one store under `policies`, with an agent of `owner` among
    /// them.
    async fn with_agent_of(
        owner: ActorId,
        policies: &Policies,
    ) -> (Arc<dyn EntityStore<AgentMemory>>, Arc<dyn EntityStore<Agent>>, AgentId) {
        let persistence = Persistence::in_memory();
        let stores = EntityStores::open(&persistence, policies).unwrap();
        let agent = stored_agent(&stores, "helper", make_personality("plain"), owner).await;
        let memories = persistence.entity_store::<AgentMemory>(policies).unwrap();
        (memories, stores.agents, agent.id)
    }

    /// Issue 518: a commit that finds the memory changed by another process meanwhile reads it
    /// again, judges it again and applies its changes to it, so that neither is lost.
    #[tokio::test]
    async fn a_commit_outdated_by_another_process_is_judged_and_made_again() {
        let policies = Policies::permitting_all();
        let owner = ActorId::User(UserId::new());
        let (memories, agents, agent) = with_agent_of(owner, &policies).await;
        let events = Arc::new(EventBus::new(&policies));
        // Two processes, each with a keeper of its own, on one store.
        let here = keeper(&memories, &agents, Arc::clone(&events));
        let there = keeper(&memories, &agents, events);
        let context = SecurityContext::new(owner, Default::default(), Default::default()).next(
            ActorId::Agent(agent),
            owner,
            owner,
        );
        let origin = MemoryOrigin::default();
        let first = vec![remember(MemoryId(1), "first")];
        here.controller(agent)
            .await
            .apply(&context, origin.clone(), MessageId::new(), judged(first))
            .await
            .unwrap();

        // What each judgement saw.
        let seen: StdMutex<Vec<Vec<String>>> = StdMutex::new(Vec::new());
        let mine = remember(MemoryId(3), "mine");
        let mine_here = here.controller(agent).await;
        let commit = mine_here.apply(&context, origin.clone(), MessageId::new(), |memory| {
            let mine = mine.clone();
            let texts = memory.chain.current().into_iter().map(|m| m.text).collect();
            let first_judgement = {
                let mut seen = seen.lock().unwrap();
                seen.push(texts);
                seen.len() == 1
            };
            let (there, context, origin) = (&there, &context, &origin);
            async move {
                if first_judgement {
                    // Another process commits while this one judges what it read before.
                    let elsewhere = judged(vec![remember(MemoryId(2), "elsewhere")]);
                    let theirs = there.controller(agent).await;
                    theirs.apply(context, origin.clone(), MessageId::new(), elsewhere).await?;
                }
                Ok::<_, StoreError>(vec![mine])
            }
        });
        commit.await.unwrap();

        assert_eq!(
            *seen.lock().unwrap(),
            [vec!["first".to_string()], vec!["first".to_string(), "elsewhere".to_string()]],
            "judged again on the memory read again"
        );
        let stored = here.controller(agent).await.read(&context).await.unwrap();
        let texts: Vec<_> = stored.chain.current().into_iter().map(|m| m.text).collect();
        assert_eq!(texts, ["first", "elsewhere", "mine"], "neither commit lost");
    }

    /// A policy that lets everybody do anything but read a memory.
    #[derive(Debug)]
    struct Unreadable;

    #[async_trait]
    impl AccessPolicy for Unreadable {
        async fn check(&self, _context: &SecurityContext, action: ActionType<'_>) -> bool {
            let ActionType::Entity { kind, verb, .. } = action else { return true };
            kind != AgentMemory::KIND || verb != Verb::Get
        }
    }

    /// A memory that is stored but that the work may not read is not taken for one never made: the
    /// commit fails as a conflict rather than making it again and again.
    #[tokio::test]
    async fn a_memory_the_work_may_not_read_is_a_conflict_not_made_again() {
        let policies = Policies::by_default_rules(Arc::new(Unreadable));
        let owner = ActorId::User(UserId::new());
        let (memories, agents, agent) = with_agent_of(owner, &policies).await;
        let manager = keeper(&memories, &agents, Arc::new(EventBus::new(&policies)));
        let context = SecurityContext::new(owner, Default::default(), Default::default()).next(
            ActorId::Agent(agent),
            owner,
            owner,
        );
        let origin = MemoryOrigin::default();
        let first = judged(vec![remember(MemoryId(1), "first")]);
        manager
            .controller(agent)
            .await
            .apply(&context, origin.clone(), MessageId::new(), first)
            .await
            .unwrap();

        let again = judged(vec![remember(MemoryId(2), "again")]);
        let refused =
            manager.controller(agent).await.apply(&context, origin, MessageId::new(), again).await;
        assert!(matches!(refused, Err(StoreError::Conflict(_))), "{refused:?}");
    }

    /// Issue 641: a memory is made its agent's owner's, which the work of another may not make.
    #[tokio::test]
    async fn another_s_work_makes_no_memory() {
        let access_policy = Arc::new(OwnershipPolicy::new());
        let policies = Policies::new(access_policy, Arc::new(ConfidentialityRules::default()));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let (memories, agents, agent) = with_agent_of(alice, &policies).await;
        let manager = keeper(&memories, &agents, Arc::new(EventBus::new(&policies)));
        let in_the_name_of = |owner: ActorId| {
            SecurityContext::new(owner, Default::default(), Default::default()).next(
                ActorId::Agent(agent),
                owner,
                owner,
            )
        };
        let origin = MemoryOrigin::default();
        let hers = judged(vec![remember(MemoryId(1), "hers")]);
        let as_alice = in_the_name_of(alice);
        manager
            .controller(agent)
            .await
            .apply(&as_alice, origin.clone(), MessageId::new(), hers)
            .await
            .unwrap();

        let his = judged(vec![remember(MemoryId(2), "his")]);
        let refused = manager
            .controller(agent)
            .await
            .apply(&in_the_name_of(bob), origin, MessageId::new(), his)
            .await;
        assert!(matches!(refused, Err(StoreError::PermissionDenied(_))), "{refused:?}");
    }

    /// What a commit stored is announced to whoever may read the memory - its owner -, without
    /// what it changed: made, then changed.
    #[tokio::test]
    async fn what_a_commit_stored_is_announced_to_the_memorys_owner() {
        let access_policy = Arc::new(OwnershipPolicy::new());
        let policies = Policies::new(access_policy, Arc::new(ConfidentialityRules::default()));
        let (alice, bob) = (UserId::new(), UserId::new());
        let (memories, agents, agent) = with_agent_of(ActorId::User(alice), &policies).await;
        let events = Arc::new(EventBus::new(&policies));
        let manager = keeper(&memories, &agents, Arc::clone(&events));
        let as_user = |user| {
            SecurityContext::new(ActorId::User(user), Default::default(), Default::default())
        };
        let mut hers = events.subscribe(as_user(alice), vec![SubscriptionTopic::All]);
        let mut his = events.subscribe(as_user(bob), vec![SubscriptionTopic::All]);
        let owner = ActorId::User(alice);
        let context = SecurityContext::new(owner, Default::default(), Default::default()).next(
            ActorId::Agent(agent),
            owner,
            owner,
        );
        let origin = MemoryOrigin::default();
        for (id, text) in [(1, "first"), (2, "second")] {
            let changes = judged(vec![remember(MemoryId(id), text)]);
            manager
                .controller(agent)
                .await
                .apply(&context, origin.clone(), MessageId::new(), changes)
                .await
                .unwrap();
        }

        let changes: Vec<EntityChange> = hers
            .drain()
            .await
            .iter()
            .filter_map(|event| event.about::<AgentMemory>().map(|(_, change)| change.clone()))
            .collect();
        assert_eq!(changes, [EntityChange::Created, EntityChange::Updated(Value::Null)]);
        assert!(his.drain().await.is_empty(), "nobody else hears of it");
    }
}
