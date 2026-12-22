//! `NotesController`: the one writer of the notes of an agent in a channel in this instance.
//!
//! It reads them, hands out the numbers of new notes and applies the changes of a turn to them, one
//! write after another. Its manager keeps the lifecycle of notes and hands the controllers out.
//!
//! One actor of an agent writes its notes in a channel, but its turns in the channel's threads may
//! run at the same time: one set aside, waiting for a person, while another is taken. A number is
//! handed out when a turn notes, not when it completes, so that two turns never give the same. It
//! is stored in the notes as it is handed out, so that a controller made anew, or one of another
//! process, counts on from it. Every write is made under the controller's lock on the notes as
//! stored then, and made again on the notes read again where another process wrote them meanwhile,
//! so that no turn overwrites another's changes. What is stored is announced, without what changed,
//! to whoever may read the document: the agent's owner. A commit is announced besides to whoever
//! reads the channel, as the channel's `NOTES_CHANGED`, so that whoever shows its board reads it
//! again.

use crate::note::{AgentNotes, AgentNotesId, NoteChange, NoteId, NoteKind};
use crate::NOTES_CHANGED;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::channel::{Channel, ChannelId};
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

/// The writer of the notes of one agent in one channel in this instance.
pub(crate) struct NotesController {
    agent: AgentId,
    channel: ChannelId,
    /// The notes made, each made announced.
    notes: Arc<Lifecycle<AgentNotes>>,
    /// The agents, whose owners their notes belong to.
    agents: Arc<dyn EntityStore<Agent>>,
    /// Where a write is announced.
    events: Arc<EventBus>,
    /// Held while a write is made and stored.
    write: Mutex<()>,
}

impl fmt::Debug for NotesController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotesController")
            .field("agent", &self.agent)
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

impl NotesController {
    /// The writer of the notes of `agent` in `channel`, kept by `notes`, of the agents `agents`
    /// holds, announcing what it stores on `events`.
    pub fn new(
        (agent, channel): (AgentId, ChannelId),
        notes: &Arc<Lifecycle<AgentNotes>>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: &Arc<EventBus>,
    ) -> Self {
        Self {
            agent,
            channel,
            notes: Arc::clone(notes),
            agents: Arc::clone(agents),
            events: Arc::clone(events),
            write: Mutex::new(()),
        }
    }

    /// The notes as they are stored, read in `context`.
    ///
    /// While nothing is stored, they are empty ones of the agent's owner, as they are made by the
    /// first write. The owner is read in the kernel's name; an agent that is gone has none, and the
    /// store makes notes of nobody for nobody.
    ///
    /// # Errors
    /// Whatever the store reports, but that there are none.
    pub async fn read(&self, context: &SecurityContext) -> StoreResult<AgentNotes> {
        let (agent, channel) = (self.agent, self.channel);
        let stored = self.notes.store().get(context, AgentNotesId::of(agent, channel)).await;
        match stored.optional()? {
            Some(notes) => Ok(notes),
            None => {
                let theirs = self.agents.get(&SecurityContext::system(), agent).await.optional()?;
                let owner =
                    theirs.map_or(ActorId::None, |agent| agent.security_attributes.owner_id);
                Ok(AgentNotes::new(agent, channel, owner))
            }
        }
    }

    /// A number for a new note of `kind`, never handed out before, stored in the notes in
    /// `context`.
    ///
    /// # Errors
    /// Whatever the store reports, as for `apply`.
    pub async fn reserve_id(
        &self,
        context: &SecurityContext,
        kind: NoteKind,
    ) -> StoreResult<NoteId> {
        self.change(context, |mut notes| {
            let id = notes.ledger_mut(kind).reserve();
            future::ready(Ok((id, Some(notes))))
        })
        .await
    }

