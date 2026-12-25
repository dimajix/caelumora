//! The `agent_memory` component (issues 62, 518): an agent remembers what it should know across
//! its channels and sessions - kept by the plugin for the agent, not in one channel.
//!
//! Its tools `remember`, `update_memory`, `forget` and `reclassify_memory` (`tool`) translate a
//! call, and it renders the prompt part; the logic is `turn::TurnMemory`. Changes are staged on the
//! turn and committed by the plugin to the agent's memory as it is when the turn completes, so that
//! actors of the same agent in other channels and sessions neither lose nor overwrite them. The
//! prompt part shows the entries that may be recalled in the current channel, which the plugin
//! hands the work through its `MemoryReader` (issue 131). Under the ownership policy that is the
//! flow rule of issue 133 - the entry's channel's classification must flow into this one's - within
//! the session, and beyond it only where the entry's session permits it, then and now (issue 134).
//! Only those can be updated or forgotten here. Its tools are `CallVisibility::HIDDEN`: like
//! private notes, memory is the agent's own, seen by its owner in the context panel - and by
//! whoever invokes its operation `/memory @agent` (issue 645), a person's, which shows what the
//! prompt part shows the model. Its entries are numbered differently from notes, on purpose: see
//! `TurnMemory::remember`.

mod tool;
mod turn;

use crate::extension::{MemoryReader, MemoryWriter};
use crate::memory::{AgentMemory, Memory};
use async_trait::async_trait;
use caelumora_agent_body::prompt::{
    texts_of, writing_for_the_model, ContextError, PositionParams, Prompt, PromptPosition,
    PromptProvider,
};
use caelumora_agent_body::situation::Situation;
use caelumora_agent_internal::tool::ToolProvider;
use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::ActorId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
use caelumora_domain::prompt_catalogue::{context, PromptError, PromptTexts};
use std::fmt;
use std::fmt::Debug;
use std::sync::Arc;

pub const AGENT_MEMORY_KIND: &str = "agent_memory";

pub const REMEMBER_TOOL_NAME: &str = "remember";
pub const UPDATE_MEMORY_TOOL_NAME: &str = "update_memory";
pub const FORGET_TOOL_NAME: &str = "forget";
pub const RECLASSIFY_MEMORY_TOOL_NAME: &str = "reclassify_memory";
/// The operation `/memory`, a person's (`tool::MemoryOperation`).
pub const MEMORY_OPERATION_NAME: &str = "memory";

/// The text of its prompt part in the prompt catalogue.
const TEXT: &str = "memory.agent_memory";

/// What may be recalled and how an entry is reclassified, the plugin decides, asked in the context
/// of the work it serves - the agent's, with its owner's rights (issues 131, 255, 516, 518).
pub struct AgentMemoryComponent {
    /// The texts of its prompt part (issue 57).
    prompts: PromptTexts,
    /// Where its prompt part goes: before the turn's input unless configured otherwise.
    position: PromptPosition,
}

impl Debug for AgentMemoryComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentMemoryComponent").finish_non_exhaustive()
    }
}

impl AgentMemoryComponent {
    /// The component, its prompt part at `position`, its texts from `prompts`.
    pub(crate) fn new(position: PromptPosition, prompts: PromptTexts) -> Self {
        Self { prompts, position }
    }
}

#[async_trait]
impl PromptProvider for AgentMemoryComponent {
    fn position(&self) -> PromptPosition {
        self.position
    }

    async fn get_prompt(&self, situation: &Situation<'_>) -> Result<Prompt, ContextError> {
        let Some(memory) = situation.reader::<dyn MemoryReader>().await else {
            return Ok(Prompt::default());
        };
        let recalled = memory.recalled();
        if recalled.is_empty() {
            return Ok(Prompt::default());
        }
        let knowledge = knowledge_of(situation, &*memory);
        Ok(Prompt::of_knowledge(render(&self.prompts, recalled)?, knowledge))
    }
}

/// What the work in `situation` knows having been given what `memory` lets it recall: once for
/// every channel the entries come from, so that knowledge from another session can be told (issue
/// 134), classified as the join of the entries from there; the agent's own, so private. What the
/// prompt part and `/memory` record of what they show.
fn knowledge_of(situation: &Situation<'_>, memory: &dyn MemoryReader) -> Vec<KnowledgeRef> {
    let recalled = memory.recalled();
    let agent = ActorId::Agent(situation.agent_id());
    let source = KnowledgeSource::kept_by::<AgentMemory>(agent, None, memory.digest());
    let mut knowledge: Vec<KnowledgeRef> = Vec::new();
    for entry in recalled {
        if !knowledge.iter().any(|k| k.channel == entry.origin.channel) {
            let from_there = recalled
                .iter()
                .filter(|m| m.origin.channel == entry.origin.channel)
                .map(|m| &m.classification);
            knowledge.push(KnowledgeRef {
                channel: entry.origin.channel,
                session: entry.origin.session.id,
                source: source.clone(),
                classification: Classification::join_all(from_there),
                private: true,
            });
        }
    }
    knowledge
}

