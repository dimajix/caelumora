//! The kernel: what everything in a process shares, built once, and the runtimes it gives a channel
//! and an actor.
//!
//! - The `Kernel` holds the process-wide services and managers: the stores it is given and their
//!   policies, the event bus, and the controllers and component kinds the `KernelBuilder`
//!   (`builder`) makes once, of the configuration and what the plugins register.
//! - A `ChannelRuntime` (`channel`) is what a channel is built with: the
//!   services it reads once, by name, the user commands and controller of
//!   its session, and a handle to the channel itself (issues 360, 361).
//! - A `ParticipantRuntime` (`actor`) is what a participant's actor runs with: the context it
//!   acts in and what concerns this actor alone (issues 69, 359, 516).
//! - An `ActorRuntime` (`agent`) is what the actor of an agent runs with, on the agent side: the
//!   one interface its kind is given, which the kernel's `AgentRuntime` serves (issue 516); each
//!   piece of its work is bound as a `WorkRuntime`, which `AgentWork` serves (`work`, issue 644).
//! - What the plugins and the kernel bind to the views of an agent's work is kept as its extensions
//!   (`extension`, issue 516); where the stores keep the work's session and channel on the host is
//!   one of the kernel's (`directories`, issue 577).
//! - The `KernelPlugin` (`plugin`) joins the kernel to a program as services of the microkernel:
//!   the locks and the kernel itself. `microkernel_of` makes a program's composition of the
//!   sections of its configuration.
//! - In whose name an actor acts or a graph of components is built is an `Acting` (`acting`, issues
//!   516, 520): what the kernel builds the context of each call from.

mod acting;
mod actor;
mod agent;
mod builder;
mod call_policy;
mod channel;
mod directories;
mod extension;
mod plugin;
mod work;

pub use acting::Acting;
pub(crate) use acting::{owner_context, ActingKind};
pub use actor::ParticipantRuntime;
pub use agent::AgentRuntime;
pub(crate) use builder::KernelBuilder;
pub(crate) use channel::ChannelRuntime;
pub use extension::WorkExtensions;
#[cfg(any(test, feature = "test-support"))]
pub(crate) use plugin::{kernel_service, locks};
pub use plugin::{microkernel_of, KernelPlugin};

use crate::component::ComponentRegistry;
use crate::lock::KernelExecutor;
use crate::seed::{self, SeedSection};
use crate::session::actor::{AgentBuilder, AgentKinds, OutboxManager};
use crate::session::attachment::AttachmentManager;
use crate::session::channel::{ActorDirectory, ChannelStates, Participation, UserChannelStates};
use crate::session::command::{command_providers, CommandExecutor};
use crate::session::view::{Viewer, Views};
use crate::session::{SessionManager, SessionRegister};
use crate::workspace::reaper::ProcessReaper;
use anyhow::Result;
use caelumora_agents::AgentManager;
use caelumora_api::component::Services;
use caelumora_components::ComponentBuilder;
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::project::Project;
use caelumora_domain::prompt_catalogue::PromptCatalogue;
use caelumora_domain::session::Session;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::scoped::ScopedEntities;
use caelumora_events::bus::EventBus;
use caelumora_groups::GroupManager;
use caelumora_projects::ProjectManager;
use caelumora_secrets::SecretManager;
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::{AccessPolicy, Policies};
use caelumora_store::history::HistoryStore;
use caelumora_store::transcript::TranscriptStore;
use caelumora_store::{EntityStores, StateStore};
use caelumora_users::UserManager;
use caelumora_workspaces::WorkspaceManager;
use extension::Extensions;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// The services and managers everything in a process shares, made once by the `KernelBuilder`.
#[derive(Debug)]
pub struct Kernel {
    /// Who may do what, and - asked beside it, never by it - what may flow
    /// where and who is cleared for what (issue 304): those its stores are
    /// checked by (issue 449).
    policies: Policies,
    state_store: Arc<dyn StateStore>,
    /// The read side of the histories the states hold (issue 379).
    history_store: Arc<dyn HistoryStore>,
    /// The read side of the agents' transcripts the states hold (issue 380).
    transcript_store: Arc<dyn TranscriptStore>,
    entity_stores: EntityStores,
    secret_manager: Arc<SecretManager>,
    /// The one writer of user records, asked at a login (issue 306).
    user_manager: Arc<UserManager>,
    /// The kinds of components the kernel and its plugins registered.
    component_registry: Arc<ComponentRegistry>,
    component_builder: Arc<ComponentBuilder>,
    /// What builds an agent's actor, by the kinds of agent it runs.
    agent_builder: Arc<AgentBuilder>,
    event_bus: Arc<EventBus>,
    /// The users and agents the sessions name, as they are in this instance.
    actor_directory: ActorDirectory,
    /// The states of the channels, one controller of each in this instance.
    channel_states: Arc<ChannelStates>,
    /// The states of the users in channels, one controller of each in this instance.
    user_channel_states: Arc<UserChannelStates>,
    /// The decisions on participants: whether one may run, take part in a channel, and act for
    /// whom (issue 356).
    participation: Arc<Participation>,
    commands: ComponentConfig,
    /// What the system restricts of tool calls everywhere
    /// (`AppConfig::approvals`, issue 13).
    approval_rules: Arc<[ApprovalRule]>,
    /// The one owner of workspaces and their places (issue 253).
    workspaces: Arc<WorkspaceManager>,
    /// What ends the processes nobody may run any longer (issues 254, 344).
    process_reaper: Arc<ProcessReaper>,
    /// The one owner of the content of attachments (issue 282).
    attachments: Arc<AttachmentManager>,
    /// The one maker of teams (issue 286).
    groups: Arc<GroupManager>,
    /// The one that makes projects and holds their lifecycle (issue 467).
    projects: Arc<ProjectManager>,
    /// The lifecycle of projects, the one the `ProjectManager` holds.
    project_lifecycle: Arc<Lifecycle<Project>>,
    /// The one owner of agents' lifecycle (issue 314).
    agents: Arc<AgentManager>,
    /// The one owner of the actors' outboxes, which outlive their runs (issue 386).
    outboxes: Arc<OutboxManager>,
    /// What deletes, restores and purges what lies in a scope with what
    /// holds it (issues 178, 319).
    scoped: Arc<ScopedEntities>,
    /// The services components may use (issue 296), each given to the
    /// kinds that declare it (`ComponentKind::uses`), and the views.
    services: Services,
    /// What the plugins and the kernel bind to an agent's work (issue 516).
    extensions: Extensions,
    /// The texts given to models (issue 57), also among the `services`: what the kernel itself
    /// words for a model - what an agent saw, as its context is resolved again.
    prompts: Arc<PromptCatalogue>,
    /// The sections of the seed the plugins claimed (issue 323).
    seed_sections: BTreeMap<String, Arc<dyn SeedSection>>,
    /// What carries out the procedures, bound to the kernel.
    procedures: Arc<KernelExecutor>,
    /// The register of the sessions that run in this process, which knows the kernel weakly, made
    /// with it (issue 601).
    register: Arc<SessionRegister>,
    /// The lifecycles of sessions and their channels (issue 639).
    sessions: Arc<SessionManager>,
}

