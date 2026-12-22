//! `MemoryController`: the one writer of an agent's memory in this instance.
//!
//! It reads the memory, hands out the numbers of its new entries and applies the changes of a turn
//! to it, one write after another. Its manager keeps the lifecycle of memories and hands the
//! controllers out.
//!
//! An agent takes part in several channels, and agents of user or global scope in several
//! sessions, each with an actor of its own, whose turns write to the one memory of the agent. A
//! number is handed out when a turn remembers, not when it completes: several turns may remember
//! at the same time, and each needs its number at once to tell the model. The number is stored in
//! the memory as it is handed out, so that a controller made anew, or one of another process,
//! counts on from it. Every write is made under the controller's lock on the memory as stored then,
//! and made again on the memory read again where another process wrote it meanwhile, so that no
//! turn overwrites another's changes. What is stored is announced, without what changed, to
//! whoever may read the memory: its owner.

use crate::memory::{AgentMemory, AgentMemoryId, MemoryChange, MemoryId, MemoryOrigin};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::event::{Announcing, GlobalEvent};
use caelumora_domain::message::MessageId;
use caelumora_domain::store::{StoreError, StoreResult, StoreResultExt, Stored};
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_events::bus::EventBus;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use std::fmt;
use std::future;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::debug;

/// The writer of one agent's memory in this instance.
pub(crate) struct MemoryController {
    agent: AgentId,
    /// The memories made, each made announced.
    memories: Arc<Lifecycle<AgentMemory>>,
    /// The agents, whose owners their memories belong to.
    agents: Arc<dyn EntityStore<Agent>>,
    /// Where a write to a memory made is announced.
    events: Arc<EventBus>,
    /// Held while a write is made and stored.
    write: Mutex<()>,
}

impl fmt::Debug for MemoryController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryController").field("agent", &self.agent).finish_non_exhaustive()
    }
}

