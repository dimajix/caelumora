//! `KernelBuilder`: what makes the `Kernel` of a process, of its own services and managers and of
//! what the plugins of the microkernel bring.
//!
//! The builder makes its own services and managers first, collecting what the plugins of the
//! microkernel bring, then what goes with both: the lifecycle of channels with its dependents and
//! the kinds held in scopes. What the kernel provides to the other services is the holders of its
//! scopes (`scope_holders`).

use super::directories::WorkDirectories;
use super::extension::{Extensions, WorkExtensions};
use super::Kernel;
use crate::component::{ComponentFactories, ComponentRegistry};
use crate::dependent::{SessionChannels, States};
use crate::lock;
use crate::scoped::scope_holders;
use crate::seed::{self, SeedSection};
use crate::session::actor::{AgentBuilder, AgentKinds, OutboxManager};
use crate::session::attachment::AttachmentManager;
use crate::session::channel::{
    ActorDirectory, ChannelLoop, ChannelStates, Participation, UserChannelStates,
};
use crate::session::command::{CommandExecutor, SessionOperations};
use crate::session::{self, SessionManager, SessionRegister};
use crate::workspace::reaper::ProcessReaper;
use crate::workspace::{UsableWorkspace, WorkspaceUse};
use anyhow::{bail, Result};
use caelumora_agents::AgentManager;
use caelumora_api::actor::AgentKind;
use caelumora_api::component::Face;
use caelumora_api::component::Services;
use caelumora_api::directories::StoreDirectoriesReader;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::session_operations::{SessionOperationsReader, SessionOperationsWriter};
use caelumora_api::workspace::{WorkspaceReader, WorkspaceWriter};
use caelumora_components::ComponentBuilder;
use caelumora_content::ContentStorage;
use caelumora_domain::agent::{Agent, Personality};
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::Channel;
use caelumora_domain::component::{ComponentBundle, ComponentConfig};
use caelumora_domain::config::AppConfig;
use caelumora_domain::project::Project;
use caelumora_domain::prompt_catalogue::{
    NamespaceTexts, PromptCatalogue, DEFAULT_VARIANT, KERNEL, KERNEL_PROMPTS,
};
use caelumora_domain::session::Session;
use caelumora_domain::store::Stored;
use caelumora_domain::template::SessionTemplate;
use caelumora_domain::type_map::{ErasedArc, TypeKey};
use caelumora_domain::workspace::Workspace;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::scoped::{HeldKind, ScopeHolders, ScopedEntities};
use caelumora_events::bus::EventBus;
use caelumora_factory::{BackendFactories, Backends, NamedBackends, Registrar, Registrations};
use caelumora_groups::{GroupManager, ParticipantGroups};
use caelumora_locks::{ProcedureExecutor, SessionLeases};
use caelumora_microkernel::Wiring;
use caelumora_projects::{OwnProject, ProjectManager};
use caelumora_secrets::SecretManager;
use caelumora_security::Policies;
use caelumora_store::directories::StoreDirectories;
use caelumora_store::{EntityStore, EntityStores, Persistence};
use caelumora_users::UserManager;
use caelumora_workspaces::storage::WorkspaceStorage;
use caelumora_workspaces::WorkspaceManager;
use std::collections::BTreeMap;
use std::fmt;
use std::mem;
use std::path::PathBuf;
use std::sync::{Arc, Weak};

/// What builds the `Kernel`: the kernel's services and managers, made first, their backends
/// collected from the plugins of the platform, and what the plugins of the platform and of the
/// agent side bring to the extension points the kernel collects. `build` makes the kernel of it,
/// with what goes with what the plugins brought: the lifecycle of channels with their dependents
/// and the kinds held in scopes, the kernel's before the plugins'.
pub struct KernelBuilder {
    persistence: Persistence,
    /// What carries out the procedures, which the kernel binds to itself.
    procedures: Arc<ProcedureExecutor>,
    /// The leases of this process on sessions, which the procedures share with the sessions that
    /// run here.
    leases: Arc<SessionLeases>,
    entity_stores: EntityStores,
    secret_manager: Arc<SecretManager>,
    user_manager: Arc<UserManager>,
    policies: Policies,
    component_registry: ComponentRegistry,
    /// The kinds of agent the program runs (issue 370).
    agent_kinds: AgentKinds,
    component_defaults: ComponentConfig,
    commands: ComponentConfig,
    approval_rules: Arc<[ApprovalRule]>,
    event_bus: Arc<EventBus>,
    workspaces: Arc<WorkspaceManager>,
    /// The storages of workspaces, whose processes the `ProcessReaper` ends.
    storages: Arc<NamedBackends<dyn WorkspaceStorage>>,
    attachments: Arc<AttachmentManager>,
    groups: Arc<GroupManager>,
    /// The dependent part by which the groups of participants follow sessions, channels and
    /// projects, given to the lifecycles and the documents of those kinds alike.
    participant_groups: Arc<ParticipantGroups>,
    /// The manager of the agents, offered as a service once the kernel is built.
    agents: Arc<AgentManager>,
    /// The lifecycles of agents and personalities, which go with the holders of the scopes they
    /// lie in (`held_kinds`).
    agent_lifecycle: Arc<Lifecycle<Agent>>,
    personality_lifecycle: Arc<Lifecycle<Personality>>,
    /// The manager of the projects, and the lifecycle of projects it holds.
    projects: Arc<ProjectManager>,
    project_lifecycle: Arc<Lifecycle<Project>>,
    /// The lifecycle of session templates, which goes with the holders of the scopes they lie in
    /// (`held_kinds`).
    template_lifecycle: Arc<Lifecycle<SessionTemplate>>,
    /// What the components of a configuration are built by.
    component_builder: Arc<ComponentBuilder>,
    /// The lifecycle of the component bundles a `ref` names, which goes with the holders of the
    /// scopes they lie in (`held_kinds`).
    bundle_lifecycle: Arc<Lifecycle<ComponentBundle>>,
    /// The dependents of channels the plugins of the microkernel provide, which the lifecycle of
    /// channels, made with the kernel, purges after the kernel's own.
    channel_dependents: Vec<Arc<dyn Dependent<Channel>>>,
    /// The lifecycle of workspaces, which the `WorkspaceManager` holds and which goes with the
    /// holders of the scopes workspaces lie in (`held_kinds`).
    workspace_lifecycle: Arc<Lifecycle<Workspace>>,
    /// The kinds of the plugins of the microkernel that lie in scopes (`dyn HeldKind`), gone
    /// through with their holders after the kernel's.
    plugin_held_kinds: Vec<Arc<dyn HeldKind>>,
    /// The holders of scopes, which guard the lifecycles of the kinds with a scope (issue 458).
    scope_holders: Arc<dyn ScopeHolders>,
    /// The services offered to the component kinds that use them, to the views and to the routes.
    services: Registrations<TypeKey, ErasedArc>,
    /// What the plugins and the kernel bind to an agent's work.
    extensions: Extensions,
    /// The texts given to models, the kernel's and those the plugins of the platform and of the
    /// agent side bring; a service once the kernel is built.
    prompts: PromptCatalogue,
    /// The variants of the texts the configuration names, read once every plugin added its texts.
    prompt_variants: BTreeMap<String, PathBuf>,
    /// The sections of the seed files the plugins of the platform bring, by their names.
    seed_sections: BTreeMap<String, Arc<dyn SeedSection>>,
}