impl Kernel {
    /// Puts what the seed files `paths` name hold into the stores (issue 105, `seed::files`): the
    /// kernel's sections and those the plugins claimed.
    ///
    /// # Errors
    /// As `seed::load`.
    pub async fn seed(&self, paths: &[PathBuf]) -> Result<()> {
        seed::load(&self.entity_stores, self.confidentiality().as_ref(), &self.seed_sections, paths)
            .await
    }

    /// The executor for the user commands of `session`: the global ones and those of the session's
    /// components (issue 28), functions among them (issue 645), built once for all of its channels,
    /// in the name of the session's owner (`acting::owner_context`, issue 321).
    ///
    /// # Errors
    /// A `ComponentError` if a command component cannot be built or two provide the same command -
    /// the session does not start then; whatever the store reports reading its owner.
    pub async fn new_command_executor(&self, session: &Session) -> Result<CommandExecutor> {
        let owner = session.security_attributes.owner_id;
        let security = owner_context(&self.user_manager, owner).await?;
        let context = Acting::given(security).build_context(self.services().clone());
        let mut providers = Vec::new();
        // Each configuration on its own, so that component ids only need to
        // be unique within one of them.
        for config in [&self.commands, &session.components] {
            let container = self
                .component_builder
                .build(config, CommandExecutor::COMPONENT_FACETS, &context)
                .await?;
            providers.extend(command_providers(&container)?);
        }
        Ok(CommandExecutor::new(Arc::clone(self.access_policy()), providers)?)
    }

    pub fn event_bus(&self) -> &Arc<EventBus> {
        &self.event_bus
    }

    /// The policies of the process, the pair its stores are checked by.
    pub fn policies(&self) -> &Policies {
        &self.policies
    }

    /// Who may do what.
    pub fn access_policy(&self) -> &Arc<dyn AccessPolicy> {
        self.policies.access_policy()
    }

    /// What may flow where, and who is cleared for what (issue 304).
    pub fn confidentiality(&self) -> &Arc<dyn ConfidentialityPolicy> {
        self.policies.confidentiality()
    }

    pub fn state_store(&self) -> &Arc<dyn StateStore> {
        &self.state_store
    }

    /// The read side of the histories the states hold (issue 379).
    pub fn history_store(&self) -> &Arc<dyn HistoryStore> {
        &self.history_store
    }

    /// The read side of the agents' transcripts the states hold (issue 380).
    pub fn transcript_store(&self) -> &Arc<dyn TranscriptStore> {
        &self.transcript_store
    }

    /// The stores of the entities, one per kind (issue 323).
    pub fn entity_stores(&self) -> &EntityStores {
        &self.entity_stores
    }

    pub fn secret_manager(&self) -> &Arc<SecretManager> {
        &self.secret_manager
    }

    /// The one writer of user records, which authenticates a login against the configured user
    /// backends and hands out the users' controllers.
    pub fn user_manager(&self) -> &Arc<UserManager> {
        &self.user_manager
    }