/// The prompt part of `prompts` for what the agent `recalled` here.
fn render(prompts: &PromptTexts, recalled: &[Memory]) -> Result<String, PromptError> {
    let recalled: Vec<_> =
        recalled.iter().map(|m| context! { id => m.id.to_string(), text => &m.text }).collect();
    prompts.render(
        TEXT,
        context! {
            recalled,
            remember => REMEMBER_TOOL_NAME,
            update => UPDATE_MEMORY_TOOL_NAME,
            forget => FORGET_TOOL_NAME,
        },
    )
}

pub fn register(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    registry.register_async(
        writing_for_the_model(
            ComponentKind::new(AGENT_MEMORY_KIND)
                .params::<PositionParams>()
                .reads::<dyn MemoryReader>()
                .writes::<dyn MemoryWriter>()
                .provides::<dyn ToolProvider>()
                .provides::<dyn PromptProvider>(),
        ),
        |descriptor, context| async move {
            let texts = texts_of(&context).await?;
            let position =
                PositionParams::position_of(&descriptor.params, PromptPosition::BeforeTurnInput)?;
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ToolProvider>(Arc::new(tool::tools(&texts)?));
            facets
                .insert::<dyn PromptProvider>(Arc::new(AgentMemoryComponent::new(position, texts)));
            Ok(facets)
        },
    )
}

#[cfg(test)]
#[cfg(feature = "kernel")]
mod tests {
    use super::*;
    use crate::library::MemoryLibrary;
    use crate::memory::{AgentMemory, AgentMemoryId, MemoryChange, MemoryId};
    use crate::plugin::MemoryPlugin;
    use crate::NAMESPACE;
    use crate::PROMPTS;
    use caelumora_agent_body::agent_channel::AgentChannel;
    use caelumora_agent_body::testing::work_for;
    use caelumora_agent_internal::testing::InternalAgents;
    use caelumora_agent_internal::testing::{prompts_with, tool_named};
    use caelumora_agent_internal::tool::ToolError;
    use caelumora_agent_internal::tool::{FixedTools, Tool};
    use caelumora_agent_internal::turn::TurnUnderWay;
    use caelumora_api::runtime::ActorRuntime;
    use caelumora_api::staging::CommitError;
    use caelumora_domain::actor::{ActorId, EventContext};
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::agent::AgentId;
    use caelumora_domain::channel::testing::{bare_channel, main_channel};
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::channel::{ChannelId, Participant};
    use caelumora_domain::confidentiality::{Classification, Confidentiality};
    use caelumora_domain::confidentiality::{Compartment, Compartments, Place, Reading};
    use caelumora_domain::ledger::Change;
    use caelumora_domain::message::MessageId;
    use caelumora_domain::operation::{CallVisibility, Invokers};
    use caelumora_domain::privacy::{PrivacyConfig, SessionPrivacy};
    use caelumora_domain::role::{RoleId, Roles};
    use caelumora_domain::session::testing::{bare_session, make_session};
    use caelumora_domain::session::{Session, SessionId};
    use caelumora_domain::turn::{StagedChange, StagedChanges};
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_domain::work::Work;
    use caelumora_kernel::kernel::{AgentRuntime, Kernel, ParticipantRuntime};
    use caelumora_kernel::session::testing::{
        detached_participant_in, owned_stores, participant_runtime_in, spec,
    };
    use caelumora_kernel::session::{ChannelSpec, SessionLoop};
    use caelumora_kernel::testing::TestKernel;
    use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
    use caelumora_security::SecurityContext;
    use caelumora_store::memory::MemoryStore;
    use caelumora_store::testing::{record_users, stored_agent};
    use caelumora_store::{EntityStore, EntityStores};
    use serde_json::Value;
    use std::collections::HashMap;
    use std::ops::Deref;
    use std::slice;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    /// A channel of the tests: where it is - its session and itself - and
    /// how it is classified.
    type At = ((SessionId, ChannelId), Classification);

    /// The context of an envelope routed in the channel `at`.
    fn in_channel(at: &At) -> EventContext {
        EventContext::new(at.0 .0, at.0 .1, ActorId::None, String::new())
    }

    /// The component of an agent, and the agent's owner: whom its turns act for, who owns its
    /// memory (issue 255).
    struct Remembering {
        component: AgentMemoryComponent,
        tools: FixedTools,
        owner: ActorId,
    }

    impl Remembering {
        /// Its tool named `name`.
        fn tool(&self, name: &str) -> Arc<dyn Tool> {
            tool_named(&self.tools, name)
        }

        /// Begins a turn of `agent` in `agent_channel`, in channel `at`, as its actor
        /// begins one.
        fn begin(&self, agent_channel: &mut AgentChannel, at: &At) {
            agent_channel.record_turn_begun(
                ThreadId::line(at.0 .1),
                Work::new(in_channel(at), None, at.1.clone(), Default::default()),
            );
        }

        /// The runtime a turn of `agent` in channel `at` acts through: its actor's there, run by
        /// its session, acting with its owner's rights (issue 255). The agent takes no part, so the
        /// test gives the runtime the context the kernel builds for a participant (`acting_as`,
        /// issue 516).
        fn runtime_in(&self, sessions: &Sessions, at: &At, agent: AgentId) -> ParticipantRuntime {
            let context = SecurityContext::new(self.owner).next(
                ActorId::Agent(agent),
                self.owner,
                self.owner,
            );
            sessions.runtime_in(at, agent).acting_as(context)
        }
    }