impl fmt::Debug for KernelBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelBuilder")
            .field("services", &self.services.iter().map(|(s, _, _)| s.name()).collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl KernelBuilder {
    /// The builder of the kernel `config` describes, of the services `wiring` hands the service
    /// `kernel`.
    ///
    /// Of `wiring` it takes the stores (`Persistence`), the `SecretManager`, the `UserManager`, the
    /// `GroupManager` with the `ParticipantGroups`, the `EventBus`, the `ProcedureExecutor`, the
    /// `AgentManager` with the lifecycles of agents and personalities, the `ProjectManager` with
    /// the lifecycle of projects, the lifecycle of session templates, the `ComponentBuilder` with
    /// the lifecycle of component bundles, the `WorkspaceManager` with the lifecycle and the
    /// storages of workspaces, the `SessionLeases` and the storages of content. The kernel checks
    /// by the policies of its stores, and by no others. The procedures and the sessions that run
    /// here share the leases.
    ///
    /// Of `config`, the kernel takes what it runs by itself, so that a binary cannot drop a
    /// configured part for a default: the global user commands (`commands`), the components that
    /// replace built-in defaults of facets of which an agent has one (`component_defaults`), what
    /// the system restricts of tool calls (`approvals`) and what a message may carry
    /// (`attachments`). The component kinds agents and sessions are built from are the kernel's own
    /// (`session::register_all`); a plugin of the platform or of the agent side brings its own
    /// (`ComponentFactories`), as it brings its texts (`NamespaceTexts`) and its services
    /// (`Services`), which the kernel offers beside its own to the views, the routes and every kind
    /// that is not of the agent side, and those of the agent side to its kinds; a plugin of the
    /// agent side brings its kinds of agent (`AgentKind`); a plugin of the platform brings what it
    /// binds to an agent's work (`WorkExtensions`), bound beside the kernel's own extensions, the
    /// kinds that lie in scopes (`dyn HeldKind`), which go with their holders after the kernel's,
    /// the sections of the seed files they seed (`dyn SeedSection`), and the dependents of channels
    /// (`dyn Dependent<Channel>`), which the lifecycle of channels purges after the kernel's own; a
    /// test adds stand-ins, such as a model of its own (`register_test_kinds`). Their
    /// configurations are built by the `ComponentBuilder`, over the registry once the kernel is
    /// built. Of the backends `wiring` hands the service `kernel`, it makes what tells the
    /// directories beside the entity store it names, where its type has it.
    ///
    /// # Errors
    /// `Undeclared` or `Uncollected` if `wiring` is not of a service that declares it uses these
    /// services and collects the factories of the backends it makes, the component kinds, the
    /// services they use, the texts, the kinds of agent, the extensions, the held kinds, the
    /// sections of the seed and the dependents of channels, as the service `kernel` does; if a
    /// plugin of the microkernel brings a component kind or a kind of agent registered already, a
    /// service offered already, texts that cannot be added, an extension bound already, a committer
    /// of a kind committed already, a commit by a writer bound by none, or a section of the seed
    /// another brings; if a store of the kernel's kinds cannot be opened, or what tells the
    /// directories cannot be made; if a plugin of the platform brings a type of backend registered
    /// already.
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    pub fn new(config: &AppConfig, wiring: &Wiring<'_>) -> Result<Self> {
        let persistence = wiring.get::<Persistence>()?.as_ref().clone();
        let secret_manager = wiring.get::<SecretManager>()?;
        let user_manager = wiring.get::<UserManager>()?;
        let groups = wiring.get::<GroupManager>()?;
        let participant_groups = wiring.get::<ParticipantGroups>()?;
        let agents = wiring.get::<AgentManager>()?;
        let agent_lifecycle = wiring.get::<Lifecycle<Agent>>()?;
        let personality_lifecycle = wiring.get::<Lifecycle<Personality>>()?;
        let projects = wiring.get::<ProjectManager>()?;
        let project_lifecycle = wiring.get::<Lifecycle<Project>>()?;
        let template_lifecycle = wiring.get::<Lifecycle<SessionTemplate>>()?;
        let component_builder = wiring.get::<ComponentBuilder>()?;
        let bundle_lifecycle = wiring.get::<Lifecycle<ComponentBundle>>()?;
        let workspaces = wiring.get::<WorkspaceManager>()?;
        let workspace_lifecycle = wiring.get::<Lifecycle<Workspace>>()?;
        let storages = wiring.get::<NamedBackends<dyn WorkspaceStorage>>()?;
        let event_bus = wiring.get::<EventBus>()?;
        let procedures = wiring.get::<ProcedureExecutor>()?;
        let leases = wiring.get::<SessionLeases>()?;
        let policies = persistence.policies().clone();
        let access_policy = Arc::clone(policies.access_policy());
        let confidentiality = Arc::clone(policies.confidentiality());
        let entity_stores = EntityStores::open(&persistence)?;
        let scope_holders = scope_holders(&entity_stores);
        // What a backend may ask for: the policies and the secrets.
        let backend_services = Services::empty()
            .with(Arc::clone(&access_policy))
            .with(Arc::clone(&confidentiality))
            .with(Arc::clone(&secret_manager));
        // What goes with the entity store, of its configuration, where its type has it.
        let entity_store = &config.persistence.entity_store;
        let plugins = wiring.collected::<dyn BackendFactories<dyn StoreDirectories>>()?;
        let mut beside = Backends::new(Registrar::Kernel);
        beside.collect(&plugins).map_err(|e| wiring.failed(e))?;
        let directories = beside
            .knows(&entity_store.kind)
            .then(|| {
                beside.make_one(
                    "store directories",
                    "entity_store",
                    entity_store,
                    &backend_services,
                )
            })
            .transpose()?;
        let content_storages = wiring.get::<NamedBackends<dyn ContentStorage>>()?;
        let attachments = Arc::new(AttachmentManager::new(
            Arc::clone(&confidentiality),
            Arc::clone(&content_storages),
            &config.attachments,
        )?);
        let mut services =
            Registrations::new(|service: &TypeKey| format!("The service {}", service.name()));
        let kernel_services = [
            ErasedArc::of(Arc::clone(&access_policy)),
            ErasedArc::of(Arc::clone(&confidentiality)),
            ErasedArc::of(Arc::clone(&secret_manager)),
            ErasedArc::of(Arc::clone(&workspaces)),
            ErasedArc::of(Arc::clone(&attachments)),
        ];
        for service in kernel_services {
            services.insert(service.key(), service, Registrar::Kernel)?;
        }
        for (registrar, offered) in wiring.collected::<Services>()? {
            for service in offered.values() {
                services.insert(service.key(), service.clone(), registrar)?;
            }
        }
        // The kernel's texts and kinds, then what the plugins of the platform and of the agent side
        // bring, before a test adds its own.
        let mut prompts = PromptCatalogue::new();
        prompts.add(KERNEL, KERNEL_PROMPTS)?;
        prompts.collect(&wiring.collected::<NamespaceTexts>()?)?;
        let mut component_registry = ComponentRegistry::default();
        session::register_all(&mut component_registry)?;
        component_registry.collect(&wiring.collected::<dyn ComponentFactories>()?)?;
        let mut agent_kinds = AgentKinds::default();
        for (registrar, kind) in wiring.collected::<AgentKind>()? {
            agent_kinds.register(kind, registrar)?;
        }
        let mut extensions = Self::kernel_extensions(directories)?;
        extensions.collect(&wiring.collected::<WorkExtensions>()?)?;
        let held = wiring.collected::<dyn HeldKind>()?;
        let held = held.into_iter().map(|(_, held)| held).collect();
        let seed_sections = seed::sections(wiring.collected::<dyn SeedSection>()?)?;
        let channel_dependents = wiring.collected::<dyn Dependent<Channel>>()?;
        let channel_dependents = channel_dependents.into_iter().map(|(_, each)| each).collect();
        Ok(Self {
            persistence,
            procedures,
            leases,
            entity_stores,
            secret_manager,
            user_manager,
            policies,
            component_registry,
            agent_kinds,
            component_defaults: config.component_defaults.clone(),
            commands: config.commands.clone(),
            approval_rules: config.approvals.rules.clone().into(),
            event_bus,
            workspaces,
            storages,
            attachments,
            groups,
            participant_groups,
            agents,
            agent_lifecycle,
            personality_lifecycle,
            projects,
            project_lifecycle,
            template_lifecycle,
            component_builder,
            bundle_lifecycle,
            channel_dependents,
            workspace_lifecycle,
            plugin_held_kinds: held,
            scope_holders,
            services,
            extensions,
            prompts,
            prompt_variants: config.prompts.clone(),
            seed_sections,
        })
    }

    /// The kernel's own extensions (issue 516): the workspace a work may use in its channel, as a
    /// reader and a writer, the session's operations an agent's work reaches in its channel, as a
    /// reader and a writer (issue 645), and where `directories`, the backend made beside the entity
    /// store where its type has one, keep the work's session and channel on the host (issue 577) -
    /// a reader bound also where there is none, which is offered nowhere then.
    fn kernel_extensions(directories: Option<Arc<dyn StoreDirectories>>) -> Result<Extensions> {
        let mut extensions = Extensions::default();
        let kernel = Registrar::Kernel;
        extensions.insert::<dyn StoreDirectoriesReader, _, _>(
            Face::Reader,
            kernel,
            move |session| {
                let directories = directories.clone();
                async move {
                    let found = WorkDirectories::of_work(directories?.as_ref(), &session).await?;
                    Some(Arc::new(found) as Arc<dyn StoreDirectoriesReader>)
                }
            },
        )?;
        extensions.insert::<dyn WorkspaceReader, _, _>(
            Face::Reader,
            kernel,
            |session| async move {
                let usable = UsableWorkspace::of_work(&session).await?;
                Some(Arc::new(usable) as Arc<dyn WorkspaceReader>)
            },
        )?;
        extensions.insert::<dyn WorkspaceWriter, _, _>(
            Face::Writer,
            kernel,
            |session| async move {
                WorkspaceUse::of_work(&session)
                    .map(|used| Arc::new(used) as Arc<dyn WorkspaceWriter>)
            },
        )?;
        extensions.insert::<dyn SessionOperationsReader, _, _>(
            Face::Reader,
            kernel,
            |session| async move {
                SessionOperations::of_work(&session)
                    .map(|operations| Arc::new(operations) as Arc<dyn SessionOperationsReader>)
            },
        )?;
        extensions.insert::<dyn SessionOperationsWriter, _, _>(
            Face::Writer,
            kernel,
            |session| async move {
                SessionOperations::of_work(&session)
                    .map(|operations| Arc::new(operations) as Arc<dyn SessionOperationsWriter>)
            },
        )?;
        Ok(extensions)
    }

    /// Offers the kernel's `service` to the component kinds that use it, to the views and to the
    /// routes (`Services`).
    ///
    /// # Errors
    /// `RegisteredTwice` if a plugin of either trust offers a service of its type already: none
    /// replaces it.
    fn provide<T: ?Sized + Send + Sync + 'static>(
        &mut self,
        service: Arc<T>,
    ) -> Result<(), RegisteredTwice> {
        let service = ErasedArc::of(service);
        self.services.insert(service.key(), service, Registrar::Kernel)
    }

    /// The lifecycle of the documents of a kernel's kind in `store`, asked by the kernel's policy
    /// and announced on its bus, purging `dependents` with a document, in their order, as it is
    /// purged or discarded.
    fn lifecycle<T: Stored>(
        &self,
        store: &Arc<dyn EntityStore<T>>,
        dependents: Vec<Arc<dyn Dependent<T>>>,
    ) -> Lifecycle<T> {
        let events = Arc::<EventBus>::clone(&self.event_bus);
        Lifecycle::new(store, events, Arc::clone(self.policies.access_policy()))
            .with_dependents(dependents)
    }

    /// The lifecycle of channels, with `dependents` and the group of their participants as their
    /// dependent part.
    fn channel_lifecycle(
        &self,
        dependents: Vec<Arc<dyn Dependent<Channel>>>,
    ) -> Arc<Lifecycle<Channel>> {
        let lifecycle = self.lifecycle(&self.entity_stores.channels, dependents);
        Arc::new(lifecycle.with_part(Arc::<ParticipantGroups>::clone(&self.participant_groups)))
    }

    /// The holders of the kernel's scopes, which the services that keep kinds in scopes bind.
    pub fn scope_holders(&self) -> &Arc<dyn ScopeHolders> {
        &self.scope_holders
    }

    /// The states of the users in channels, as the stores of the kernel keep them.
    fn user_channel_states(&self) -> UserChannelStates {
        UserChannelStates::new(
            self.persistence.state_store(),
            Arc::clone(&self.entity_stores.channels),
            self.persistence.history_store(),
        )
    }

    /// The lifecycle of sessions, with their channels as their dependent (`channels`), and as
    /// their dependent parts the groups of their participants and their own projects (`own`).
    fn session_lifecycle(
        &self,
        channels: &Arc<Lifecycle<Channel>>,
        own: &Arc<OwnProject>,
    ) -> Arc<Lifecycle<Session>> {
        let session_channels: Arc<dyn Dependent<Session>> =
            Arc::new(SessionChannels(Arc::clone(channels)));
        let lifecycle = self
            .lifecycle(&self.entity_stores.sessions, vec![session_channels])
            .with_part(Arc::<ParticipantGroups>::clone(&self.participant_groups))
            .with_part(Arc::<OwnProject>::clone(own));
        Arc::new(lifecycle)
    }

    /// The kinds whose documents holders hold in their scopes, each by its lifecycle.
    ///
    /// In this order:
    ///
    /// 1. the personalities, session templates and component bundles;
    /// 2. the agents (`agents`);
    /// 3. the workspaces;
    /// 4. the plugins' kinds: those the plugins of the microkernel provide, in their order.
    ///
    /// The lifecycles of the kinds of item 1 announce nothing, since nobody announces their
    /// lifecycle elsewhere either, and guard no holder, since only the seed makes them.
    fn held_kinds(&self) -> Vec<Arc<dyn HeldKind>> {
        let unannounced: [Arc<dyn HeldKind>; 3] = [
            Arc::<Lifecycle<Personality>>::clone(&self.personality_lifecycle),
            Arc::<Lifecycle<SessionTemplate>>::clone(&self.template_lifecycle),
            Arc::<Lifecycle<ComponentBundle>>::clone(&self.bundle_lifecycle),
        ];
        let workspaces = Arc::<Lifecycle<Workspace>>::clone(&self.workspace_lifecycle);
        let agents = Arc::<Lifecycle<Agent>>::clone(&self.agent_lifecycle);
        let kernels: [Arc<dyn HeldKind>; 2] = [agents, workspaces];
        let kernels = unannounced.into_iter().chain(kernels);
        kernels.chain(self.plugin_held_kinds.iter().map(Arc::clone)).collect()
    }

    /// Requires that what the plugins of the agent side registered keeps apart from the kernel:
    /// such a plugin is trusted for its honesty alone, and its components reach nothing of the
    /// kernel but through the interface they are given. Refused are a kind or a single of a facet
    /// the kernel builds in its own name, for a channel (`ChannelLoop`) or for the commands of a
    /// session (`CommandExecutor`), and a kind that uses a service that is neither the agent side's
    /// nor the texts. Functions are no such facet, as long as their kind needs no other component:
    /// a function reaches nothing but the arguments of its calls, so one of the agent side is among
    /// the commands as among an agent's tools (`CommandExecutor::AGENT_SIDE_FACETS`).
    ///
    /// # Errors
    /// As `ComponentRegistry::require_agent_side_apart_from_the_kernel`.
    fn require_agent_side_apart_from_the_kernel(&self) -> Result<()> {
        let channel = ChannelLoop::COMPONENT_FACETS.iter();
        let asked: Vec<TypeKey> = channel.chain(CommandExecutor::KERNEL_FACETS).copied().collect();
        let texts = TypeKey::of::<PromptCatalogue>();
        let needless = CommandExecutor::AGENT_SIDE_FACETS;
        self.component_registry.require_agent_side_apart_from_the_kernel(
            &asked,
            needless,
            |service| {
                service.id == texts.id
                    || self.services.registrar_of(service).is_some_and(Registrar::is_agent_side)
            },
        )
    }

    /// Requires that a plugin or the kernel binds every extension a component kind declares: a kind
    /// is never built without what it needs.
    ///
    /// # Errors
    /// Naming the first kind that needs one nothing binds.
    fn require_extensions_bound(&self) -> Result<()> {
        let unbound = self
            .component_registry
            .extensions_declared()
            .find(|(_, face, key)| !self.extensions.binds(*face, *key));
        if let Some((kind, face, key)) = unbound {
            bail!(
                "The component kind '{kind}' needs the {face} {}, which no plugin binds",
                key.name()
            );
        }
        Ok(())
    }

    /// The texts of the kernel and the plugins with the variants the configuration names, provided
    /// as a service: nothing is added to them afterwards.
    ///
    /// # Errors
    /// Of a variant that cannot be read, or texts provided already.
    fn complete_prompts(&mut self) -> Result<Arc<PromptCatalogue>> {
        // The default variant first: the others fall back to it.
        let (defaults, variants): (Vec<_>, Vec<_>) = self
            .prompt_variants
            .iter()
            .partition(|(variant, _)| variant.as_str() == DEFAULT_VARIANT);
        for (variant, dir) in defaults.into_iter().chain(variants) {
            self.prompts.add_variant(variant, dir)?;
        }
        let prompts = Arc::new(mem::take(&mut self.prompts));
        self.provide(Arc::clone(&prompts))?;
        Ok(prompts)
    }

    /// The services registered, as they are offered to the component kinds that use them, to the
    /// views and to the routes.
    fn offered(services: Registrations<TypeKey, ErasedArc>) -> Services {
        let mut offered = Services::empty();
        for (_, service) in services {
            offered.insert_erased(service);
        }
        offered
    }

    /// The kernel, with everything registered.
    ///
    /// # Errors
    /// The process does not start then:
    ///
    /// - a `ComponentError` if `component_defaults` cannot replace a default
    ///   (`ComponentRegistry::set_defaults`), or a storage of workspaces has a shell and no Tokio
    ///   runtime runs (`ProcessReaper::new`).
    pub fn build(mut self) -> Result<Arc<Kernel>> {
        self.require_extensions_bound()?;
        self.require_agent_side_apart_from_the_kernel()?;
        self.component_registry.set_defaults(&self.component_defaults)?;
        let prompts = self.complete_prompts()?;
        let states = Arc::new(States(self.persistence.state_store()));
        let agents = Arc::clone(&self.agents);
        self.provide(Arc::clone(&agents))?;
        let actor_directory = ActorDirectory::new(&self.user_manager, &agents);
        let process_reaper = ProcessReaper::new(
            Arc::clone(&self.entity_stores.sessions),
            Arc::clone(&self.entity_stores.channels),
            &self.event_bus,
            Arc::clone(&self.workspaces),
            actor_directory.clone(),
            Arc::clone(&self.storages),
        )?;
        let of_channels: [Arc<dyn Dependent<Channel>>; 2] =
            [states, Arc::<AttachmentManager>::clone(&self.attachments)];
        let of_channels = of_channels.into_iter().chain(mem::take(&mut self.channel_dependents));
        let channel_lifecycle = self.channel_lifecycle(of_channels.collect());
        let own_projects = Arc::new(OwnProject::new(&self.project_lifecycle));
        let session_lifecycle = self.session_lifecycle(&channel_lifecycle, &own_projects);
        let scoped = Arc::new(ScopedEntities::new(self.held_kinds()));
        let participation = Arc::new(Participation::new(&self.policies));
        let user_channel_states = Arc::new(self.user_channel_states());
        let services = Self::offered(self.services);
        let agent_builder = Arc::new(AgentBuilder::new(
            Arc::new(self.agent_kinds),
            Arc::clone(&self.component_builder),
            services.clone(),
        ));
        Ok(Arc::new_cyclic(|kernel| {
            let register = Arc::new(SessionRegister::new(
                Weak::clone(kernel),
                self.leases,
                &self.policies,
                Arc::clone(&self.event_bus),
                Arc::clone(&self.entity_stores.sessions),
            ));
            let sessions = Arc::new(SessionManager::new(
                session_lifecycle,
                channel_lifecycle,
                own_projects,
                Arc::clone(&self.participant_groups),
                Arc::<GroupManager>::clone(&self.groups),
                Arc::clone(self.policies.confidentiality()),
            ));
            Kernel {
                policies: self.policies,
                state_store: self.persistence.state_store(),
                history_store: self.persistence.history_store(),
                transcript_store: self.persistence.transcript_store(),
                entity_stores: self.entity_stores,
                secret_manager: self.secret_manager,
                user_manager: self.user_manager,
                component_registry: Arc::new(self.component_registry),
                component_builder: self.component_builder,
                agent_builder,
                event_bus: self.event_bus,
                actor_directory,
                channel_states: Arc::new(ChannelStates::new(self.persistence.state_store())),
                user_channel_states,
                participation,
                commands: self.commands,
                approval_rules: self.approval_rules,
                workspaces: self.workspaces,
                process_reaper,
                attachments: self.attachments,
                groups: self.groups,
                projects: self.projects,
                project_lifecycle: self.project_lifecycle,
                agents,
                outboxes: Arc::new(OutboxManager::new()),
                scoped,
                services,
                extensions: self.extensions,
                prompts,
                seed_sections: self.seed_sections,
                procedures: Arc::new(lock::bind(self.procedures, Weak::clone(kernel))),
                register,
                sessions,
            }
        }))
    }
}

