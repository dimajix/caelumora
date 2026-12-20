//! `KernelBuilder`: what makes the `Kernel` of a process - its own services and managers first,
//! then what each plugin registers (issue 323), then what goes with both: the `AgentManager` with
//! the plugins' dependents of agents, and the members of a scope.

use super::directories::WorkDirectories;
use super::extension::Extensions;
use super::Kernel;
use crate::agent::AgentManager;
use crate::backend::{Backends, NamedBackends};
use crate::component::{ComponentBuilder, ComponentRegistry};
use crate::content::ContentStorage;
use crate::dependent::{KeepsBehind, SessionChannels, States};
use crate::event::EventBus;
use crate::group::{GroupManager, ParticipantGroups};
use crate::library::ForLibrary;
use crate::plugin::Plugin;
use crate::procedure::ProcedureExecutor;
use crate::project::{OwnProject, ProjectManager};
use crate::registration::{Origin, Registrations};
use crate::scoped::scope_holders;
use crate::seed::SeedSection;
use crate::session::actor::{AgentKinds, OutboxManager};
use crate::session::attachment::AttachmentManager;
use crate::session::channel::{
    ActorDirectory, ChannelLoop, ChannelStates, Participation, UserChannelStates,
};
use crate::session::command::{CommandExecutor, SessionOperations};
use crate::session::view::SessionView;
use crate::session::{SessionManager, SessionRegister};
use crate::user::{UserBackend, UserManager};
use crate::workspace::reaper::ProcessReaper;
use crate::workspace::storage::WorkspaceStorage;
use crate::workspace::{UsableWorkspace, WorkspaceManager, WorkspaceUse};
use anyhow::{bail, Context, Result};
use caelumora_api::actor::{AgentFactory, Threads};
use caelumora_api::component::Face;
use caelumora_api::component::{ComponentResult, Services};
use caelumora_api::directories::StoreDirectoriesReader;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::library::Library;
use caelumora_api::session_operations::{SessionOperationsReader, SessionOperationsWriter};
use caelumora_api::staging::Committing;
use caelumora_api::workspace::{WorkspaceReader, WorkspaceWriter};
use caelumora_domain::agent::{Agent, PersonalityKind};
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::channel::Channel;
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::config::{AppConfig, BackendConfig};
use caelumora_domain::project::Project;
use caelumora_domain::prompt_catalogue::{
    PromptCatalogue, DEFAULT_VARIANT, KERNEL, KERNEL_PROMPTS,
};
use caelumora_domain::scope::{Scoped, ScopedField};
use caelumora_domain::session::Session;
use caelumora_domain::store::{NoEntity, StoreResult, Stored};
use caelumora_domain::turn::StagedChange;
use caelumora_domain::type_map::{ErasedArc, TypeKey};
use caelumora_domain::workspace::Workspace;
use caelumora_entity::dependent::Dependent;
use caelumora_entity::document::NamedGroups;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_entity::scoped::{HeldKind, ScopeHolders, ScopedEntities};
use caelumora_security::confidentiality::ConfidentialityPolicy;
use caelumora_security::secret::SecretManager;
use caelumora_security::{AccessPolicy, Policies};
use caelumora_store::directories::StoreDirectories;
use caelumora_store::memberships::StoreMemberships;
use caelumora_store::sessions::SessionLocks;
use caelumora_store::{EntityStore, EntityStores, Persistence, PersistenceBackend};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::any::TypeId;
use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::mem;
use std::path::PathBuf;
use std::sync::{Arc, Weak};

/// What builds the `Kernel` (issue 323): the kernel's services and managers, made first - their
/// backends by `Backends`, the kernel's and the plugins' (issue 324) -, what the plugins register
/// with it (`Plugin::register`) - their component kinds, the stores of their kinds, the services
/// they provide, the members of a scope, their dependents of agents, their sections of the
/// configuration and of the seed -, and what the libraries register through a `LibraryBuilder`
/// (`Library::register`, issue 516). `build` makes the kernel of it, with what goes with what the
/// plugins registered: the `AgentManager` and the members of a scope, the kernel's before the
/// plugins'.
pub struct KernelBuilder {
    persistence: Persistence,
    /// What holds the sessions against the other processes that share the stores, made beside the
    /// entity store of the configuration where its type has it (issue 657).
    session_locks: Option<Arc<dyn SessionLocks>>,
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
    /// The storages of content (issue 282), which their owners - a
    /// plugin's manager - are made with.
    content_storages: Arc<NamedBackends<dyn ContentStorage>>,
    /// The backends the kernel and the plugins registered, which make what a plugin's service is
    /// served by (`make_named`, issue 520), with the services they may ask for.
    backends: Backends,
    backend_services: Services,
    attachments: Arc<AttachmentManager>,
    groups: Arc<GroupManager>,
    /// The dependent part by which the groups of participants follow sessions, channels and
    /// projects, given to the lifecycles and the documents of those kinds alike.
    participant_groups: Arc<ParticipantGroups>,
    /// The plugins' dependents of agents and channels.
    ///
    /// The lifecycles of those kinds are made with the kernel, once the plugins registered, and
    /// purge them with each entity.
    plugin_dependents: Vec<ErasedArc>,
    /// The lifecycle of workspaces, made with the builder, which the `WorkspaceManager` holds and
    /// which goes with the holders of the scopes workspaces lie in (`held_kinds`).
    workspace_lifecycle: Arc<Lifecycle<Workspace>>,
    /// The lifecycles of the plugins' kinds that lie in scopes (`scoped_lifecycle`), gone through
    /// with their holders after the kernel's.
    scoped_lifecycles: Vec<Arc<dyn HeldKind>>,
    /// The holders of scopes, which guard the lifecycles of the kinds with a scope (issue 458).
    scope_holders: Arc<ScopeHolders>,
    /// The services offered to the component kinds that use them, to the views and to the routes.
    services: Registrations<TypeKey, ErasedArc>,
    /// What the plugins and the kernel bind to an agent's work (issue 516).
    extensions: Extensions,
    /// The texts given to models, to which the plugins and the libraries add theirs (issue 57); a
    /// service once the kernel is built.
    prompts: PromptCatalogue,
    /// The variants of the texts the configuration names, read once every plugin and library added
    /// its texts.
    prompt_variants: BTreeMap<String, PathBuf>,
    /// The sections of the plugins in the configuration (`plugins`, issue 323).
    plugin_sections: Sections,
    /// The sections of the libraries in the configuration (`libraries`, issue 516).
    library_sections: Sections,
    seed_sections: Registrations<String, Arc<dyn SeedSection>>,
    /// Who registers now (`registering_as`).
    origin: Origin,
}

/// The sections of the configuration of one kind of what joins the kernel - the plugins' or the
/// libraries' (issues 323, 516): each claimed by one of them, and read as it claims it.
struct Sections {
    /// The key of the configuration they lie under.
    key: &'static str,
    /// What claims them, as messages name it.
    claimant: &'static str,
    /// Those not claimed yet.
    unclaimed: BTreeMap<String, Value>,
    /// Those claimed, by their keys (`plugins.models`).
    claimed: Registrations<String, ()>,
}

impl Sections {
    fn new(key: &'static str, claimant: &'static str, sections: &BTreeMap<String, Value>) -> Self {
        let claimed = Registrations::new(|key| format!("The section '{key}' of the configuration"));
        Self { key, claimant, unclaimed: sections.clone(), claimed }
    }