    impl Deref for Remembering {
        type Target = AgentMemoryComponent;
        fn deref(&self) -> &AgentMemoryComponent {
            &self.component
        }
    }

    /// The component of an agent owned by `owner`; what it may recall and reclassify its turn's
    /// runtime decides, by the policies the sessions of the test run under (issue 516).
    fn component(owner: ActorId) -> Remembering {
        Remembering {
            component: AgentMemoryComponent::new(
                PromptPosition::BeforeTurnInput,
                prompts_with(NAMESPACE, PROMPTS),
            ),
            tools: tool::tools(&prompts_with(NAMESPACE, PROMPTS)).unwrap(),
            owner,
        }
    }

    /// The sessions of a test, as a turn reaches them: made as the kernel makes a session
    /// (`Kernel::create_session`, issue 486) and running, with every channel a turn works in,
    /// through which it reaches its session and reads its privacy from its loop. Each is changed,
    /// deleted and restored by its owner.
    struct Sessions {
        kernel: Arc<Kernel>,
        stores: EntityStores,
        /// The agents' memories, read as the kernel's system.
        memories: Arc<dyn EntityStore<AgentMemory>>,
        loops: HashMap<SessionId, Arc<SessionLoop>>,
        /// How many were made, for their names.
        made: usize,
    }

    impl Sessions {
        /// The sessions of a kernel with the memory's plugin and library under the ownership
        /// policy, which learns who belongs to a group from its store, with `rules` as the
        /// confidentiality policy (`owned`).
        fn under(rules: ConfidentialityRules) -> Self {
            Self::policed(Arc::new(rules))
        }

        /// As `under`, with `confidentiality` as the confidentiality policy: what a turn's
        /// runtime decides what is recalled by (issue 516).
        fn policed(confidentiality: Arc<dyn ConfidentialityPolicy>) -> Self {
            let memory = Arc::new(MemoryStore::new());
            let (store, memberships) =
                owned_stores(Arc::<MemoryStore>::clone(&memory), memory, confidentiality);
            let memories = store.entity_store::<AgentMemory>().unwrap();
            let kernel = TestKernel {
                store,
                memberships,
                platform: Box::new(|_| vec![Arc::new(MemoryPlugin) as _]),
                libraries: vec![Arc::new(InternalAgents), Arc::new(MemoryLibrary)],
                ..Default::default()
            }
            .build();
            let stores = kernel.entity_stores().clone();
            Self { kernel, stores, memories, loops: HashMap::new(), made: 0 }
        }

        /// What `agent` remembers now, as it is stored.
        async fn remembered(&self, agent: AgentId) -> Vec<Memory> {
            let system = SecurityContext::system();
            match self.memories.get(&system, AgentMemoryId::of(agent)).await {
                Ok(memory) => memory.ledger.current(),
                Err(_) => Vec::new(),
            }
        }

        /// An agent of `owner`, stored: whose memory is its owner's (issue 641).
        async fn agent(&self, owner: UserId) -> AgentId {
            let plain = make_personality("plain");
            stored_agent(&self.stores, "helper", plain, ActorId::User(owner)).await.id
        }

        /// A user named `name`, stored (`record_users`): to own sessions and
        /// the agent, or to take part.
        async fn user(&self, name: &str) -> UserId {
            let user = make_user(name);
            record_users(&self.stores, &[&user]).await;
            user.id
        }

        /// Creates a session of `owner`, who takes part in it, letting others
        /// read as `policy` says: running with its main channel.
        async fn create(&mut self, owner: UserId, policy: PrivacyConfig) -> SessionId {
            self.made += 1;
            let session = make_session(&format!("s{}", self.made), owner);
            let session = Session {
                privacy: policy,
                participants: vec![Participant::User(owner)],
                ..session
            };
            let channels = vec![main_channel(&session)];
            let running =
                self.kernel.create_session(&as_user(owner), session, channels).await.unwrap();
            self.loops.insert(running.id(), Arc::clone(&running));
            running.id()
        }

        /// Creates a channel of session `id` classified as `classification`,
        /// by the session's owner, with everyone in the session: where a turn
        /// works.
        async fn create_channel(&self, id: SessionId, classification: Classification) -> At {
            let session = self.running(id);
            let participants =
                session.session().participants.iter().map(Participant::actor_id).collect();
            let spec = ChannelSpec {
                classification: classification.clone(),
                ..spec(&format!("c{}", session.channels().len()), participants)
            };
            let channel = session.create_channel(&owner_of(session), spec).await.unwrap();
            ((id, channel.id()), classification)
        }

        /// Session `id` lets others read as `policy` says from now on.
        async fn set_privacy(&self, id: SessionId, policy: PrivacyConfig) {
            let session = self.running(id);
            session.controller().set_privacy(&owner_of(session), policy).await.unwrap();
        }

        /// Deletes session `id`: there is none such for whoever looks it up.
        async fn delete(&mut self, id: SessionId) {
            let session = self.loops.remove(&id).expect("a running session of the test");
            assert!(self.kernel.delete_session(&owner_of(&session), id).await.unwrap());
        }

        /// Restores the deleted session `id` of `owner` and runs it again.
        async fn restore(&mut self, id: SessionId, owner: UserId) {
            self.kernel.restore_session(&as_user(owner), id).await.unwrap();
            let running = self.kernel.open_session(&as_user(owner), id).await.unwrap();
            self.loops.insert(id, running);
        }