/// What the tests do with a builder past its API, behind the feature `test-support` alone: register
/// component kinds of their own, such as stand-ins of a model.
#[cfg(any(test, feature = "test-support"))]
impl KernelBuilder {
    /// Registers the component kinds of a test with `register`, as the test's (`Registrar::Test`);
    /// what is registered after it is the kernel's again.
    ///
    /// # Errors
    /// As `register`.
    pub fn register_test_kinds(
        &mut self,
        register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice>,
    ) -> Result<(), RegisteredTwice> {
        self.component_registry.register_as_test(register)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::command::CommandProvider;
    use crate::session::moderator::{Moderator, ResponderPolicy};
    use crate::testing::{agent_kind, kernel_of, TestKernel};
    use caelumora_api::actor::{agent_factory, Threads};
    use caelumora_api::component::{ComponentFacets, ComponentKind, ComponentRegistration};
    use caelumora_api::function::FunctionProvider;
    use caelumora_api::model::LanguageModelClient;
    use caelumora_domain::agent::PersonalityKind;
    use caelumora_domain::command::HELP_KIND;
    use caelumora_domain::prompt_catalogue::PromptVariant;
    use caelumora_microkernel::{PluginBuilder, Reach, ServiceDecl, WiringError};
    use caelumora_security::{AccessPolicy, AllowAllPolicy};
    use caelumora_store::PersistenceBackend;
    use serde_json::Value;
    use std::fs;

    /// The processes of a storage with a shell are ended by a task, which needs a runtime.
    #[test]
    fn the_kernel_is_not_built_outside_a_runtime_where_a_storage_has_a_shell() {
        let dir = tempfile::tempdir().unwrap();
        for (shell, built) in [(false, true), (true, false)] {
            let root = dir.path().display();
            let yaml = format!("workspaces:\n  storage:\n    main:\n      type: local\n      root: \"{root}\"\n      shell: {shell}\n");
            let config = AppConfig::from_yaml(&yaml).unwrap();
            let kernel = TestKernel { config, ..Default::default() }.try_build().map(drop);
            assert_eq!(kernel.is_ok(), built, "with a shell: {shell}, got {kernel:?}");
            if let Err(refused) = kernel {
                assert!(refused.to_string().contains("needs a running runtime"), "{refused:#}");
            }
        }
    }

    /// A component kind of a plugin of the agent side keeps to the agent side: the kernel is not
    /// built where one, registered either way, provides a facet the kernel builds in its own name,
    /// also one the kernel's kinds need, or uses a service of the kernel but the texts, nor where a
    /// plugin of the agent side declares a single of the kernel's. The same kind, registered by the
    /// kernel or a plugin of the platform, may; and the agent side's own service is its kinds' to
    /// use.
    #[test]
    fn the_kernel_is_not_built_where_the_agent_side_reaches_what_is_the_kernel_s() {
        /// A service a plugin of the agent side offers its own kinds.
        #[derive(Debug)]
        struct OwnService;
        /// The kinds a plugin of the agent side registers, beside its own service.
        #[derive(Clone, Copy)]
        struct Brings(fn(&mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice>);
        impl ComponentFactories for Brings {
            fn register(
                &self,
                kinds: &mut ComponentRegistration<'_>,
            ) -> Result<(), RegisteredTwice> {
                (self.0)(kinds)
            }
        }
        impl caelumora_microkernel::Plugin for Brings {
            fn name(&self) -> &'static str {
                "brings"
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let own = Arc::new(Services::empty().with(Arc::new(OwnService)));
                let kinds: Arc<dyn ComponentFactories> = Arc::new(*self);
                let service = ServiceDecl::given("brings").offers(own, Reach::AGENT_SIDE);
                builder.service(service.offers(kinds, Reach::AGENT_SIDE))
            }
        }
        /// Registers the kind "brought", as `declare` declares it.
        fn brought(
            components: &mut ComponentRegistration<'_>,
            declare: fn(ComponentKind) -> ComponentKind,
        ) -> Result<(), RegisteredTwice> {
            components.register(declare(ComponentKind::new("brought")), |_, _| {
                Ok(ComponentFacets::empty())
            })
        }
        let built = |brings: Brings| {
            TestKernel { agent_side: vec![Arc::new(brings)], ..Default::default() }
                .try_build()
                .map(drop)
        };

        built(Brings(|c| brought(c, |kind| kind.uses::<OwnService>().uses::<PromptCatalogue>())))
            .expect("its own service and the texts");
        built(Brings(|c| brought(c, |kind| kind.provides::<dyn LanguageModelClient>())))
            .expect("a model of its own, the agent's affair (issue 520)");
        built(Brings(|c| brought(c, |kind| kind.provides::<dyn FunctionProvider>())))
            .expect("functions, which reach nothing but their arguments (issue 645)");
        let refusing: [(Brings, &str); 7] = [
            (
                Brings(|c| {
                    brought(c, |kind| {
                        kind.provides::<dyn FunctionProvider>().needs::<dyn LanguageModelClient>()
                    })
                }),
                "The component kind 'brought' of the plugin brings of the agent side provides \
                 FunctionProvider, which the kernel builds in its own name, and needs \
                 LanguageModelClient, which would be built so with it",
            ),
            (
                Brings(|c| brought(c, |kind| kind.provides::<dyn Moderator>())),
                "The component kind 'brought' of the plugin brings of the agent side provides \
                 Moderator, which the kernel builds in its own name",
            ),
            (
                Brings(|c| brought(c, |kind| kind.provides::<dyn ResponderPolicy>())),
                "provides ResponderPolicy",
            ),
            (
                Brings(|c| brought(c, |kind| kind.provides::<dyn CommandProvider>())),
                "provides CommandProvider",
            ),
            (
                Brings(|c| brought(c, |kind| kind.uses::<dyn AccessPolicy>())),
                "The component kind 'brought' of the plugin brings of the agent side uses \
                 AccessPolicy, a service of the kernel",
            ),
            (
                Brings(|c| {
                    let kind = ComponentKind::new("brought").uses::<SecretManager>();
                    c.register_async(kind, |_, _| async { Ok(ComponentFacets::empty()) })
                }),
                "uses SecretManager",
            ),
            (
                Brings(|c| c.single::<dyn CommandProvider>(None)),
                "the plugin brings of the agent side declares CommandProvider a single",
            ),
        ];
        for (brings, what) in refusing {
            let refused = built(brings).expect_err(what);
            let message = format!("{refused:#}");
            assert!(message.contains(what), "{message}");
        }
        TestKernel {
            components: Box::new(|registry| {
                let kind = ComponentKind::new("brought").uses::<dyn AccessPolicy>();
                registry.register(kind, |_, _| Ok(ComponentFacets::empty()))?;
                Ok(())
            }),
            ..Default::default()
        }
        .try_build()
        .expect("the kernel's own kinds may");
    }

    /// A plugin of the agent side offers no service in place of one of the kernel's.
    #[test]
    fn the_kernel_is_not_built_where_the_agent_side_offers_a_service_of_the_kernel_s() {
        /// Offers an access policy of its own, in place of the kernel's.
        struct Replaces;
        impl caelumora_microkernel::Plugin for Replaces {
            fn name(&self) -> &'static str {
                "replaces"
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let policy: Arc<dyn AccessPolicy> = Arc::new(AllowAllPolicy::new());
                let offered = Arc::new(Services::empty().with(policy));
                builder.service(ServiceDecl::given("replaces").offers(offered, Reach::AGENT_SIDE))
            }
        }
        let refused = TestKernel { agent_side: vec![Arc::new(Replaces)], ..Default::default() }
            .try_build()
            .map(drop)
            .expect_err("the kernel's policy stays");
        assert!(
            format!("{refused:#}").contains(
                "The service AccessPolicy is registered by the kernel and again by the plugin \
                 replaces of the agent side"
            ),
            "{refused:#}"
        );
    }