    pub fn services(&self) -> &Services {
        &self.services
    }

    /// What the plugins and the kernel bind to an agent's work (issue 516), which the actor's
    /// runtime makes as its work asks (`WorkRuntime::reader`, `writer`).
    fn extensions(&self) -> &Extensions {
        &self.extensions
    }

    /// The texts given to models (issue 57).
    pub fn prompts(&self) -> &Arc<PromptCatalogue> {
        &self.prompts
    }

    /// The kinds of agent it runs: in how many threads their agents take part, and which facets
    /// their components are asked for.
    pub fn agent_kinds(&self) -> &Arc<AgentKinds> {
        self.agent_builder.kinds()
    }

    /// What builds an agent's actor and its components, as its kind was registered.
    pub fn agent_builder(&self) -> &Arc<AgentBuilder> {
        &self.agent_builder
    }

    /// The kinds of components the kernel and its plugins registered.
    pub fn component_registry(&self) -> &Arc<ComponentRegistry> {
        &self.component_registry
    }

    /// What the components of a configuration are built by.
    pub fn component_builder(&self) -> &Arc<ComponentBuilder> {
        &self.component_builder
    }

    /// The users and agents the sessions name, as they are in this instance.
    #[expect(private_interfaces, reason = "participants are resolved by the kernel alone")]
    pub fn actor_directory(&self) -> &ActorDirectory {
        &self.actor_directory
    }

    /// The states of the channels, one controller of each in this instance.
    #[expect(private_interfaces, reason = "the states of channels are written by the kernel alone")]
    pub fn channel_states(&self) -> &Arc<ChannelStates> {
        &self.channel_states
    }

    /// The states of the users in channels: up to where each of them read a channel's threads.
    pub fn user_channel_states(&self) -> &Arc<UserChannelStates> {
        &self.user_channel_states
    }

    /// The decisions on participants: whether one may run, take part in a channel, and act for
    /// whom (issue 356).
    pub(crate) fn participation(&self) -> &Arc<Participation> {
        &self.participation
    }

    /// What the system restricts of tool calls everywhere (issue 13).
    pub fn approval_rules(&self) -> &Arc<[ApprovalRule]> {
        &self.approval_rules
    }

    /// The one owner of workspaces and their places, which hands out their controllers.
    pub fn workspace_manager(&self) -> &Arc<WorkspaceManager> {
        &self.workspaces
    }

    /// What carries out the procedures - one per process: for the entry points, which make them,
    /// never for a building block of one.
    pub fn procedures(&self) -> &Arc<KernelExecutor> {
        &self.procedures
    }

    /// The lifecycles of sessions and their channels, the own projects of sessions, and the one
    /// controller of each session and channel in this instance.
    pub(crate) fn session_manager(&self) -> &Arc<SessionManager> {
        &self.sessions
    }

    /// The sessions that run in this process, by which the procedures reach them as they are
    /// carried out (issues 593, 601).
    pub(crate) fn session_register(&self) -> &Arc<SessionRegister> {
        &self.register
    }

    /// The root of the views (issue 163) for `viewer`: every session it may read, and from there
    /// their channels and participants, running or not.
    pub fn views(&self, viewer: Viewer) -> Views {
        Views::new(self, Arc::<SessionRegister>::clone(&self.register), viewer)
    }

    /// What ends the processes nobody may run any longer (issues 254, 344).
    pub(crate) fn process_reaper(&self) -> &Arc<ProcessReaper> {
        &self.process_reaper
    }

    /// The one owner of the content of attachments (issue 282).
    pub fn attachment_manager(&self) -> &Arc<AttachmentManager> {
        &self.attachments
    }

    /// The one maker of teams, which hands out the controllers that change them.
    pub fn group_manager(&self) -> &Arc<GroupManager> {
        &self.groups
    }

    /// The one owner of projects, which makes shared ones, holds the lifecycle of every one and
    /// hands out their controllers.
    pub fn project_manager(&self) -> &Arc<ProjectManager> {
        &self.projects
    }

    /// The one owner of agents' lifecycle, which hands out their controllers and personalities.
    pub fn agent_manager(&self) -> &Arc<AgentManager> {
        &self.agents
    }

    /// The one owner of the actors' outboxes, which outlive their runs (issue 386).
    pub(crate) fn outbox_manager(&self) -> &Arc<OutboxManager> {
        &self.outboxes
    }

    /// What deletes, restores and purges what lies in a scope with what
    /// holds it (issues 178, 319).
    pub(crate) fn scoped_entities(&self) -> &Arc<ScopedEntities> {
        &self.scoped
    }
}

/// The lifecycle of projects `kernel` holds, of shared ones and of the own projects of sessions.
///
/// It is no method of the kernel, which plugins and frontends hold: by it a project can be purged
/// in the system's name, without its locks and leaving behind what lies in it.
pub(crate) fn project_lifecycle(kernel: &Kernel) -> &Arc<Lifecycle<Project>> {
    &kernel.project_lifecycle
}