        /// The runtime a turn of `agent` in channel `at` acts through: its actor's in that
        /// channel, run by its session.
        fn runtime_in(&self, at: &At, agent: AgentId) -> ParticipantRuntime {
            let channel = self.running(at.0 .0).channel(at.0 .1).expect("a channel of the test");
            participant_runtime_in(&channel, ActorId::Agent(agent))
        }

        fn running(&self, id: SessionId) -> &Arc<SessionLoop> {
            self.loops.get(&id).expect("a running session of the test")
        }
    }

    fn as_user(user: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(user))
    }

    /// What the owner of `session` acts in.
    fn owner_of(session: &SessionLoop) -> SecurityContext {
        SecurityContext::new(session.session().security_attributes.owner_id)
    }

    /// Remembers `text` in a turn in channel `at` that was told something
    /// classified as the channel.
    async fn remember(
        memory: &Remembering,
        sessions: &Sessions,
        agent: AgentId,
        at: At,
        text: &str,
    ) {
        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &at);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(at.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(sessions, &at, agent))),
        )
        .expect("a turn was begun");
        turn.record_seen(&at.1);
        turn.call(&*memory.tool(REMEMBER_TOOL_NAME), &serde_json::json!({ "text": text }), None)
            .await
            .unwrap();
        turn.take_over().await;
    }

    /// The prompt part of another actor of `agent`, in a turn in channel `at`.
    async fn recall(memory: &Remembering, sessions: &Sessions, agent: AgentId, at: At) -> Prompt {
        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &at);
        let turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(at.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(sessions, &at, agent))),
        )
        .expect("a turn was begun");
        memory.get_prompt(&turn.situation()).await.unwrap()
    }

    #[tokio::test]
    async fn what_is_remembered_is_recalled_wherever_its_origin_may_be_read() {
        let mut sessions = Sessions::under(Default::default());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let other_session = sessions.create(owner, PrivacyConfig::Private).await;
        let team = sessions
            .create_channel(session, Classification::general(Confidentiality::Internal))
            .await;
        let public = sessions
            .create_channel(session, Classification::general(Confidentiality::Public))
            .await;
        let elsewhere = sessions
            .create_channel(other_session, Classification::general(Confidentiality::Internal))
            .await;

        // A turn in an internal channel remembers something it was told
        // there ...
        let mut agent_channel = AgentChannel::default();
        {
            memory.begin(&mut agent_channel, &team);
            let mut turn = TurnUnderWay::of(
                &mut agent_channel,
                ThreadId::line(team.0 .1),
                Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &team, agent))),
            )
            .expect("a turn was begun");
            turn.record_seen(&team.1);
            let result = turn
                .call(
                    &*memory.tool(REMEMBER_TOOL_NAME),
                    &serde_json::json!({ "text": "Kaya likes tea." }),
                    None,
                )
                .await
                .unwrap();
            assert_eq!(result.value["id"], 1);
            assert!(sessions.remembered(agent).await.is_empty(), "not before the turn completes");
            turn.take_over().await;
        }

        // ... which another actor of the agent recalls in a channel that may
        // read that one, and not where it may not be known.
        let same_session = recall(
            &memory,
            &sessions,
            agent,
            sessions
                .create_channel(session, Classification::general(Confidentiality::Confidential))
                .await,
        )
        .await;
        assert!(same_session.text.contains("#1: Kaya likes tea."), "{}", same_session.text);
        assert_eq!(same_session.knowledge.len(), 1, "recorded as knowledge read");
        assert!(
            recall(&memory, &sessions, agent, public).await.text.is_empty(),
            "a public channel may not read an internal one"
        );
        assert!(
            recall(&memory, &sessions, agent, elsewhere.clone()).await.text.is_empty(),
            "another session, private"
        );

        // Forgotten only where it may be recalled.
        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &elsewhere);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(elsewhere.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &elsewhere, agent))),
        )
        .expect("a turn was begun");
        assert!(turn
            .call(&*memory.tool(FORGET_TOOL_NAME), &serde_json::json!({ "id": 1 }), None)
            .await
            .is_err());
        memory.begin(&mut agent_channel, &team);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(team.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &team, agent))),
        )
        .expect("a turn was begun");
        turn.call(&*memory.tool(FORGET_TOOL_NAME), &serde_json::json!({ "id": 1 }), None)
            .await
            .unwrap();
        turn.take_over().await;
        assert!(sessions.remembered(agent).await.is_empty());
    }

    /// What `/memory` answers in a turn of `agent` in channel `at` that has seen nothing, and how
    /// it classifies it.
    async fn shown(
        memory: &Remembering,
        sessions: &Sessions,
        agent: AgentId,
        at: At,
    ) -> (String, Option<Classification>) {
        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &at);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(at.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(sessions, &at, agent))),
        )
        .expect("a turn was begun");
        let output = turn.call(&*memory.tool(MEMORY_OPERATION_NAME), &Value::Null, None).await;
        let output = output.expect("shown");
        (output.value.as_str().expect("words").to_string(), output.classification)
    }

    /// `/memory` (issue 574) shows what the prompt part shows the model: what may be recalled
    /// where it is invoked, each entry with its number - nothing where nothing may be recalled. A
    /// person's, seen by whoever invoked it and whoever may read the agent's context (issue 651),
    /// and classified as what it shows, above what its turn had seen (issue 645).
    #[tokio::test]
    async fn the_memory_operation_shows_what_is_recalled_where_it_is_invoked() {
        let mut sessions = Sessions::under(Default::default());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let team = sessions
            .create_channel(session, Classification::general(Confidentiality::Internal))
            .await;
        let public = sessions
            .create_channel(session, Classification::general(Confidentiality::Public))
            .await;
        remember(&memory, &sessions, agent, team.clone(), "Kaya likes tea.").await;
        remember(&memory, &sessions, agent, team.clone(), "Bob likes coffee.").await;

        let operation = memory.tool(MEMORY_OPERATION_NAME);
        let described = operation.description();
        assert_eq!(described.invokers, Invokers::Person, "a person's");
        assert_eq!(
            described.visibility,
            CallVisibility::HIDDEN,
            "seen by its invoker and the agent's readers"
        );
        let (answer, classification) = shown(&memory, &sessions, agent, team).await;
        assert_eq!(
            answer,
            "What agent recalls of its memory here:\n- #1 Kaya likes tea.\n- #2 Bob likes coffee.",
            "each entry with its number"
        );
        assert_eq!(
            classification,
            Some(Classification::general(Confidentiality::Internal)),
            "as its entries, though its turn had seen nothing"
        );
        let (answer, _) = shown(&memory, &sessions, agent, public).await;
        assert!(
            answer.ends_with("recalls nothing of its memory here."),
            "a public channel may not read an internal one: {answer}"
        );
    }

    #[tokio::test]
    async fn an_entry_is_updated_only_where_it_is_recalled_and_stands_where_it_was_updated() {
        let mut sessions = Sessions::under(Default::default());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let other_session = sessions.create(owner, PrivacyConfig::Private).await;
        let team = sessions
            .create_channel(session, Classification::general(Confidentiality::Internal))
            .await;
        let confidential = sessions
            .create_channel(session, Classification::general(Confidentiality::Confidential))
            .await;
        let elsewhere = sessions
            .create_channel(other_session, Classification::general(Confidentiality::Internal))
            .await;
        remember(&memory, &sessions, agent, team.clone(), "Kaya likes tea.").await;

        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &elsewhere);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(elsewhere.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &elsewhere, agent))),
        )
        .expect("a turn was begun");
        let there = turn
            .call(
                &*memory.tool(UPDATE_MEMORY_TOOL_NAME),
                &serde_json::json!({ "id": 1, "text": "Kaya likes coffee." }),
                None,
            )
            .await;
        assert!(
            matches!(there, Err(ToolError::InvalidParameter(_))),
            "not where it is not recalled"
        );

        // Updated in a turn that has seen what is confidential ...
        memory.begin(&mut agent_channel, &confidential);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(confidential.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &confidential, agent))),
        )
        .expect("a turn was begun");
        turn.record_seen(&confidential.1);
        let updated = turn
            .call(
                &*memory.tool(UPDATE_MEMORY_TOOL_NAME),
                &serde_json::json!({ "id": 1, "text": "Kaya likes coffee." }),
                None,
            )
            .await
            .unwrap();
        assert_eq!(updated.value, serde_json::json!({ "status": "updated", "id": 1 }));
        turn.take_over().await;
        let remembered = sessions.remembered(agent).await;
        assert_eq!(
            (remembered[0].id, remembered[0].text.as_str(), remembered[0].origin.channel),
            (MemoryId(1), "Kaya likes coffee.", confidential.0 .1),
            "its number kept, written where it was updated"
        );
        assert_eq!(remembered[0].classification, confidential.1);

        // ... is recalled where that may be known, and no longer where only the old text might.
        assert!(recall(&memory, &sessions, agent, confidential)
            .await
            .text
            .contains("#1: Kaya likes coffee."));
        assert!(recall(&memory, &sessions, agent, team).await.text.is_empty());
    }

    #[tokio::test]
    async fn an_entry_remembered_and_forgotten_in_one_turn_is_gone_once_it_completes() {
        let mut sessions = Sessions::under(Default::default());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let team = sessions
            .create_channel(session, Classification::general(Confidentiality::Internal))
            .await;

        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &team);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(team.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &team, agent))),
        )
        .expect("a turn was begun");
        turn.call(&*memory.tool(REMEMBER_TOOL_NAME), &serde_json::json!({ "text": "draft" }), None)
            .await
            .unwrap();
        turn.call(&*memory.tool(FORGET_TOOL_NAME), &serde_json::json!({ "id": 1 }), None)
            .await
            .expect("remembered in this turn");
        assert!(
            turn.call(&*memory.tool(FORGET_TOOL_NAME), &serde_json::json!({ "id": 1 }), None)
                .await
                .is_err(),
            "forgotten already"
        );
        let forgotten = turn
            .call(
                &*memory.tool(RECLASSIFY_MEMORY_TOOL_NAME),
                &serde_json::json!({ "id": 1, "level": "public" }),
                None,
            )
            .await;
        assert!(
            matches!(forgotten, Err(ToolError::InvalidParameter(_))),
            "a forgotten entry is not reclassified"
        );
        turn.take_over().await;
        assert!(sessions.remembered(agent).await.is_empty());
    }

    /// Issue 518: the memory is reached through the work's session, as the plugin binds it; a
    /// turn that reaches none neither recalls nor remembers, and `/memory` fails there (issue 574).
    #[tokio::test]
    async fn a_turn_in_no_session_neither_recalls_nor_remembers() {
        let agent = AgentId::new();
        let sessions = Sessions::under(Default::default());
        let memory = component(ActorId::User(UserId::new()));
        let session = bare_session(SessionId::new());
        let channel = bare_channel(session.id);
        let at = ((session.id, channel.id), Classification::general(Confidentiality::Internal));
        let kernel = Arc::clone(&sessions.kernel);
        let runtime = detached_participant_in(kernel, session, channel, ActorId::Agent(agent));
        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &at);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(at.0 .1),
            Arc::new(AgentRuntime::in_test(runtime)),
        )
        .expect("a turn was begun");
        let refused = turn
            .call(&*memory.tool(REMEMBER_TOOL_NAME), &serde_json::json!({ "text": "alone" }), None)
            .await;
        assert!(matches!(refused, Err(ToolError::ExecutionFailed(_))), "nothing to remember in");
        assert!(
            memory.get_prompt(&turn.situation()).await.unwrap().text.is_empty(),
            "nor to recall from"
        );
        let unread = turn.call(&*memory.tool(MEMORY_OPERATION_NAME), &Value::Null, None).await;
        assert!(matches!(unread, Err(ToolError::ExecutionFailed(_))), "nor to show: {unread:?}");
    }

    /// Lets channels read each other until it is told to refuse, and records in whose name it is
    /// asked, by the caller and the principal - and asks nothing else: what an agent remembered is
    /// its own, recalled whoever may read its channel now (issue 264).
    #[derive(Debug, Default)]
    struct Switched {
        refusing: AtomicBool,
        asked: Mutex<Vec<(ActorId, ActorId)>>,
        compartments: Compartments,
    }
    impl ConfidentialityPolicy for Switched {
        fn may_publish(&self, _: &SecurityContext, _: &Classification, _: &Classification) -> bool {
            true
        }
        fn copyable(
            &self,
            context: &SecurityContext,
            _: ChannelId,
            _: &SessionPrivacy,
            _: &Place,
        ) -> Reading {
            self.asked.lock().unwrap().push((context.caller_id, context.principal_id));
            match self.refusing.load(Ordering::SeqCst) {
                true => Reading::Nothing,
                false => Reading::Whole,
            }
        }
        fn cleared(&self, _: &SecurityContext, _: ActorId, _: &[RoleId]) -> Reading {
            Reading::Whole
        }
        fn compartments(&self) -> &Compartments {
            &self.compartments
        }
        fn roles(&self) -> Option<&Roles> {
            None
        }
    }

    #[tokio::test]
    async fn the_policy_decides_what_is_recalled_asked_in_the_agents_name() {
        let policy = Arc::new(Switched::default());
        let mut sessions = Sessions::policed(Arc::<Switched>::clone(&policy));
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let memory = component(ActorId::User(owner));
        // Public, so that the built-in rule would let every channel read it.
        let origin = sessions
            .create_channel(session, Classification::general(Confidentiality::Public))
            .await;
        let reader = sessions
            .create_channel(session, Classification::general(Confidentiality::Internal))
            .await;
        remember(&memory, &sessions, agent, origin.clone(), "Kaya likes tea.").await;

        let permitted = recall(&memory, &sessions, agent, reader.clone()).await;
        assert!(permitted.text.contains("Kaya likes tea."), "{}", permitted.text);
        policy.refusing.store(true, Ordering::SeqCst);
        let refused = recall(&memory, &sessions, agent, reader).await;
        assert!(refused.text.is_empty(), "the policy refuses, whatever the levels say");
        let in_its_own_channel = recall(&memory, &sessions, agent, origin).await;
        assert!(
            in_its_own_channel.text.contains("Kaya likes tea."),
            "a channel always reads itself"
        );
        let asked = policy.asked.lock().unwrap();
        assert!(
            !asked.is_empty()
                && asked
                    .iter()
                    .all(|asked| *asked == (ActorId::Agent(agent), ActorId::User(owner))),
            "in the agent's name, with its owner's rights: {asked:?}"
        );
    }

    #[tokio::test]
    async fn what_a_turn_remembers_is_classified_as_what_it_has_seen() {
        let mut sessions = Sessions::under(Default::default());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let confidential = sessions
            .create_channel(session, Classification::general(Confidentiality::Confidential))
            .await;
        let public = sessions
            .create_channel(session, Classification::general(Confidentiality::Public))
            .await;

        // A turn in a confidential channel that has seen only what is
        // internal remembers it as internal (issue 168) ...
        let mut agent_channel = AgentChannel::default();
        {
            memory.begin(&mut agent_channel, &confidential);
            let mut turn = TurnUnderWay::of(
                &mut agent_channel,
                ThreadId::line(confidential.0 .1),
                Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &confidential, agent))),
            )
            .expect("a turn was begun");
            turn.record_seen(&Classification::general(Confidentiality::Internal));
            let result = turn
                .call(
                    &*memory.tool(REMEMBER_TOOL_NAME),
                    &serde_json::json!({ "text": "Kaya likes tea." }),
                    None,
                )
                .await
                .unwrap();
            assert_eq!(
                result.classification,
                Some(Classification::general(Confidentiality::Internal)),
                "its answer as the turn"
            );
            turn.take_over().await;
        }
        let remembered = sessions.remembered(agent).await;
        assert_eq!(
            remembered[0].classification,
            Classification::general(Confidentiality::Internal)
        );

        // ... so that an internal channel recalls it, a public one not.
        assert!(recall(
            &memory,
            &sessions,
            agent,
            sessions
                .create_channel(session, Classification::general(Confidentiality::Internal))
                .await
        )
        .await
        .text
        .contains("Kaya likes tea."));
        assert!(recall(&memory, &sessions, agent, public).await.text.is_empty());

        // What is recalled is recorded with its classification, and is
        // part of what the turn has seen.
        let prompt = recall(&memory, &sessions, agent, confidential).await;
        assert_eq!(
            prompt.knowledge[0].classification,
            Some(Classification::general(Confidentiality::Internal))
        );
        assert_eq!(
            prompt.classification,
            Some(Classification::PUBLIC),
            "nothing but what it recalls"
        );
    }

    #[tokio::test]
    async fn an_entry_released_to_another_compartment_is_recalled_there() {
        let compartments = Compartments::new([
            (Compartment::new("hr"), vec![]),
            (Compartment::new("finance"), vec![]),
        ])
        .unwrap();
        let rules = ConfidentialityRules::new(compartments);
        let mut sessions = Sessions::under(rules.clone());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let in_compartment = |name: &str| {
            Classification::new(Confidentiality::Internal, [Compartment::new(name)]).unwrap()
        };
        let hr = sessions.create_channel(session, in_compartment("hr")).await;
        let finance = sessions.create_channel(session, in_compartment("finance")).await;
        remember(&memory, &sessions, agent, hr.clone(), "The budget is tight.").await;
        assert!(
            recall(&memory, &sessions, agent, finance.clone()).await.text.is_empty(),
            "HR's, not finance's"
        );

        let mut agent_channel = AgentChannel::default();
        memory.begin(&mut agent_channel, &hr);
        let mut turn = TurnUnderWay::of(
            &mut agent_channel,
            ThreadId::line(hr.0 .1),
            Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &hr, agent))),
        )
        .expect("a turn was begun");
        let above = serde_json::json!({ "id": 1, "level": "confidential", "compartments": ["hr"] });
        assert!(
            turn.call(&*memory.tool(RECLASSIFY_MEMORY_TOOL_NAME), &above, None).await.is_err(),
            "never above the channel"
        );
        let unknown = serde_json::json!({ "id": 7, "level": "internal", "compartments": ["hr"] });
        assert!(matches!(
            turn.call(&*memory.tool(RECLASSIFY_MEMORY_TOOL_NAME), &unknown, None).await,
            Err(ToolError::InvalidParameter(_))
        ));
        let released =
            serde_json::json!({ "id": 1, "level": "internal", "compartments": ["hr", "finance"] });
        turn.call(&*memory.tool(RECLASSIFY_MEMORY_TOOL_NAME), &released, None)
            .await
            .expect("the agent releases what it remembers");
        turn.take_over().await;

        let there = recall(&memory, &sessions, agent, finance).await;
        assert!(there.text.contains("The budget is tight."), "released to finance: {}", there.text);
        assert!(
            recall(&memory, &sessions, agent, hr).await.text.contains("The budget is tight."),
            "and still HR's"
        );
    }

    #[tokio::test]
    async fn an_entry_is_recalled_in_another_session_where_its_session_agreed_then_and_now() {
        let mut sessions = Sessions::under(Default::default());
        let (alice, bob) = (sessions.user("alice").await, sessions.user("bob").await);
        let agent = sessions.agent(alice).await;
        let memory = component(ActorId::User(alice));
        let hers = sessions.create(alice, PrivacyConfig::SameOwner).await;
        let other = sessions.create(alice, PrivacyConfig::Private).await;
        let bobs = sessions.create(bob, PrivacyConfig::Private).await;

        // Remembered in a session of hers that lets her other sessions read it ...
        let origin =
            sessions.create_channel(hers, Classification::general(Confidentiality::Internal)).await;
        remember(&memory, &sessions, agent, origin.clone(), "Kaya likes tea.").await;
        let remembered = sessions.remembered(agent).await;
        assert_eq!(
            remembered[0].origin.session.policy,
            PrivacyConfig::SameOwner,
            "the entry keeps its session's privacy"
        );

        // ... and recalled in another of hers, while the session still agrees.
        let elsewhere = sessions
            .create_channel(other, Classification::general(Confidentiality::Internal))
            .await;
        let recalled = recall(&memory, &sessions, agent, elsewhere.clone()).await;
        assert!(recalled.text.contains("Kaya likes tea."), "{}", recalled.text);
        assert_eq!(recalled.knowledge.len(), 1);
        assert_eq!(
            (recalled.knowledge[0].session, recalled.knowledge[0].channel),
            origin.0,
            "recorded with the channel it came from, of its session"
        );

        sessions.set_privacy(hers, PrivacyConfig::Private).await;
        assert!(
            recall(&memory, &sessions, agent, elsewhere.clone()).await.text.is_empty(),
            "no longer, once the session is private"
        );
        sessions.delete(hers).await;
        assert!(
            recall(&memory, &sessions, agent, elsewhere.clone())
                .await
                .text
                .contains("Kaya likes tea."),
            "of a session that is gone, what it agreed to then"
        );

        let in_bobs = recall(
            &memory,
            &sessions,
            agent,
            sessions.create_channel(bobs, Classification::general(Confidentiality::Internal)).await,
        )
        .await;
        assert!(in_bobs.text.is_empty(), "not in someone else's session");

        // What was said while the session was private stays there, even
        // after it lets others read.
        sessions.restore(hers, alice).await;
        remember(
            &memory,
            &sessions,
            agent,
            sessions.create_channel(hers, Classification::general(Confidentiality::Internal)).await,
            "Kaya is moving.",
        )
        .await;
        sessions.set_privacy(hers, PrivacyConfig::SameOwner).await;
        let recalled = recall(
            &memory,
            &sessions,
            agent,
            sessions
                .create_channel(other, Classification::general(Confidentiality::Internal))
                .await,
        )
        .await;
        assert!(
            recalled.text.contains("Kaya likes tea.") && !recalled.text.contains("Kaya is moving."),
            "{}",
            recalled.text
        );
    }

    /// Issue 518: the plugin commits only what is the work's to change, whatever a turn staged -
    /// an entry recalled where the work reads, or a new one of a number it reserved and never
    /// gave, classified within the work -, all or none, and derives where a change was made from
    /// the work's place.
    #[tokio::test]
    async fn the_plugin_commits_only_what_is_the_works_to_change() {
        let mut sessions = Sessions::under(Default::default());
        let owner = sessions.user("owner").await;
        let agent = sessions.agent(owner).await;
        let memory = component(ActorId::User(owner));
        let session = sessions.create(owner, PrivacyConfig::Private).await;
        let internal = Classification::general(Confidentiality::Internal);
        let team = sessions.create_channel(session, internal.clone()).await;
        let public = sessions
            .create_channel(session, Classification::general(Confidentiality::Public))
            .await;
        remember(&memory, &sessions, agent, team.clone(), "Kaya likes tea.").await;
        let commit = |at: &At, kind: &'static str, changes: &[MemoryChange]| {
            let runtime = AgentRuntime::in_test(memory.runtime_in(&sessions, at, agent));
            let mut staged = StagedChanges::default();
            for change in changes {
                staged.push(change).unwrap();
            }
            let work = runtime.work(&work_for(ActorId::User(owner), at.1.clone()));
            async move { work.commit_staged(&staged, kind, MessageId::new()).await }
        };
        let reserve = || async {
            let runtime: Arc<dyn ActorRuntime> =
                Arc::new(AgentRuntime::in_test(memory.runtime_in(&sessions, &team, agent)));
            let work = runtime.work(&work_for(ActorId::User(owner), team.1.clone()));
            let writer = work.writer::<dyn MemoryWriter>().await;
            writer.expect("its writer").reserve_id().await.unwrap()
        };
        let invalid = |result| matches!(result, Err(CommitError::Invalid(_)));
        let new = |id, classification| {
            MemoryChange(Change::Add { id, text: "new".into(), classification })
        };

        let forget = MemoryChange(Change::Remove { id: MemoryId(1) });
        let update = MemoryChange(Change::Update {
            id: MemoryId(1),
            text: "Kaya likes coffee.".into(),
            classification: Classification::PUBLIC,
        });
        assert!(
            invalid(commit(&public, MemoryChange::KIND, &[update]).await),
            "not recalled there"
        );
        assert!(invalid(commit(&public, MemoryChange::KIND, slice::from_ref(&forget)).await));
        let made_up = new(MemoryId(9), internal.clone());
        assert!(invalid(commit(&team, MemoryChange::KIND, &[made_up]).await), "never reserved");
        let given = new(MemoryId(1), internal.clone());
        assert!(invalid(commit(&team, MemoryChange::KIND, &[given]).await), "given already");
        let twice = new(reserve().await, internal.clone());
        let both = [twice.clone(), twice];
        assert!(invalid(commit(&team, MemoryChange::KIND, &both).await), "one number, one entry");
        let above = new(reserve().await, Classification::general(Confidentiality::Confidential));
        assert!(invalid(commit(&team, MemoryChange::KIND, &[above]).await), "not above the work");
        let unknown = commit(&team, "nothing", &[]).await;
        assert!(matches!(unknown, Err(CommitError::NotOffered(_))), "no writer commits it");
        assert_eq!(sessions.remembered(agent).await.len(), 1, "nothing of it committed");

        let here = new(reserve().await, Classification::PUBLIC);
        commit(&public, MemoryChange::KIND, &[here]).await.expect("its own to remember");
        let remembered = sessions.remembered(agent).await;
        assert_eq!(remembered[1].origin.channel, public.0 .1, "made where the work reads from");
        commit(&team, MemoryChange::KIND, &[forget]).await.expect("recalled where it is forgotten");
        assert_eq!(sessions.remembered(agent).await.len(), 1);
    }
}