    /// Has `check` judge a copy of the notes as stored now, and applies and stores the changes it
    /// answers, made in a turn that ended with message `after`, in `context`.
    ///
    /// The notes are read and written as `change` does, and judged again where they are read
    /// again. Nothing is changed if `check` refuses or storing fails. A commit stored is announced
    /// besides to the readers of `in_channel`, the channel's document, as its `NOTES_CHANGED`.
    ///
    /// # Errors
    /// What `check` answers, or whatever the store reports:
    /// *   `PermissionDenied` for the work of another than the agent's owner, which makes them
    ///     none;
    /// *   `Validation` for an agent that is gone;
    /// *   `Conflict` for notes that are stored but cannot be read in `context`.
    pub async fn apply<E, Judged>(
        &self,
        context: &SecurityContext,
        after: MessageId,
        in_channel: &Channel,
        mut check: impl FnMut(AgentNotes) -> Judged,
    ) -> Result<(), E>
    where
        E: From<StoreError>,
        Judged: Future<Output = Result<Vec<NoteChange>, E>>,
    {
        let count = self
            .change(context, |mut notes| {
                let judged = check(notes.clone());
                async move {
                    let changes = judged.await?;
                    let count = changes.len();
                    for NoteChange { kind, change } in changes {
                        notes.ledger_mut(kind).push(change, (), after);
                    }
                    Ok::<_, E>((count, (count > 0).then_some(notes)))
                }
            })
            .await?;
        if count > 0 {
            let (agent, channel) = (self.agent, self.channel);
            debug!("Applied {} changes to the notes of agent {} in {}", count, agent, channel);
            let address = (in_channel.session_id, in_channel.id);
            let changed = GlobalEvent::custom::<Channel>(&address, NOTES_CHANGED, &agent);
            self.events.announce(changed, in_channel);
        }
        Ok(())
    }