    /// Claims the section `name` as `origin`'s and reads it as `C`; left out, it is
    /// `C::default()`.
    ///
    /// # Errors
    /// `RegisteredTwice` if it was claimed before; if it is not a `C`.
    fn claim<C: DeserializeOwned + Default>(&mut self, name: &str, origin: Origin) -> Result<C> {
        let key = self.key;
        match self.claim_value(name, origin)? {
            Some(section) => serde_json::from_value(section).with_context(|| {
                format!("Cannot read the section '{key}.{name}' of the configuration")
            }),
            None => Ok(C::default()),
        }
    }

    /// Claims the section `name` as `origin`'s, as it stands; `None` if it is left out.
    ///
    /// # Errors
    /// `RegisteredTwice` if it was claimed before.
    fn claim_value(
        &mut self,
        name: &str,
        origin: Origin,
    ) -> Result<Option<Value>, RegisteredTwice> {
        self.claimed.insert(format!("{}.{name}", self.key), (), origin)?;
        Ok(self.unclaimed.remove(name))
    }

    /// Whether every section was claimed.
    ///
    /// # Errors
    /// Naming a section none claimed.
    fn all_claimed(&self) -> Result<()> {
        if let Some(name) = self.unclaimed.keys().next() {
            bail!(
                "The configuration has a section '{}.{name}' that no {} claims",
                self.key,
                self.claimant
            );
        }
        Ok(())
    }
}