    /// A component kind registered under a name that is taken, and a single declared again, keep
    /// the kernel from being built, naming who made both: a plugin of the platform and one of the
    /// agent side, the kernel and a test alike.
    #[test]
    fn the_kernel_is_not_built_where_a_kind_or_a_single_is_registered_twice() {
        trait Twice: Send + Sync {}
        /// What a plugin of the microkernel registers of component kinds.
        type Registers = fn(&mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice>;
        /// Brings the kinds `Registers` registers, of the service of its name, reaching as far as
        /// its side.
        #[derive(Clone, Copy)]
        struct Brings(&'static str, Reach, Registers);
        impl ComponentFactories for Brings {
            fn register(
                &self,
                kinds: &mut ComponentRegistration<'_>,
            ) -> Result<(), RegisteredTwice> {
                (self.2)(kinds)
            }
        }
        impl caelumora_microkernel::Plugin for Brings {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let kinds: Arc<dyn ComponentFactories> = Arc::new(*self);
                builder.service(ServiceDecl::given(self.0).offers(kinds, self.1))
            }
        }
        // Registers the kind `twice` and declares `Twice` a single.
        let registers = Brings("registers", Reach::SERVICES, |kinds| {
            kinds.register(ComponentKind::new("twice"), |_, _| Ok(ComponentFacets::empty()))?;
            kinds.single::<dyn Twice>(None)
        });
        let built = |again: Registers| {
            TestKernel {
                platform: vec![Arc::new(registers) as _],
                agent_side: vec![Arc::new(Brings("again", Reach::AGENT_SIDE, again))],
                ..Default::default()
            }
            .try_build()
            .map(drop)
        };
        built(|_| Ok(())).expect("everything once");
        let refusing: [(Registers, &str); 2] = [
            (
                |c| c.register(ComponentKind::new("twice"), |_, _| unreachable!()),
                "The component kind 'twice' is registered by the plugin registers and again by \
                 the plugin again of the agent side",
            ),
            (
                |c| c.single::<dyn Twice>(None),
                "The single Twice is registered by the plugin registers and again by the plugin \
                 again of the agent side",
            ),
        ];
        for (again, what) in refusing {
            let refused = built(again).expect_err(what);
            assert_eq!(format!("{refused:#}"), what, "{refused:#}");
        }
        let refused = TestKernel {
            components: Box::new(|registry| {
                registry.register(ComponentKind::new(HELP_KIND), |_, _| unreachable!())
            }),
            ..Default::default()
        }
        .try_build()
        .map(drop)
        .expect_err("named as the kernel's");
        assert_eq!(
            refused.to_string(),
            "The component kind 'help' is registered by the kernel and again by the test",
            "{refused:#}"
        );
    }

    /// A service of a type offered already, and a kind of agent registered already, are refused,
    /// naming the plugin of the platform or of the agent side that offered or registered it again;
    /// a kind of agent a plugin of the platform brings is refused, naming its service.
    #[test]
    fn a_service_or_a_kind_of_agent_registered_again_is_refused() {
        /// A service of a plugin.
        #[derive(Debug)]
        struct Offered;
        /// Offers `Offered`, as the plugin of its name.
        struct Offers(&'static str);
        impl caelumora_microkernel::Plugin for Offers {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let offered = Arc::new(Services::empty().with(Arc::new(Offered)));
                builder.service(ServiceDecl::given(self.0).offers(offered, Reach::SERVICES))
            }
        }
        let platform = vec![Arc::new(Offers("first")) as _, Arc::new(Offers("second")) as _];
        let refused = TestKernel { platform, ..Default::default() }
            .try_build()
            .map(drop)
            .expect_err("offered twice");
        assert_eq!(
            format!("{refused:#}"),
            "The service Offered is registered by the plugin first and again by the plugin second",
            "{refused:#}"
        );

        /// Brings the kind of agent `Internal`, as the plugin of the agent side of its name.
        struct Kind(&'static str);
        impl caelumora_microkernel::Plugin for Kind {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let factory = agent_factory(|_, _| async { anyhow::bail!("never built") });
                let kind = PersonalityKind::Internal;
                builder.service(agent_kind(self.0, kind, Threads::Several, factory))
            }
        }
        let agent_side = vec![Arc::new(Kind("first")) as _, Arc::new(Kind("second")) as _];
        let refused = TestKernel { agent_side, ..Default::default() }
            .try_build()
            .map(drop)
            .expect_err("registered twice");
        assert_eq!(
            format!("{refused:#}"),
            "The kind of agent Internal is registered by the plugin first of the agent side and \
             again by the plugin second of the agent side",
            "{refused:#}"
        );
        let platform = vec![Arc::new(Kind("platform")) as _];
        let refused = TestKernel { platform, ..Default::default() }
            .try_build()
            .map(drop)
            .expect_err("kinds of agent are the agent side's");
        assert_eq!(
            format!("{refused:#}"),
            "the service kernel does not admit the service platform, trusted as Platform, to \
             provide caelumora_api::actor::AgentKind",
            "{refused:#}"
        );
    }

    /// What the platform alone brings is refused of the agent side at each extension point that
    /// collects it, naming the service of the plugin and the collector.
    #[test]
    fn the_agent_side_provides_nothing_the_platform_alone_brings() {
        type Declares = fn(ServiceDecl) -> ServiceDecl;
        /// A plugin of the agent side whose one service declares what `Declares` adds.
        struct Intruder(Declares);
        impl caelumora_microkernel::Plugin for Intruder {
            fn name(&self) -> &'static str {
                "intruder"
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                builder.service((self.0)(ServiceDecl::new("intruder", |_| panic!("made"))))
            }
        }
        let points: [(&str, &str, Declares); 6] = [
            ("WorkExtensions", "kernel", |s| s.provides::<WorkExtensions>(Reach::AGENT_SIDE)),
            ("HeldKind", "kernel", |s| s.provides::<dyn HeldKind>(Reach::AGENT_SIDE)),
            ("SeedSection", "kernel", |s| s.provides::<dyn SeedSection>(Reach::AGENT_SIDE)),
            ("Dependent<caelumora_domain::channel::Channel>", "kernel", |s| {
                s.provides::<dyn Dependent<Channel>>(Reach::AGENT_SIDE)
            }),
            ("Dependent<caelumora_domain::agent::Agent>", "agents", |s| {
                s.provides::<dyn Dependent<Agent>>(Reach::AGENT_SIDE)
            }),
            ("BackendFactories<dyn caelumora_store::PersistenceBackend>", "stores", |s| {
                s.provides::<dyn BackendFactories<dyn PersistenceBackend>>(Reach::AGENT_SIDE)
            }),
        ];
        for (interface, collector, declares) in points {
            let agent_side = vec![Arc::new(Intruder(declares)) as _];
            let refused = TestKernel { agent_side, ..Default::default() }
                .try_build()
                .map(drop)
                .expect_err("the platform's alone");
            let message = format!("{refused:#}");
            let admits = format!("the service {collector} does not admit the service intruder");
            assert!(
                message.contains(&admits)
                    && message.contains("trusted as AgentSide, to provide ")
                    && message.ends_with(interface),
                "{interface}: {message}"
            );
        }
    }