    /// Stores the notes as `change` makes them of the notes as stored now, read in `context` under
    /// the lock, in `context`, and answers what `change` answers with them.
    ///
    /// `change` answers no notes to store nothing. Notes not stored yet are made. Where another
    /// process changed them meanwhile, or made them where they were not stored yet, the notes are
    /// read again and `change` asked again, as every writer of a document writes. What is stored is
    /// announced: `created` for notes made, `updated` without what changed for notes changed.
    ///
    /// # Errors
    /// What `change` answers, or whatever the store reports; `Conflict` for notes that are stored
    /// but cannot be read in `context`.
    async fn change<T, E, Changed>(
        &self,
        context: &SecurityContext,
        mut change: impl FnMut(AgentNotes) -> Changed,
    ) -> Result<T, E>
    where
        E: From<StoreError>,
        Changed: Future<Output = Result<(T, Option<AgentNotes>), E>>,
    {
        let agent = self.agent;
        let _writing = self.write.lock().await;
        let mut taken = false;
        loop {
            let notes = self.read(context).await?;
            // What was never stored carries the revision before the first.
            let made = notes.record.revision() == Default::default();
            if made && taken {
                let unread = format!("the notes of agent {agent} cannot be read to change them");
                return Err(StoreError::Conflict(unread).into());
            }
            let (answer, changed) = change(notes).await?;
            let Some(mut notes) = changed else {
                return Ok(answer);
            };
            // Made, they are announced by their lifecycle; changed, here, without what changed.
            let written = if made {
                self.notes.create(context, &mut notes).await.created()?
            } else {
                let written = self.notes.store().update(context, &mut notes).await.written()?;
                if written.is_some() {
                    let event = GlobalEvent::updated::<AgentNotes>(&notes.address(), &());
                    self.events.announce(event, &notes);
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
    use crate::manager::NotesManager;
    use async_trait::async_trait;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::channel::testing::bare_channel;
    use caelumora_domain::confidentiality::Classification;
    use caelumora_domain::event::EntityChange;
    use caelumora_domain::ledger::Change;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;
    use caelumora_events::bus::SubscriptionTopic;
    use caelumora_security::confidentiality::ConfidentialityRules;
    use caelumora_security::{AccessPolicy, ActionType, OwnershipPolicy, Policies, Verb};
    use caelumora_store::testing::stored_agent;
    use caelumora_store::{EntityStores, Persistence};
    use serde_json::Value;
    use std::future;
    use std::sync::Mutex as StdMutex;

    /// The keeper of the notes `notes` holds, of the agents `agents` holds, announcing on `events`,
    /// by a lifecycle of its own.
    fn keeper(
        notes: &Arc<dyn EntityStore<AgentNotes>>,
        agents: &Arc<dyn EntityStore<Agent>>,
        events: Arc<EventBus>,
    ) -> NotesManager {
        let lifecycle = Lifecycle::permitting(notes, Arc::<EventBus>::clone(&events));
        NotesManager::new(lifecycle, agents, events)
    }

    /// The change that notes `text` publicly as note `id`.
    fn note(id: u32, text: &str) -> NoteChange {
        let classification = Classification::CHANNEL_DEFAULT;
        let change = Change::Add { id: NoteId(id), text: text.to_string(), classification };
        NoteChange { kind: NoteKind::Public, change }
    }

    /// The changes `changes`, answered by a check that judges nothing.
    fn judged(changes: Vec<NoteChange>) -> impl FnMut(AgentNotes) -> Ready {
        move |_| future::ready(Ok(changes.clone()))
    }

    type Ready = future::Ready<StoreResult<Vec<NoteChange>>>;

    /// The notes and the agents of one store under `policies`, with an agent of `owner` among them.
    async fn with_agent_of(
        owner: ActorId,
        policies: &Policies,
    ) -> (Arc<dyn EntityStore<AgentNotes>>, Arc<dyn EntityStore<Agent>>, AgentId) {
        let persistence = Persistence::in_memory();
        let stores = EntityStores::open(&persistence, policies).unwrap();
        let agent = stored_agent(&stores, "helper", make_personality("plain"), owner).await;
        let notes = persistence.entity_store::<AgentNotes>(policies).unwrap();
        (notes, stores.agents, agent.id)
    }

    /// The context of the work of `agent`, acting for `owner`.
    fn work_of(agent: AgentId, owner: ActorId) -> SecurityContext {
        SecurityContext::new(owner).next(ActorId::Agent(agent), owner, owner)
    }

    /// A commit that finds the notes changed by another process meanwhile reads them again, judges
    /// them again and applies its changes to them, so that neither is lost.
    #[tokio::test]
    async fn a_commit_outdated_by_another_process_is_judged_and_made_again() {
        let policies = Policies::permitting_all();
        let owner = ActorId::User(UserId::new());
        let (notes, agents, agent) = with_agent_of(owner, &policies).await;
        let events = Arc::new(EventBus::new(&policies));
        // Two processes, each with a keeper of its own, on one store.
        let here = keeper(&notes, &agents, Arc::clone(&events));
        let there = keeper(&notes, &agents, events);
        let channel = bare_channel(SessionId::new());
        let context = work_of(agent, owner);
        let first = judged(vec![note(1, "first")]);
        here.controller(agent, channel.id)
            .await
            .apply(&context, MessageId::new(), &channel, first)
            .await
            .unwrap();

        // What each judgement saw.
        let seen: StdMutex<Vec<Vec<String>>> = StdMutex::new(Vec::new());
        let mine_here = here.controller(agent, channel.id).await;
        let commit = mine_here.apply(&context, MessageId::new(), &channel, |notes| {
            let texts = notes.public.current().into_iter().map(|n| n.text).collect();
            let first_judgement = {
                let mut seen = seen.lock().unwrap();
                seen.push(texts);
                seen.len() == 1
            };
            let (there, context, channel) = (&there, &context, &channel);
            async move {
                if first_judgement {
                    // Another process commits while this one judges what it read before.
                    let elsewhere = judged(vec![note(2, "elsewhere")]);
                    there
                        .controller(agent, channel.id)
                        .await
                        .apply(context, MessageId::new(), channel, elsewhere)
                        .await?;
                }
                Ok::<_, StoreError>(vec![note(3, "mine")])
            }
        });
        commit.await.unwrap();

        assert_eq!(
            *seen.lock().unwrap(),
            [vec!["first".to_string()], vec!["first".to_string(), "elsewhere".to_string()]],
            "judged again on the notes read again"
        );
        let stored = here.controller(agent, channel.id).await.read(&context).await.unwrap();
        let texts: Vec<_> = stored.public.current().into_iter().map(|n| n.text).collect();
        assert_eq!(texts, ["first", "elsewhere", "mine"], "neither commit lost");
    }

    /// A policy that lets everybody do anything but read notes.
    #[derive(Debug)]
    struct Unreadable;

    #[async_trait]
    impl AccessPolicy for Unreadable {
        async fn check(&self, _context: &SecurityContext, action: ActionType<'_>) -> bool {
            let ActionType::Entity { kind, verb, .. } = action else { return true };
            kind != AgentNotes::KIND || verb != Verb::Get
        }
    }

    /// Notes that are stored but that the work may not read are not taken for notes never made:
    /// the commit fails as a conflict rather than making them again and again.
    #[tokio::test]
    async fn notes_the_work_may_not_read_are_a_conflict_not_made_again() {
        let policies = Policies::by_default_rules(Arc::new(Unreadable));
        let owner = ActorId::User(UserId::new());
        let (notes, agents, agent) = with_agent_of(owner, &policies).await;
        let manager = keeper(&notes, &agents, Arc::new(EventBus::new(&policies)));
        let channel = bare_channel(SessionId::new());
        let first = judged(vec![note(1, "first")]);
        manager
            .controller(agent, channel.id)
            .await
            .apply(&work_of(agent, owner), MessageId::new(), &channel, first)
            .await
            .unwrap();

        let again = judged(vec![note(2, "again")]);
        let refused = manager
            .controller(agent, channel.id)
            .await
            .apply(&work_of(agent, owner), MessageId::new(), &channel, again)
            .await;
        assert!(matches!(refused, Err(StoreError::Conflict(_))), "{refused:?}");
    }

    /// A number reserved is stored, per ledger: whoever hands out the next counts on from it, in
    /// another process or anew, though no note of it was committed.
    #[tokio::test]
    async fn a_number_reserved_is_counted_on_from_by_every_process() {
        let policies = Policies::permitting_all();
        let owner = ActorId::User(UserId::new());
        let (notes, agents, agent) = with_agent_of(owner, &policies).await;
        let events = Arc::new(EventBus::new(&policies));
        let channel = bare_channel(SessionId::new()).id;
        let context = work_of(agent, owner);
        let here = keeper(&notes, &agents, Arc::clone(&events));
        let there = keeper(&notes, &agents, Arc::clone(&events));

        let public = NoteKind::Public;
        let first = here.controller(agent, channel).await.reserve_id(&context, public).await;
        let second = there.controller(agent, channel).await.reserve_id(&context, public).await;
        let anew = keeper(&notes, &agents, events);
        let writer = anew.controller(agent, channel).await;
        let third = writer.reserve_id(&context, public).await;
        let private = writer.reserve_id(&context, NoteKind::Private).await;

        let reserved = [first, second, third, private].map(Result::unwrap);
        assert_eq!(reserved, [NoteId(1), NoteId(2), NoteId(3), NoteId(1)], "counted per ledger");
        let stored = writer.read(&context).await.unwrap();
        assert!(stored.public.current().is_empty(), "nothing committed");
        assert!(stored.ledger(public).is_new(NoteId(3)), "but each number kept");
    }

    /// Another's work reserves no number: it may not make the notes, as it may not commit to them.
    #[tokio::test]
    async fn another_s_work_reserves_no_number() {
        let access_policy = Arc::new(OwnershipPolicy::new());
        let policies = Policies::new(access_policy, Arc::new(ConfidentialityRules::default()));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let (notes, agents, agent) = with_agent_of(alice, &policies).await;
        let manager = keeper(&notes, &agents, Arc::new(EventBus::new(&policies)));
        let channel = bare_channel(SessionId::new()).id;
        let writer = manager.controller(agent, channel).await;

        let refused = writer.reserve_id(&work_of(agent, bob), NoteKind::Public).await;

        assert!(matches!(refused, Err(StoreError::PermissionDenied(_))), "{refused:?}");
        let id = AgentNotesId::of(agent, channel);
        let stored = notes.get(&SecurityContext::system(), id).await;
        assert!(matches!(stored, Err(StoreError::NotFound { .. })), "none made: {stored:?}");
    }

    /// Issue 641: notes are made their agent's owner's, which the work of another may not make.
    #[tokio::test]
    async fn another_s_work_makes_no_notes() {
        let access_policy = Arc::new(OwnershipPolicy::new());
        let policies = Policies::new(access_policy, Arc::new(ConfidentialityRules::default()));
        let (alice, bob) = (ActorId::User(UserId::new()), ActorId::User(UserId::new()));
        let (notes, agents, agent) = with_agent_of(alice, &policies).await;
        let manager = keeper(&notes, &agents, Arc::new(EventBus::new(&policies)));
        let channel = bare_channel(SessionId::new());
        let hers = judged(vec![note(1, "hers")]);
        manager
            .controller(agent, channel.id)
            .await
            .apply(&work_of(agent, alice), MessageId::new(), &channel, hers)
            .await
            .unwrap();

        let his = judged(vec![note(2, "his")]);
        let refused = manager
            .controller(agent, channel.id)
            .await
            .apply(&work_of(agent, bob), MessageId::new(), &channel, his)
            .await;
        assert!(matches!(refused, Err(StoreError::PermissionDenied(_))), "{refused:?}");
    }

    /// What a commit stored is announced to whoever may read the notes' document - the agent's
    /// owner -, without what it changed: made, then changed; nobody else hears of the document.
    #[tokio::test]
    async fn what_a_commit_stored_is_announced_to_the_owner_of_the_notes() {
        let access_policy = Arc::new(OwnershipPolicy::new());
        let policies = Policies::new(access_policy, Arc::new(ConfidentialityRules::default()));
        let (alice, bob) = (UserId::new(), UserId::new());
        let (notes, agents, agent) = with_agent_of(ActorId::User(alice), &policies).await;
        let events = Arc::new(EventBus::new(&policies));
        let manager = keeper(&notes, &agents, Arc::clone(&events));
        let channel = bare_channel(SessionId::new());
        let as_user = |user| SecurityContext::new(ActorId::User(user));
        let mut hers = events.subscribe(as_user(alice), vec![SubscriptionTopic::All]);
        let mut his = events.subscribe(as_user(bob), vec![SubscriptionTopic::All]);
        let context = work_of(agent, ActorId::User(alice));
        for (id, text) in [(1, "first"), (2, "second")] {
            let changes = judged(vec![note(id, text)]);
            let controller = manager.controller(agent, channel.id).await;
            controller.apply(&context, MessageId::new(), &channel, changes).await.unwrap();
        }

        let about_notes = |events: Vec<GlobalEvent>| -> Vec<EntityChange> {
            events
                .iter()
                .filter_map(|event| event.about::<AgentNotes>().map(|(_, change)| change.clone()))
                .collect()
        };
        let changes = about_notes(hers.drain().await);
        assert_eq!(changes, [EntityChange::Created, EntityChange::Updated(Value::Null)]);
        assert!(about_notes(his.drain().await).is_empty(), "nobody else hears of the document");
    }
}