impl fmt::Debug for KernelBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelBuilder")
            .field("services", &self.services.iter().map(|(s, _, _)| s.name()).collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

impl KernelBuilder {
    /// The builder of the kernel everything in a process shares, with the kernel's services and
    /// managers made. `policies` are those the whole process was configured with: the access policy
    /// decides tool calls and what may be done to a channel, the confidentiality policy what may
    /// flow where (issue 304). `persistence` keeps the entities of every kind, the kernel's and the
    /// plugins', and the states; the builder opens its stores by `policies`, so that they check by
    /// nothing else (issue 449). Of `config`, the kernel takes what it runs by itself, so that a
    /// binary cannot drop a configured part for a default: the global user commands (`commands`),
    /// the components that replace built-in defaults of facets of which an agent has one
    /// (`component_defaults`, issue 99), what the system restricts of tool calls (`approvals`,
    /// issue 13), the storages workspaces are made in (`workspaces`, issue 253), the storages of
    /// content (`content`, issue 282), what a message may carry (`attachments`, issue 282), the
    /// user backends (`users`) and the sections of the plugins and the libraries. The component
    /// kinds agents and sessions are built from are the built-in ones
    /// (`ComponentRegistry::built_in`); a plugin adds its own, and a test stand-ins, such as a
    /// model of its own (issue 130), through `components`. Their configurations are built with the
    /// bundles in the builder's stores (`ComponentBuilder`). `backends` makes the
    /// storages and the user backends `config` names (issue 324), what holds the sessions and tells
    /// the directories beside the entity store it names, where its type has them (`make_beside`,
    /// issue 657), and what the services of the plugins are served by (`make_named`):
    /// `Backends::with_plugins` of the plugins registered afterwards.
    ///
    /// # Errors
    /// If a store of the kernel's kinds cannot be opened, or a storage of workspaces or of content,
    /// a user backend, or what holds the sessions or tells the directories cannot be made.
    #[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
    pub fn new(
        persistence: Persistence,
        secret_manager: Arc<SecretManager>,
        policies: Policies,
        config: &AppConfig,
        backends: Backends,
    ) -> Result<Self> {
        let access_policy = Arc::clone(policies.access_policy());
        let confidentiality = Arc::clone(policies.confidentiality());
        let entity_stores = EntityStores::open(&persistence, &policies)?;
        let scope_holders = scope_holders(&entity_stores);
        let event_bus = Arc::new(EventBus::new(&policies));
        // What a backend may ask for: the policies, the secrets and, for a user backend, the
        // records of the users.
        let backend_services = Services::empty()
            .with(Arc::clone(&access_policy))
            .with(Arc::clone(&confidentiality))
            .with(Arc::clone(&secret_manager))
            .with(Arc::clone(&entity_stores.users));
        // What goes with the entity store, of its configuration, where its type has it (issue 657).
        let entity_store = &config.persistence.entity_store;
        let session_locks = backends.make_beside::<dyn SessionLocks>(
            "session locks",
            "entity_store",
            entity_store,
            &backend_services,
        )?;
        let directories = backends.make_beside::<dyn StoreDirectories>(
            "store directories",
            "entity_store",
            entity_store,
            &backend_services,
        )?;
        let storages = Arc::new(backends.make_named::<dyn WorkspaceStorage>(
            "storage of workspaces",
            &config.workspaces.storage,
            &backend_services,
        )?);
        // Users are recorded and their changes announced on the event bus. They are made before the
        // controllers, which ask of them whether a member named exists.
        let user_backends = backends.make_chain::<dyn UserBackend>(
            "user backend",
            &config.users.backends,
            &backend_services,
        )?;
        let user_manager = Arc::new(UserManager::new(
            user_backends,
            Arc::clone(&entity_stores.users),
            Arc::clone(&entity_stores.user_profiles),
            Arc::clone(&event_bus),
            &policies,
        ));
        // The one lifecycle of groups, the teams' and by which the groups of participants follow
        // what they belong to.
        let group_lifecycle = Arc::new(Lifecycle::new(
            &entity_stores.groups,
            Arc::<EventBus>::clone(&event_bus),
            Arc::clone(&access_policy),
        ));
        let participant_groups = Arc::new(ParticipantGroups::new(&group_lifecycle));
        let groups = Arc::new(GroupManager::new(
            group_lifecycle,
            Arc::<UserManager>::clone(&user_manager),
            Arc::<EventBus>::clone(&event_bus),
            &policies,
        ));
        let places: Arc<dyn Dependent<Workspace>> =
            Arc::<NamedBackends<dyn WorkspaceStorage>>::clone(&storages);
        let workspace_lifecycle = Arc::new(
            Lifecycle::new(
                &entity_stores.workspaces,
                Arc::<EventBus>::clone(&event_bus),
                Arc::clone(&access_policy),
            )
            .with_dependents(vec![places])
            .guarded(&scope_holders),
        );
        let workspaces = Arc::new(WorkspaceManager::new(
            Arc::clone(&workspace_lifecycle),
            Arc::clone(&storages),
            Arc::<GroupManager>::clone(&groups),
            Arc::clone(&event_bus),
            &policies,
        ));
        let content_storages = Arc::new(backends.make_named::<dyn ContentStorage>(
            "storage of content",
            &config.content.storage,
            &backend_services,
        )?);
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
            services.insert(service.key(), service, Origin::Kernel)?;
        }
        // The kernel's texts, before any plugin adds its own.
        let mut prompts = PromptCatalogue::new();
        prompts.add(KERNEL, KERNEL_PROMPTS)?;
        let component_registry = ComponentRegistry::built_in()?;
        let extensions = Self::kernel_extensions(directories)?;
        Ok(Self {
            persistence,
            session_locks,
            entity_stores,
            secret_manager,
            user_manager,
            policies,
            component_registry,
            agent_kinds: AgentKinds::default(),
            component_defaults: config.component_defaults.clone(),
            commands: config.commands.clone(),
            approval_rules: config.approvals.rules.clone().into(),
            event_bus,
            workspaces,
            storages,
            content_storages,
            backends,
            backend_services,
            attachments,
            groups,
            participant_groups,
            plugin_dependents: Vec::new(),
            workspace_lifecycle,
            scoped_lifecycles: Vec::new(),
            scope_holders,
            services,
            extensions,
            prompts,
            prompt_variants: config.prompts.clone(),
            plugin_sections: Sections::new("plugins", "plugin", &config.plugins),
            library_sections: Sections::new("libraries", "library", &config.libraries),
            seed_sections: Registrations::new(|name| format!("The section '{name}' of the seed")),
            origin: Origin::Kernel,
        })
    }

    /// The kernel's own extensions (issue 516): the workspace a work may use in its channel, as a
    /// reader and a writer, the session's operations an agent's work reaches in its channel, as a
    /// reader and a writer (issue 645), and where `directories`, the backend made beside the entity
    /// store where its type has one, keep the work's session and channel on the host (issue 577) -
    /// a reader bound also where there is none, which is offered nowhere then.
    fn kernel_extensions(directories: Option<Arc<dyn StoreDirectories>>) -> Result<Extensions> {
        let mut extensions = Extensions::default();
        let kernel = Origin::Kernel;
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

    /// The builder of the kernel as `config` describes it, with `plugins` registered: the policy,
    /// learning who belongs to a group from the store it guards (issue 23), the policy of what may
    /// flow where (issue 304), the secrets, the stores, the built-in component kinds and the
    /// backends of the kernel and of the plugins (issue 324) - first the plugins' backends, then
    /// what is made of them, then the rest of what the plugins bring. The secrets are made before
    /// the stores, whose backends may need one to connect, and the backends of the stores are
    /// opened last (`Persistence::open`, issue 447), once the plugins have opened the stores of
    /// their kinds.
    ///
    /// # Errors
    /// `RegisteredTwice` if a plugin brings a backend of a type registered for its service already
    /// (`Backends::with_plugins`); if a vault of secrets or a store cannot be made, the vaults
    /// cannot be used together, a store cannot be opened, or as `new` and `plugin`.
    pub async fn from_config(config: &AppConfig, plugins: &[&dyn Plugin]) -> Result<Self> {
        let backends = Backends::with_plugins(plugins)?;
        // The policy is made before the store it guards, and bound to the kernel's once it exists.
        let memberships = Arc::new(StoreMemberships::new());
        let policies = Policies::configured(config, Arc::<StoreMemberships>::clone(&memberships));
        let access_policy = Arc::clone(policies.access_policy());
        let secret_services = Services::empty()
            .with(Arc::clone(&access_policy))
            .with(Arc::clone(policies.confidentiality()));
        let vaults = backends.make_vaults(&config.secrets, &secret_services)?;
        let secret_manager = Arc::new(
            SecretManager::new(vaults, Arc::clone(&access_policy))
                .context("Cannot make the vaults of secrets")?,
        );
        // The stores, over the backends the configuration names (issue 446),
        // which may ask for the secrets (issue 447).
        let store_services = secret_services.with(Arc::clone(&secret_manager));
        let backend = |what: &str, name: &str, backend: &BackendConfig| {
            backends.make_one::<dyn PersistenceBackend>(what, name, backend, &store_services)
        };
        let states = backend("state store", "state_store", &config.persistence.state_store)?;
        let entities = backend("entity store", "entity_store", &config.persistence.entity_store)?;
        let persistence =
            Persistence::new(entities, states).context("Cannot make the state store")?;
        let mut builder =
            Self::new(persistence.clone(), secret_manager, policies, config, backends)?;
        memberships.bind(&builder.entity_stores().groups);
        for plugin in plugins {
            builder.plugin(*plugin)?;
        }
        persistence.open().await.context("Cannot open the stores")?;
        Ok(builder)
    }

    /// Registers what `plugin` brings, as the plugin's.
    ///
    /// # Errors
    /// Whatever its registration fails with, naming the plugin.
    pub fn plugin(&mut self, plugin: &dyn Plugin) -> Result<()> {
        self.registering_as(Origin::Plugin(plugin.name()), |builder| {
            plugin
                .register(builder)
                .with_context(|| format!("Cannot register the plugin {}", plugin.name()))
        })
    }

    /// Registers what `library` brings, with the part of this builder a library may use
    /// (`LibraryBuilder`, issue 516), as the library's.
    ///
    /// # Errors
    /// Whatever its registration fails with, naming the library.
    pub fn library(&mut self, library: &dyn Library) -> Result<()> {
        self.registering_as(Origin::Library(library.name()), |builder| {
            library
                .register(&mut ForLibrary(builder))
                .with_context(|| format!("Cannot register the library {}", library.name()))
        })
    }

    /// What `register` answers, what it registers made `origin`'s (issues 521, 635); what is
    /// registered after it is the kernel's again.
    pub(crate) fn registering_as<R>(
        &mut self,
        origin: Origin,
        register: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.origin = origin;
        self.component_registry.registering(origin);
        let registered = register(self);
        self.origin = Origin::Kernel;
        self.component_registry.registering(Origin::Kernel);
        registered
    }

    /// The store of the entities of `T`, a plugin's kind: over the one
    /// storage of the kind, checked by the builder's policies.
    ///
    /// # Errors
    /// `StoreError::Conflict` if another kind has its name; if it cannot be
    /// opened.
    pub fn entity_store<T: Stored>(&self) -> StoreResult<Arc<dyn EntityStore<T>>> {
        self.persistence.entity_store(&self.policies)
    }

    /// The stores of the kernel's kinds.
    pub fn entity_stores(&self) -> &EntityStores {
        &self.entity_stores
    }

    pub fn event_bus(&self) -> &Arc<EventBus> {
        &self.event_bus
    }

    /// The policies of the process, the pair its stores are checked by.
    pub fn policies(&self) -> &Policies {
        &self.policies
    }

    pub fn access_policy(&self) -> &Arc<dyn AccessPolicy> {
        self.policies.access_policy()
    }

    pub fn confidentiality(&self) -> &Arc<dyn ConfidentialityPolicy> {
        self.policies.confidentiality()
    }

    pub fn secret_manager(&self) -> &Arc<SecretManager> {
        &self.secret_manager
    }

    /// The storages of content the configuration names (issue 282), to
    /// make the owner of what is kept there with.
    pub fn content_storages(&self) -> &Arc<NamedBackends<dyn ContentStorage>> {
        &self.content_storages
    }

    /// The backends of `T` that `configs` - a plugin's section - names, by their names, made by the
    /// factories the kernel and the plugins registered (`Plugin::backends`), as the kernel makes
    /// its own: for a plugin whose service is served by backends other plugins bring - the models
    /// (issue 520). `what` names one of them in messages.
    ///
    /// # Errors
    /// `ComponentError::Backend` naming the first that cannot be made.
    pub fn make_named<T: ?Sized + 'static>(
        &self,
        what: &str,
        configs: &BTreeMap<String, BackendConfig>,
    ) -> ComponentResult<NamedBackends<T>> {
        self.backends.make_named(what, configs, &self.backend_services)
    }

    /// The component kinds, to register a plugin's own with.
    pub fn components(&mut self) -> &mut ComponentRegistry {
        &mut self.component_registry
    }

    /// Registers the agents of personalities of `kind` (issue 370), a library's
    /// (`LibraryBuilder::register_agent_kind`) - the agents'
    /// (`caelumora_agents::library::AgentsLibrary`): kinds of agent are the agent side's.
    ///
    /// # Errors
    /// As `AgentKinds::register`.
    pub(crate) fn register_agent_kind(
        &mut self,
        kind: PersonalityKind,
        facets: &'static [TypeKey],
        threads: Threads,
        factory: AgentFactory,
    ) -> Result<(), RegisteredTwice> {
        self.agent_kinds.register(kind, facets, threads, factory, self.origin)
    }

    /// The texts given to models (issue 57), to add a plugin's with - under its namespace, from the
    /// file it compiles in. Offered to the component kinds that use it once the kernel is built.
    pub fn prompts(&mut self) -> &mut PromptCatalogue {
        &mut self.prompts
    }

    /// Offers `service` - a plugin's manager, say - to the component kinds
    /// that use it, to the views and to the routes (`Services`).
    ///
    /// # Errors
    /// `RegisteredTwice` if a service of its type is offered already - by the kernel, a plugin or
    /// a library: none replaces it (issue 521).
    pub fn provide<T: ?Sized + Send + Sync + 'static>(
        &mut self,
        service: Arc<T>,
    ) -> Result<(), RegisteredTwice> {
        self.offer(ErasedArc::of(service))
    }

    /// Offers `service`, its type forgotten, under the key of its type, as the service of whoever
    /// registers now (`registering_as`): a library's is one the kinds of the libraries may use
    /// (`LibraryBuilder::provide_erased`, issue 516).
    ///
    /// # Errors
    /// As `provide`.
    pub(crate) fn offer(&mut self, service: ErasedArc) -> Result<(), RegisteredTwice> {
        self.services.insert(service.key(), service, self.origin)
    }

    /// Binds the reader `T` to every piece of work of an agent (`WorkRuntime::reader`, issue 516):
    /// what of a plugin's service the work reads by, made by `bind` from the work's session as the
    /// work reads it - `None` where it is not offered -, so that it acts in the work's context.
    ///
    /// # Errors
    /// `RegisteredTwice` if `T` is bound already - by the kernel, or by a plugin registered
    /// before: no plugin replaces what another binds.
    pub fn extend_readers<T, F, Fut>(&mut self, bind: F) -> Result<(), RegisteredTwice>
    where
        T: ?Sized + Send + Sync + 'static,
        F: Fn(SessionView) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Arc<T>>> + Send + 'static,
    {
        self.extensions.insert(Face::Reader, self.origin, bind)
    }

    /// Binds the writer `T` to every piece of work of an agent (`WorkRuntime::writer`): what of a
    /// plugin's service the work acts by, made as `extend_readers` makes a reader.
    ///
    /// # Errors
    /// As `extend_readers`.
    pub fn extend_writers<T, F, Fut>(&mut self, bind: F) -> Result<(), RegisteredTwice>
    where
        T: ?Sized + Send + Sync + 'static,
        F: Fn(SessionView) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<Arc<T>>> + Send + 'static,
    {
        self.extensions.insert(Face::Writer, self.origin, bind)
    }

    /// Lets the writer `T`, bound by `extend_writers`, commit what a turn stages as `C` (issue
    /// 518): handed it when the turn completes (`WorkRuntime::commit_staged`).
    ///
    /// # Errors
    /// If no writer is bound as `T`; `RegisteredTwice` if what is staged as `C` is committed
    /// already.
    pub fn commits<C, T>(&mut self) -> Result<()>
    where
        C: StagedChange,
        T: ?Sized + Committing<C> + 'static,
    {
        self.extensions.commits::<C, T>(self.origin)
    }

    /// The service `T`, if the kernel or a plugin registered before provides it.
    pub fn service<T: ?Sized + Send + Sync + 'static>(&self) -> Option<&Arc<T>> {
        self.services.get(&TypeId::of::<T>()).and_then(ErasedArc::get::<T>)
    }

    /// The lifecycle of the documents in `store`, asked by the kernel's policy and announced on its
    /// bus, purging `dependents` with a document, in their order, as it is purged or discarded.
    ///
    /// It is the lifecycle of the kernel's kinds, and of a plugin's kind that lies in no scope.
    pub fn lifecycle<T: Stored>(
        &self,
        store: &Arc<dyn EntityStore<T>>,
        dependents: Vec<Arc<dyn Dependent<T>>>,
    ) -> Lifecycle<T> {
        let events = Arc::<EventBus>::clone(&self.event_bus);
        Lifecycle::new(store, events, Arc::clone(self.policies.access_policy()))
            .with_dependents(dependents)
    }

    /// The groups an access list of a plugin's kind names, as the kernel's groups tell of them.
    ///
    /// A plugin's `StoredDocument` is made with them, as `lifecycle` makes its lifecycle. It is the
    /// one `GroupManager` of the instance, which the kernel's documents ask too.
    pub fn named_groups(&self) -> Arc<dyn NamedGroups> {
        Arc::<GroupManager>::clone(&self.groups)
    }

    /// The lifecycle of the documents of a kind that lies in scopes, made as `lifecycle` makes it
    /// and guarded by the holders of scopes (issue 458), which goes with them: deleted, restored
    /// and purged with the session, channel or project whose scope a document lies in, after the
    /// kernel's kinds (issue 178).
    pub fn scoped_lifecycle<T>(
        &mut self,
        store: &Arc<dyn EntityStore<T>>,
        dependents: Vec<Arc<dyn Dependent<T>>>,
    ) -> Arc<Lifecycle<T>>
    where
        T: Stored<Parent = NoEntity, Field: ScopedField> + Scoped,
    {
        let lifecycle = Arc::new(self.lifecycle(store, dependents).guarded(&self.scope_holders));
        self.scoped_lifecycles.push(Arc::<Lifecycle<T>>::clone(&lifecycle));
        lifecycle
    }

    /// Makes `dependent` a dependent of the entities of the kernel's kind `T`: purged when one is
    /// purged or discarded, after the kernel's own dependents.
    pub fn dependent<T: KeepsBehind>(&mut self, dependent: Arc<dyn Dependent<T>>) {
        self.plugin_dependents.push(ErasedArc::of(dependent));
    }

    /// The dependents of the entities of kind `T`: the kernel's, `kernels`, then the plugins', in
    /// the order they registered them.
    fn dependents_of<T: KeepsBehind>(
        &self,
        kernels: impl IntoIterator<Item = Arc<dyn Dependent<T>>>,
    ) -> Vec<Arc<dyn Dependent<T>>> {
        let plugins = self.plugin_dependents.iter().filter_map(ErasedArc::get::<dyn Dependent<T>>);
        kernels.into_iter().chain(plugins.cloned()).collect()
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

    /// The lifecycle of projects, with the group of their members as their dependent part.
    fn project_lifecycle(&self) -> Arc<Lifecycle<Project>> {
        let lifecycle = self.lifecycle(&self.entity_stores.projects, Vec::new());
        Arc::new(lifecycle.with_part(Arc::<ParticipantGroups>::clone(&self.participant_groups)))
    }

    /// The manager of the agents `agents` keeps, asking the managers of users and groups.
    fn agent_manager(&self, agents: Arc<Lifecycle<Agent>>) -> AgentManager {
        AgentManager::new(
            agents,
            Arc::clone(&self.entity_stores.personalities),
            Arc::clone(&self.user_manager),
            Arc::<GroupManager>::clone(&self.groups),
            Arc::clone(&self.event_bus),
            &self.policies,
        )
    }

    /// The manager of the projects `projects` keeps, asking the managers of users and groups.
    fn project_manager(&self, projects: Arc<Lifecycle<Project>>) -> ProjectManager {
        ProjectManager::new(
            projects,
            Arc::clone(&self.participant_groups),
            Arc::<UserManager>::clone(&self.user_manager),
            Arc::<GroupManager>::clone(&self.groups),
            Arc::clone(&self.event_bus),
            &self.policies,
        )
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
    /// 4. the plugins' kinds, as they were registered (`scoped_lifecycle`).
    ///
    /// The lifecycles of the kinds of item 1 announce nothing, since nobody announces their
    /// lifecycle elsewhere either, and guard no holder, since only the seed makes them.
    fn held_kinds(&mut self, agents: Arc<Lifecycle<Agent>>) -> Vec<Arc<dyn HeldKind>> {
        let policy = self.policies.access_policy();
        let stores = &self.entity_stores;
        let unannounced: [Arc<dyn HeldKind>; 3] = [
            Arc::new(Lifecycle::new(&stores.personalities, Arc::new(()), Arc::clone(policy))),
            Arc::new(Lifecycle::new(&stores.session_templates, Arc::new(()), Arc::clone(policy))),
            Arc::new(Lifecycle::new(&stores.component_bundles, Arc::new(()), Arc::clone(policy))),
        ];
        let workspaces = Arc::<Lifecycle<Workspace>>::clone(&self.workspace_lifecycle);
        let kernels: [Arc<dyn HeldKind>; 2] = [agents, workspaces];
        let kernels = unannounced.into_iter().chain(kernels);
        kernels.chain(mem::take(&mut self.scoped_lifecycles)).collect()
    }

    /// Claims the section `name` of the plugins in the configuration (`plugins`) and reads it as
    /// `C`; left out, it is `C::default()`.
    ///
    /// # Errors
    /// `RegisteredTwice` if another plugin claimed it; if it is not a `C`.
    pub fn config<C: DeserializeOwned + Default>(&mut self, name: &str) -> Result<C> {
        self.plugin_sections.claim(name, self.origin)
    }

    /// Claims the section `name` of the libraries in the configuration (`libraries`), as it stands,
    /// as `config` claims a plugin's (`LibraryBuilder::section`, issue 516).
    ///
    /// # Errors
    /// `RegisteredTwice` if another library claimed it.
    pub(crate) fn library_section(&mut self, name: &str) -> Result<Option<Value>, RegisteredTwice> {
        self.library_sections.claim_value(name, self.origin)
    }

    /// Claims the section `name` of the seed files: `section` seeds what
    /// it holds.
    ///
    /// # Errors
    /// `RegisteredTwice` if another plugin claimed it.
    pub fn seed_section(
        &mut self,
        name: &str,
        section: Arc<dyn SeedSection>,
    ) -> Result<(), RegisteredTwice> {
        self.seed_sections.insert(name.to_string(), section, self.origin)
    }

    /// Refuses what a library registered that reaches what is the kernel's (issue 516): a kind or a
    /// single of a facet the kernel builds in its own name - for a channel (`ChannelLoop`) or for
    /// the commands of a session (`CommandExecutor`) -, or a kind that uses a service that is
    /// neither a library's nor the texts: a library is trusted for its honesty alone, and its
    /// components reach nothing of the kernel but through the interface they are given. Functions
    /// are no such facet, as long as their kind needs no other component: a function reaches
    /// nothing but the arguments of its calls, so a library's is among the commands as among an
    /// agent's tools (`CommandExecutor::LIBRARY_FACETS`, issue 645).
    ///
    /// # Errors
    /// As `ComponentRegistry::keeps_libraries_to_their_side`.
    fn libraries_keep_to_their_side(&self) -> Result<()> {
        let channel = ChannelLoop::COMPONENT_FACETS.iter();
        let asked: Vec<TypeKey> = channel.chain(CommandExecutor::KERNEL_FACETS).copied().collect();
        let texts = TypeKey::of::<PromptCatalogue>();
        let needless = CommandExecutor::LIBRARY_FACETS;
        self.component_registry.keeps_libraries_to_their_side(&asked, needless, |service| {
            service.id == texts.id
                || self.services.origin_of(service).is_some_and(Origin::is_library)
        })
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

    /// The kernel, with everything registered.
    ///
    /// # Errors
    /// The process does not start then:
    ///
    /// - a section of the configuration is claimed by no plugin or library;
    /// - a `ComponentError` if `component_defaults` cannot replace a default
    ///   (`ComponentRegistry::set_defaults`), or a storage of workspaces has a shell and no Tokio
    ///   runtime runs (`ProcessReaper::new`).
    pub fn build(mut self) -> Result<Arc<Kernel>> {
        self.plugin_sections.all_claimed()?;
        self.library_sections.all_claimed()?;
        self.require_extensions_bound()?;
        self.libraries_keep_to_their_side()?;
        self.component_registry.set_defaults(&self.component_defaults)?;
        let prompts = self.complete_prompts()?;
        let states = Arc::new(States(self.persistence.state_store()));
        let of_agents: [Arc<dyn Dependent<Agent>>; 1] = [Arc::<States>::clone(&states)];
        let agent_lifecycle =
            self.lifecycle(&self.entity_stores.agents, self.dependents_of(of_agents));
        let agent_lifecycle = Arc::new(agent_lifecycle.guarded(&self.scope_holders));
        let agents = Arc::new(self.agent_manager(Arc::clone(&agent_lifecycle)));
        self.provide(Arc::clone(&agents))?;
        let process_reaper = ProcessReaper::new(
            Arc::clone(&self.entity_stores.sessions),
            Arc::clone(&self.entity_stores.channels),
            &self.event_bus,
            Arc::clone(&self.workspaces),
            Arc::clone(&agents),
            Arc::clone(&self.user_manager),
            Arc::clone(&self.storages),
        )?;
        let of_channels: [Arc<dyn Dependent<Channel>>; 2] =
            [states, Arc::<AttachmentManager>::clone(&self.attachments)];
        let channel_lifecycle = self.channel_lifecycle(self.dependents_of(of_channels));
        let project_lifecycle = self.project_lifecycle();
        let own_projects = Arc::new(OwnProject::new(&project_lifecycle));
        let session_lifecycle = self.session_lifecycle(&channel_lifecycle, &own_projects);
        let scoped = Arc::new(ScopedEntities::new(self.held_kinds(agent_lifecycle)));
        let participation = Arc::new(Participation::new(&self.policies));
        let actor_directory = ActorDirectory::new(&self.user_manager, &agents);
        let user_channel_states = Arc::new(self.user_channel_states());
        let projects = Arc::new(self.project_manager(project_lifecycle));
        let component_builder = Arc::new(ComponentBuilder::new(
            Arc::new(self.component_registry),
            Arc::clone(&self.entity_stores.component_bundles),
            Arc::clone(&self.secret_manager),
        ));
        let mut services = Services::empty();
        for (_, service) in self.services {
            services.insert_erased(service);
        }
        Ok(Arc::new_cyclic(|kernel| {
            let register = Arc::new(SessionRegister::new(
                Weak::clone(kernel),
                self.session_locks,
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
                Arc::clone(&self.event_bus),
                &self.policies,
            ));
            Kernel {
                policies: self.policies,
                state_store: self.persistence.state_store(),
                history_store: self.persistence.history_store(),
                transcript_store: self.persistence.transcript_store(),
                entity_stores: self.entity_stores,
                secret_manager: self.secret_manager,
                user_manager: self.user_manager,
                component_builder,
                agent_kinds: Arc::new(self.agent_kinds),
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
                projects,
                agents,
                outboxes: Arc::new(OutboxManager::new()),
                scoped,
                services,
                extensions: self.extensions,
                prompts,
                seed_sections: self.seed_sections.into_iter().collect(),
                procedures: Arc::new(ProcedureExecutor::new(Weak::clone(kernel))),
                register,
                sessions,
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::command::CommandProvider;
    use crate::session::moderator::{Moderator, ResponderPolicy};
    use crate::testing::{Script, ScriptedAgents, TestKernel};
    use crate::user::Credential;
    use caelumora_api::component::{ComponentFacets, ComponentKind, LibraryComponents};
    use caelumora_api::function::FunctionProvider;
    use caelumora_api::library::LibraryBuilder;
    use caelumora_api::model::LanguageModelClient;
    use caelumora_domain::channel::ThreadId;
    use caelumora_domain::command::HELP_KIND;
    use caelumora_domain::prompt_catalogue::PromptVariant;
    use caelumora_domain::turn::TurnState;
    use caelumora_security::AllowAllPolicy;
    use std::fs;
    use tokio::runtime::Runtime;

    #[tokio::test]
    async fn the_backends_the_configuration_names_are_made_when_the_kernel_is_built() {
        let dir = tempfile::tempdir().unwrap();
        let yaml = format!("secrets:\n  vaults: {{}}\nworkspaces:\n  storage:\n    main:\n      type: local\n      root: \"{0}\"\ncontent:\n  storage:\n    kept:\n      type: local\n      root: \"{0}\"\nusers:\n  backends:\n    - type: accept_any\n", dir.path().display());
        let builder =
            KernelBuilder::from_config(&AppConfig::from_yaml(&yaml).unwrap(), &[]).await.unwrap();
        assert!(
            builder.content_storages().get("kept").is_some(),
            "for their owners to be made with"
        );
        let kernel = builder.build().unwrap();
        assert_eq!(kernel.workspace_manager().storages().collect::<Vec<_>>(), [("main", false)]);
        let alice = kernel
            .user_manager()
            .authenticate("alice", &Credential::Password("x"))
            .await
            .expect("accepted by accept_any");
        assert_eq!(alice.username, "alice");

        for (yaml, names) in [
            (
                "workspaces:\n  storage:\n    main:\n      type: nfs\n",
                ["the storage of workspaces 'main' (nfs)", "known are: directory, local"],
            ),
            ("workspaces:\n  storage:\n    dev:\n      type: local\n      root: x\n      max_run_secs: 0\n", ["'dev'", "max_run_secs"]),
            (
                "content:\n  storage:\n    kept:\n      type: s3\n",
                ["the storage of content 'kept' (s3)", "known are: local"],
            ),
            (
                "content:\n  storage:\n    kept:\n      type: local\n",
                ["the storage of content 'kept' (local)", "root"],
            ),
            (
                "users:\n  backends:\n    - type: accept_any\n      default_roles: [staff]\n",
                ["the user backend 1 (accept_any)", "staff"],
            ),
            (
                "secrets:\n  vaults:\n    team:\n      type: vault\n",
                ["the vault of secrets 'team' (vault)", "known are: env, file"],
            ),
            (
                "secrets:\n  vaults:\n    local:\n      type: env\n      fallback: team\n",
                ["vaults of secrets", "falls back to 'team'"],
            ),
        ] {
            let refused = KernelBuilder::from_config(&AppConfig::from_yaml(yaml).unwrap(), &[])
                .await
                .map(|_| ())
                .expect_err(yaml);
            let message = format!("{refused:#}");
            assert!(names.iter().all(|name| message.contains(name)), "{yaml:?} gave: {message}");
        }
    }

    /// Issue 516: a component kind of a library keeps to the agent side - the kernel is not built
    /// where one, registered either way, provides a facet the kernel builds in its own name, also
    /// one the kernel's kinds need, or uses a service of the kernel but the texts, nor where a
    /// library declares a single of the kernel's or offers a service in place of one -, while the
    /// same kind, registered by the kernel or a plugin, may; and a library's own service is the
    /// libraries' kinds' to use.
    /// The processes of a storage with a shell are ended by a task, which needs a runtime.
    #[test]
    fn the_kernel_is_not_built_outside_a_runtime_where_a_storage_has_a_shell() {
        let dir = tempfile::tempdir().unwrap();
        for (shell, built) in [(false, true), (true, false)] {
            let root = dir.path().display();
            let yaml = format!("workspaces:\n  storage:\n    main:\n      type: local\n      root: \"{root}\"\n      shell: {shell}\n");
            let config = AppConfig::from_yaml(&yaml).unwrap();
            let runtime = Runtime::new().unwrap();
            let builder = runtime.block_on(KernelBuilder::from_config(&config, &[])).unwrap();
            let kernel = builder.build().map(drop);
            assert_eq!(kernel.is_ok(), built, "with a shell: {shell}, got {kernel:?}");
            if let Err(refused) = kernel {
                assert!(refused.to_string().contains("needs a running runtime"), "{refused:#}");
            }
        }
    }

    #[test]
    fn the_kernel_is_not_built_where_a_library_reaches_what_is_the_kernel_s() {
        /// A service a library offers its own kinds.
        #[derive(Debug)]
        struct OwnService;
        /// What a library does as it registers, besides offering its own service.
        struct Brings(fn(&mut LibraryComponents<'_>) -> Result<(), RegisteredTwice>);
        impl Library for Brings {
            fn name(&self) -> &'static str {
                "brings"
            }
            fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
                library.provide(Arc::new(OwnService))?;
                (self.0)(&mut library.components())?;
                Ok(())
            }
        }
        /// Registers the kind "brought", as `declare` declares it.
        fn brought(
            components: &mut LibraryComponents<'_>,
            declare: fn(ComponentKind) -> ComponentKind,
        ) -> Result<(), RegisteredTwice> {
            components.register(declare(ComponentKind::new("brought")), |_, _| {
                Ok(ComponentFacets::empty())
            })
        }
        let built = |brings: &Brings| {
            TestKernel { libraries: vec![brings], ..Default::default() }.try_build().map(drop)
        };

        built(&Brings(|c| brought(c, |kind| kind.uses::<OwnService>().uses::<PromptCatalogue>())))
            .expect("its own service and the texts");
        built(&Brings(|c| brought(c, |kind| kind.provides::<dyn LanguageModelClient>())))
            .expect("a model of its own, the agent's affair (issue 520)");
        built(&Brings(|c| brought(c, |kind| kind.provides::<dyn FunctionProvider>())))
            .expect("functions, which reach nothing but their arguments (issue 645)");
        let refusing: [(Brings, &str); 7] = [
            (
                Brings(|c| {
                    brought(c, |kind| {
                        kind.provides::<dyn FunctionProvider>().needs::<dyn LanguageModelClient>()
                    })
                }),
                "needs LanguageModelClient",
            ),
            (Brings(|c| brought(c, |kind| kind.provides::<dyn Moderator>())), "provides Moderator"),
            (
                Brings(|c| brought(c, |kind| kind.provides::<dyn ResponderPolicy>())),
                "provides ResponderPolicy",
            ),
            (
                Brings(|c| brought(c, |kind| kind.provides::<dyn CommandProvider>())),
                "provides CommandProvider",
            ),
            (Brings(|c| brought(c, |kind| kind.uses::<dyn AccessPolicy>())), "uses AccessPolicy"),
            (
                Brings(|c| {
                    let kind = ComponentKind::new("brought").uses::<SecretManager>();
                    c.register_async(kind, |_, _| async { Ok(ComponentFacets::empty()) })
                }),
                "uses SecretManager",
            ),
            (
                Brings(|c| c.single::<dyn CommandProvider>(None)),
                "the library brings declares CommandProvider a single",
            ),
        ];
        for (brings, what) in refusing {
            let refused = built(&brings).expect_err(what);
            let message = format!("{refused:#}");
            assert!(message.contains(what), "{message}");
        }
        /// Offers an access policy of its own, in place of the kernel's.
        struct Replaces;
        impl Library for Replaces {
            fn name(&self) -> &'static str {
                "replaces"
            }
            fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
                library.provide(Arc::new(AllowAllPolicy::new()) as Arc<dyn AccessPolicy>)
            }
        }
        let refused = TestKernel { libraries: vec![&Replaces], ..Default::default() }
            .try_build()
            .map(drop)
            .expect_err("the kernel's policy stays");
        assert!(
            format!("{refused:#}").contains(
                "The service AccessPolicy is registered by the kernel and again by the library \
                 replaces"
            ),
            "{refused:#}"
        );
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

    /// Issues 521, 635: a component kind registered under a name that is taken, and a single
    /// declared again, keep the kernel from being built, naming who made both - a plugin and a
    /// library, the kernel and a test alike.
    #[test]
    fn the_kernel_is_not_built_where_a_kind_or_a_single_is_registered_twice() {
        trait Twice: Send + Sync {}
        /// Registers the kind `twice` and declares `Twice` a single.
        struct Registers;
        impl Plugin for Registers {
            fn name(&self) -> &'static str {
                "registers"
            }
            fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
                kernel
                    .components()
                    .register(ComponentKind::new("twice"), |_, _| Ok(ComponentFacets::empty()))?;
                kernel.components().single::<dyn Twice>(None)?;
                Ok(())
            }
        }
        /// What a library does as it registers.
        struct Again(fn(&mut LibraryComponents<'_>) -> Result<(), RegisteredTwice>);
        impl Library for Again {
            fn name(&self) -> &'static str {
                "again"
            }
            fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
                Ok((self.0)(&mut library.components())?)
            }
        }
        let built = |again: &Again| {
            TestKernel { plugins: vec![&Registers], libraries: vec![again], ..Default::default() }
                .try_build()
                .map(drop)
        };

        built(&Again(|_| Ok(()))).expect("everything once");
        let refusing: [(Again, &str); 2] = [
            (
                Again(|c| c.register(ComponentKind::new("twice"), |_, _| unreachable!())),
                "Cannot register the library again: The component kind 'twice' is registered by \
                 the plugin registers and again by the library again",
            ),
            (
                Again(|c| c.single::<dyn Twice>(None)),
                "Cannot register the library again: The single Twice is registered by the plugin \
                 registers and again by the library again",
            ),
        ];
        for (again, what) in refusing {
            let refused = built(&again).expect_err(what);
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

    /// Issue 521: a service of a type offered already, and a kind of agent registered already, are
    /// refused, naming the plugin or the library that offered or registered it again.
    #[test]
    fn a_service_or_a_kind_of_agent_registered_again_is_refused() {
        /// A service of a plugin.
        #[derive(Debug)]
        struct Offered;
        /// Offers `Offered`.
        struct Offers(&'static str);
        impl Plugin for Offers {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
                Ok(kernel.provide(Arc::new(Offered))?)
            }
        }
        let refused =
            TestKernel { plugins: vec![&Offers("first"), &Offers("second")], ..Default::default() }
                .try_build()
                .map(drop)
                .expect_err("offered twice");
        assert_eq!(
            format!("{refused:#}"),
            "Cannot register the plugin second: The service Offered is registered by the plugin \
             first and again by the plugin second",
            "{refused:#}"
        );

        let answering = ScriptedAgents(Script::Answers("ok".to_string()));
        let refused = TestKernel { libraries: vec![&answering, &answering], ..Default::default() }
            .try_build()
            .map(drop)
            .expect_err("registered twice");
        assert_eq!(
            format!("{refused:#}"),
            "Cannot register the library scripted_agents: The kind of agent Internal is registered \
             by the library scripted_agents and again by the library scripted_agents",
            "{refused:#}"
        );
    }

    /// Issue 635: an extension bound again, a section of the seed claimed again and a section of
    /// the libraries' configuration claimed again are refused, naming who made both.
    #[test]
    fn an_extension_or_a_section_registered_again_is_refused() {
        /// Seeds nothing.
        #[derive(Debug)]
        struct Nothing;
        #[async_trait::async_trait]
        impl SeedSection for Nothing {
            async fn seed(&self, _: Value) -> Result<()> {
                Ok(())
            }
        }
        /// Binds the kernel's reader of the workspace again.
        struct Binds;
        impl Plugin for Binds {
            fn name(&self) -> &'static str {
                "binds"
            }
            fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
                Ok(kernel.extend_readers::<dyn WorkspaceReader, _, _>(|_| async { None })?)
            }
        }
        /// Claims the section `notes` of the seed.
        struct Seeds(&'static str);
        impl Plugin for Seeds {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
                Ok(kernel.seed_section("notes", Arc::new(Nothing))?)
            }
        }
        /// Claims the section `shared` of the libraries' configuration.
        struct Claims(&'static str);
        impl Library for Claims {
            fn name(&self) -> &'static str {
                self.0
            }
            fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
                library.section("shared")?;
                Ok(())
            }
        }
        let refused = |kernel: TestKernel<'_>| {
            let refused = kernel.try_build().map(drop).expect_err("registered twice");
            format!("{refused:#}")
        };
        assert_eq!(
            refused(TestKernel { plugins: vec![&Binds], ..Default::default() }),
            "Cannot register the plugin binds: The extension WorkspaceReader is registered by the \
             kernel and again by the plugin binds"
        );
        let (first, second) = (Seeds("first"), Seeds("second"));
        assert_eq!(
            refused(TestKernel { plugins: vec![&first, &second], ..Default::default() }),
            "Cannot register the plugin second: The section 'notes' of the seed is registered by \
             the plugin first and again by the plugin second"
        );
        let (first, second) = (Claims("first"), Claims("second"));
        assert_eq!(
            refused(TestKernel { libraries: vec![&first, &second], ..Default::default() }),
            "Cannot register the library second: The section 'libraries.shared' of the \
             configuration is registered by the library first and again by the library second"
        );
    }

    /// Issue 516: a component kind that needs an extension no plugin binds keeps the kernel from
    /// being built - bound as the other face, it is not bound for it -, whether or not the binding
    /// offers it anywhere.
    #[test]
    fn the_kernel_is_not_built_where_a_kind_needs_an_extension_no_plugin_binds() {
        trait Ledger: Send + Sync {}
        /// Binds a `Ledger` that is offered nowhere, as the face it holds, if any.
        struct BindsLedger(Option<Face>);
        impl Plugin for BindsLedger {
            fn name(&self) -> &'static str {
                "ledger"
            }
            fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
                match self.0 {
                    Some(Face::Reader) => {
                        Ok(kernel.extend_readers::<dyn Ledger, _, _>(|_| async { None })?)
                    }
                    Some(Face::Writer) => {
                        Ok(kernel.extend_writers::<dyn Ledger, _, _>(|_| async { None })?)
                    }
                    None => Ok(()),
                }
            }
        }
        let built = |binds: &BindsLedger| {
            TestKernel {
                components: Box::new(|registry| {
                    registry.register(
                        ComponentKind::new("ledger_reader").reads::<dyn Ledger>(),
                        |_, _| Ok(ComponentFacets::empty()),
                    )?;
                    Ok(())
                }),
                plugins: vec![binds],
                ..Default::default()
            }
            .try_build()
            .map(|_| ())
        };

        let refused = built(&BindsLedger(None)).expect_err("bound by none");
        let message = format!("{refused:#}");
        assert!(
            message.contains("'ledger_reader'") && message.contains("reader Ledger"),
            "{message}"
        );
        assert!(built(&BindsLedger(Some(Face::Writer))).is_err(), "a writer is no reader");
        built(&BindsLedger(Some(Face::Reader))).expect("bound, though offered nowhere");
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
        let kernel = KernelBuilder::from_config(&AppConfig::from_yaml(&config).unwrap(), &[])
            .await
            .unwrap()
            .build()
            .unwrap();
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
        let refused = KernelBuilder::from_config(&AppConfig::from_yaml(&config).unwrap(), &[])
            .await
            .unwrap()
            .build()
            .map(|_| ())
            .expect_err("no such text");
        assert!(format!("{refused:#}").contains("'kernel.given_up_cause.gone'"), "{refused:#}");
    }

    /// Issue 518: what a turn stages of a kind is committed by a writer bound as the type that
    /// commits it, and by one writer alone.
    #[test]
    fn what_a_turn_stages_of_a_kind_is_committed_by_one_bound_writer() {
        use caelumora_api::staging::CommitResult;
        use caelumora_domain::message::MessageId;
        use serde::{Deserialize, Serialize};

        /// What a turn stages of the writer below.
        #[derive(Serialize, Deserialize)]
        struct Said;
        impl StagedChange for Said {
            const KIND: &'static str = "said";
        }
        /// A writer that commits `Said`.
        #[async_trait::async_trait]
        trait Saying: Committing<Said> {}
        struct Says;
        #[async_trait::async_trait]
        impl Committing<Said> for Says {
            async fn commit(&self, _: Vec<Said>, _: MessageId) -> CommitResult<()> {
                Ok(())
            }
        }
        impl Saying for Says {}

        let mut extensions = Extensions::default();
        let (first, again) = (Origin::Plugin("first"), Origin::Plugin("again"));
        let unbound = extensions.commits::<Said, dyn Saying>(first).expect_err("no writer bound");
        assert!(format!("{unbound}").starts_with("No writer"), "{unbound}");
        extensions
            .insert::<dyn Saying, _, _>(Face::Writer, first, |_| async {
                Some(Arc::new(Says) as Arc<dyn Saying>)
            })
            .unwrap();
        extensions.commits::<Said, dyn Saying>(first).expect("its writer bound");
        let refused = extensions.commits::<Said, dyn Saying>(again).expect_err("committed already");
        assert_eq!(
            format!("{refused}"),
            "The committer of what is staged as 'said' is registered by the plugin first and again \
             by the plugin again"
        );
    }

    /// A plugin's dependent of agents is purged when an agent is purged, after the kernel's own
    /// state of it.
    ///
    /// Where it cannot be purged, the agent stays deleted, and the next purge tries again.
    #[tokio::test]
    async fn a_plugins_dependent_of_agents_goes_when_an_agent_is_purged() {
        use caelumora_domain::actor::ActorId;
        use caelumora_domain::agent::testing::make_personality;
        use caelumora_domain::agent::{Agent, AgentChannelState, AgentId};
        use caelumora_domain::channel::ChannelId;
        use caelumora_domain::store::StoreError;
        use caelumora_domain::user::UserId;
        use caelumora_domain::work::Work;
        use caelumora_entity::dependent::Dependent;
        use caelumora_security::SecurityContext;
        use caelumora_store::testing::stored_agent;
        use caelumora_store::StateStore;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Mutex;

        /// Records the agents whose purge reached it, and whether their state in `channel` was
        /// gone by then; fails while `failing` is set.
        struct Recorder {
            state_store: Arc<dyn StateStore>,
            channel: ChannelId,
            purged: Mutex<Vec<(AgentId, bool)>>,
            failing: AtomicBool,
        }
        #[async_trait::async_trait]
        impl Dependent<Agent> for Recorder {
            async fn purge(&self, agent: &Agent) -> StoreResult<()> {
                if self.failing.load(Ordering::SeqCst) {
                    return Err(StoreError::Backend("not now".to_string()));
                }
                let gone = self
                    .state_store
                    .get::<AgentChannelState>((agent.id, self.channel))
                    .await?
                    .is_none();
                self.purged.lock().unwrap().push((agent.id, gone));
                Ok(())
            }
        }
        /// Registers `Recorder` as a dependent of agents.
        struct AddsDependent(Arc<Recorder>);
        impl Plugin for AddsDependent {
            fn name(&self) -> &'static str {
                "dependent"
            }
            fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
                kernel.dependent::<Agent>(Arc::<Recorder>::clone(&self.0));
                Ok(())
            }
        }

        let store = Persistence::in_memory();
        let channel = ChannelId::new();
        let recorder = Arc::new(Recorder {
            state_store: store.state_store(),
            channel,
            purged: Mutex::new(Vec::new()),
            failing: AtomicBool::new(true),
        });
        let plugin = AddsDependent(Arc::clone(&recorder));
        let kernel = TestKernel { store, plugins: vec![&plugin], ..Default::default() }.build();
        let owner = ActorId::User(UserId::new());
        let personality = make_personality("helper");
        let agent = stored_agent(kernel.entity_stores(), "helper", personality, owner).await;
        let mut state = AgentChannelState::default();
        let work = Work::new(Default::default(), None, Default::default(), Default::default());
        state.threads.entry(ThreadId::default()).or_default().turn =
            Some(TurnState { work, ..TurnState::default() });
        kernel.state_store().put((agent.id, channel), &mut state).await.unwrap();
        let agents = kernel.agent_manager();
        let system = SecurityContext::system();
        assert!(agents.delete(&system, agent.id).await.unwrap());

        agents.purge(&system, agent.id).await.expect_err("its dependent cannot be purged");
        assert!(recorder.purged.lock().unwrap().is_empty(), "nothing purged");
        assert!(
            kernel.entity_stores().agents.get_deleted(&system, agent.id).await.is_ok(),
            "the agent stays deleted"
        );

        recorder.failing.store(false, Ordering::SeqCst);
        assert!(agents.purge(&system, agent.id).await.expect("purged the second time"));
        assert_eq!(*recorder.purged.lock().unwrap(), [(agent.id, true)], "after the agent's state");
    }
}