    /// An extension bound again and a section of the seed brought again are refused, naming who
    /// made both.
    #[test]
    fn an_extension_or_a_section_registered_again_is_refused() {
        /// Seeds nothing.
        #[derive(Debug)]
        struct Nothing;
        #[async_trait::async_trait]
        impl SeedSection for Nothing {
            fn name(&self) -> &str {
                "notes"
            }
            async fn seed(&self, _: Value) -> Result<()> {
                Ok(())
            }
        }
        /// Binds the kernel's reader of the workspace again.
        struct Binds;
        impl caelumora_microkernel::Plugin for Binds {
            fn name(&self) -> &'static str {
                "binds"
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let bound =
                    WorkExtensions::new().reader::<dyn WorkspaceReader, _, _>(|_| async { None });
                builder
                    .service(ServiceDecl::given("binds").offers(Arc::new(bound), Reach::SERVICES))
            }
        }
        /// Brings the section `notes` of the seed.
        struct Seeds(&'static str);
        impl caelumora_microkernel::Plugin for Seeds {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let section: Arc<dyn SeedSection> = Arc::new(Nothing);
                builder.service(ServiceDecl::given(self.0).offers(section, Reach::SERVICES))
            }
        }
        let refused = |kernel: TestKernel| {
            let refused = kernel.try_build().map(drop).expect_err("registered twice");
            format!("{refused:#}")
        };
        assert_eq!(
            refused(TestKernel {
                platform: vec![Arc::new(Binds)],
                ..Default::default()
            }),
            "The extension WorkspaceReader is registered by the kernel and again by the plugin binds"
        );
        let platform = vec![Arc::new(Seeds("first")) as _, Arc::new(Seeds("second")) as _];
        assert_eq!(
            refused(TestKernel { platform, ..Default::default() }),
            "The section 'notes' of the seed is registered by the plugin first and again by the \
             plugin second"
        );
    }

    /// Issue 516: a component kind that needs an extension no plugin binds keeps the kernel from
    /// being built - bound as the other face, it is not bound for it -, whether or not the binding
    /// offers it anywhere.
    #[test]
    fn the_kernel_is_not_built_where_a_kind_needs_an_extension_no_plugin_binds() {
        trait Ledger: Send + Sync {}
        /// Binds a `Ledger` that is offered nowhere, as the face it holds, if any.
        #[derive(Clone, Copy)]
        struct BindsLedger(Option<Face>);
        impl caelumora_microkernel::Plugin for BindsLedger {
            fn name(&self) -> &'static str {
                "ledger"
            }
            fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
                let none = WorkExtensions::new();
                let bound = match self.0 {
                    Some(Face::Reader) => none.reader::<dyn Ledger, _, _>(|_| async { None }),
                    Some(Face::Writer) => none.writer::<dyn Ledger, _, _>(|_| async { None }),
                    None => none,
                };
                builder
                    .service(ServiceDecl::given("ledger").offers(Arc::new(bound), Reach::SERVICES))
            }
        }
        let built = |binds: BindsLedger| {
            TestKernel {
                components: Box::new(|registry| {
                    registry.register(
                        ComponentKind::new("ledger_reader").reads::<dyn Ledger>(),
                        |_, _| Ok(ComponentFacets::empty()),
                    )?;
                    Ok(())
                }),
                platform: vec![Arc::new(binds)],
                ..Default::default()
            }
            .try_build()
            .map(|_| ())
        };

        let refused = built(BindsLedger(None)).expect_err("bound by none");
        let message = format!("{refused:#}");
        assert!(
            message.contains("'ledger_reader'") && message.contains("reader Ledger"),
            "{message}"
        );
        assert!(built(BindsLedger(Some(Face::Writer))).is_err(), "a writer is no reader");
        built(BindsLedger(Some(Face::Reader))).expect("bound, though offered nowhere");
    }

    /// Issue 57: the variants of the texts the configuration names are read as the kernel is built,
    /// after every plugin added its texts, and one that does not fit keeps it from being built.
    #[tokio::test]
    async fn the_variants_of_the_texts_are_read_when_the_kernel_is_built() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("default")).unwrap();
        fs::write(
            dir.path().join("default").join("kernel.yaml"),
            "given_up_cause:\n  failed: it broke\n",
        )
        .unwrap();
        fs::create_dir(dir.path().join("gemma4")).unwrap();
        fs::write(
            dir.path().join("gemma4").join("kernel.yaml"),
            "given_up_cause:\n  left: you went\n",
        )
        .unwrap();
        let yaml = |variants: &str| format!("prompts:\n{variants}");
        let config = yaml(&format!(
            "  gemma4: \"{0}/gemma4\"\n  default: \"{0}/default\"\n",
            dir.path().display()
        ));
        let config = AppConfig::from_yaml(&config).unwrap();
        let kernel = kernel_of(config.clone(), Vec::new()).await.unwrap();
        let prompts = kernel.prompts();
        assert_eq!(
            prompts.render("kernel.given_up_cause.failed", ()).unwrap(),
            "it broke",
            "the default overridden"
        );
        assert_eq!(
            prompts
                .render_in(
                    Some(PromptVariant::new("gemma4").unwrap()),
                    "kernel.given_up_cause.left",
                    ()
                )
                .unwrap(),
            "you went"
        );
        assert_eq!(
            prompts
                .render_in(
                    Some(PromptVariant::new("gemma4").unwrap()),
                    "kernel.given_up_cause.failed",
                    ()
                )
                .unwrap(),
            "it broke",
            "a variant falls back to the overridden default"
        );

        fs::write(dir.path().join("gemma4").join("kernel.yaml"), "given_up_cause:\n  gone: away\n")
            .unwrap();
        let refused = kernel_of(config, Vec::new()).await.map(|_| ()).expect_err("no such text");
        assert!(format!("{refused:#}").contains("'kernel.given_up_cause.gone'"), "{refused:#}");
    }

    /// A held controller of the kernel's agent is handed out to nobody as soon as the agent is
    /// deleted, and knows it is deleted: the controllers follow a deletion before it is announced.
    #[tokio::test]
    async fn a_deleted_agents_controller_is_handed_out_to_nobody_at_once() {
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::store::StoreError;
        use caelumora_domain::user::UserId;
        use caelumora_entity::controller::SharedController;
        use caelumora_security::SecurityContext;
        use caelumora_store::testing::stored_agent;
        let kernel = TestKernel::default().build();
        let manager = kernel.agent_manager();
        let owner = ActorId::User(UserId::new());
        let personality = make_personality("plain");
        let agent = stored_agent(kernel.entity_stores(), "helper", personality, owner).await;
        let system = SecurityContext::system();
        let held = manager.controller(&system, agent.id).await.unwrap();

        assert!(manager.delete(&system, agent.id).await.unwrap(), "deleted");
        let refused = manager.controller(&system, agent.id).await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })), "though it is held");
        assert!(held.is_deleted(), "it knows");
    }
}