impl MemoryController {
    /// The writer of the memory of `agent`, kept by `memories`, of the agents `agents` holds,
    /// announcing what it stores on `events`.
    pub fn new(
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
            write: Mutex::new(()),
        }
    }

    /// The memory as it is stored, read in `context`.
    ///
    /// While nothing is stored, it is an empty one of the agent's owner, as it is made by the first
    /// write. The owner is read in the kernel's name; an agent that is gone has none, and the store
    /// makes a memory of nobody for nobody.
    ///
    /// # Errors
    /// Whatever the store reports, but that there is none.
    pub async fn read(&self, context: &SecurityContext) -> StoreResult<AgentMemory> {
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

    /// A number for a new entry, never handed out before, stored in the memory in `context`.
    ///
    /// # Errors
    /// Whatever the store reports, as for `apply`.
    pub async fn reserve_id(&self, context: &SecurityContext) -> StoreResult<MemoryId> {
        self.change(context, |mut memory| {
            let id = memory.ledger.reserve();
            future::ready(Ok((id, Some(memory))))
        })
        .await
    }

    /// Has `check` judge a copy of the memory as stored now, and applies and stores the changes it
    /// answers, made at `origin` in a turn that ended with message `after`, in `context`.
    ///
    /// The memory is read and written as `change` does, and judged again where it is read again.
    /// Nothing is changed if `check` refuses or storing fails.
    ///
    /// # Errors
    /// What `check` answers, or whatever the store reports:
    /// *   `PermissionDenied` for the work of another than the agent's owner, which makes it none;
    /// *   `Validation` for an agent that is gone;
    /// *   `Conflict` for a memory that is stored but cannot be read in `context`.
    pub async fn apply<E, Judged>(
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
        let count = self
            .change(context, |mut memory| {
                let judged = check(memory.clone());
                let origin = origin.clone();
                async move {
                    let changes = judged.await?;
                    let count = changes.len();
                    for MemoryChange(change) in changes {
                        memory.ledger.push(change, origin.clone(), after);
                    }
                    Ok::<_, E>((count, (count > 0).then_some(memory)))
                }
            })
            .await?;
        if count > 0 {
            debug!("Applied {} changes to the memory of agent {}", count, self.agent);
        }
        Ok(())
    }

    /// Stores the memory as `change` makes it of the memory as stored now, read in `context` under
    /// the lock, in `context`, and answers what `change` answers with it.
    ///
    /// `change` answers no memory to store nothing. A memory not stored yet is made. Where another
    /// process changed it meanwhile, or made it where it was not stored yet, the memory is read
    /// again and `change` asked again, as every writer of a document writes. What is stored is
    /// announced: `created` for a memory made, `updated` without what changed for one changed.
    ///
    /// # Errors
    /// What `change` answers, or whatever the store reports; `Conflict` for a memory that is
    /// stored but cannot be read in `context`.
    async fn change<T, E, Changed>(
        &self,
        context: &SecurityContext,
        mut change: impl FnMut(AgentMemory) -> Changed,
    ) -> Result<T, E>
    where
        E: From<StoreError>,
        Changed: Future<Output = Result<(T, Option<AgentMemory>), E>>,
    {
        let agent = self.agent;
        let _writing = self.write.lock().await;
        let mut taken = false;
        loop {
            let memory = self.read(context).await?;
            // What was never stored carries the revision before the first.
            let made = memory.record.revision() == Default::default();
            if made && taken {
                let unread = format!("the memory of agent {agent} cannot be read to change it");
                return Err(StoreError::Conflict(unread).into());
            }
            let (answer, changed) = change(memory).await?;
            let Some(mut memory) = changed else {
                return Ok(answer);
            };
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
                return Ok(answer);
            }
            taken = made;
        }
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
    use caelumora_events::bus::SubscriptionTopic;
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
        let context = SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner);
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
            let texts = memory.ledger.current().into_iter().map(|m| m.text).collect();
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
        let texts: Vec<_> = stored.ledger.current().into_iter().map(|m| m.text).collect();
        assert_eq!(texts, ["first", "elsewhere", "mine"], "neither commit lost");
    }

    /// A number reserved is stored: whoever hands out the next counts on from it, in another
    /// process or anew, though no entry of it was committed.
    #[tokio::test]
    async fn a_number_reserved_is_counted_on_from_by_every_process() {
        let policies = Policies::permitting_all();
        let owner = ActorId::User(UserId::new());
        let (memories, agents, agent) = with_agent_of(owner, &policies).await;
        let events = Arc::new(EventBus::new(&policies));
        let context = SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner);
        let here = keeper(&memories, &agents, Arc::clone(&events));
        let there = keeper(&memories, &agents, Arc::clone(&events));

        let first = here.controller(agent).await.reserve_id(&context).await.unwrap();
        let second = there.controller(agent).await.reserve_id(&context).await.unwrap();
        let anew = keeper(&memories, &agents, events);
        let third = anew.controller(agent).await.reserve_id(&context).await.unwrap();

        let reserved = [first, second, third];
        assert_eq!(reserved, [MemoryId(1), MemoryId(2), MemoryId(3)], "each counts on");
        let stored = anew.controller(agent).await.read(&context).await.unwrap();
        assert!(stored.ledger.current().is_empty(), "nothing committed");
        assert!(stored.ledger.is_new(MemoryId(3)), "but each number kept");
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
        let context = SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner);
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
        let in_the_name_of =
            |owner: ActorId| SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner);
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

    /// Another's work reserves no number: it may not make the memory, as it may not commit to it.
    #[tokio::test]
    async fn another_s_work_reserves_no_number() {
        let access_policy = Arc::new(OwnershipPolicy::new());
        let policies = Policies::new(access_policy, Arc::new(ConfidentialityRules::default()));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let (memories, agents, agent) = with_agent_of(alice, &policies).await;
        let manager = keeper(&memories, &agents, Arc::new(EventBus::new(&policies)));
        let his = SecurityContext::new(bob).next(ActorId::Agent(agent), bob, bob);

        let refused = manager.controller(agent).await.reserve_id(&his).await;

        assert!(matches!(refused, Err(StoreError::PermissionDenied(_))), "{refused:?}");
        let stored = memories.get(&SecurityContext::system(), AgentMemoryId::of(agent)).await;
        assert!(matches!(stored, Err(StoreError::NotFound { .. })), "no memory made: {stored:?}");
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
        let as_user = |user| SecurityContext::new(ActorId::User(user));
        let mut hers = events.subscribe(as_user(alice), vec![SubscriptionTopic::All]);
        let mut his = events.subscribe(as_user(bob), vec![SubscriptionTopic::All]);
        let owner = ActorId::User(alice);
        let context = SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner);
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
