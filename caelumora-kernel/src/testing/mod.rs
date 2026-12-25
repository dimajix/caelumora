//! The world the security suite runs in (issue 198), for the suite and for the tests of a plugin
//! (issue 323), behind the feature `test-support`: the kernel with the ownership policy, recording
//! every question it is asked (`Recorder`), and three users - alice and bob on the staff, carol a
//! stranger to everything of theirs. What the system starts from is put into the store as the
//! system, as a setup would; everything a user does goes through the public API, in that user's
//! name. A test of an action asserts what was asked in a user's name (`World::asked`, `Checks`,
//! issue 633): which permissions the action needs.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

#[cfg(test)]
mod backend_plugin;
mod checks;
mod scripted_agent;
#[cfg(test)]
mod stand_in;
mod unasked_language_model;

#[cfg(test)]
pub(crate) use backend_plugin::BackendPlugin;
pub use checks::{lines, permissions, Checks};
#[cfg(test)]
pub(crate) use scripted_agent::agent_kind;
pub use scripted_agent::{Script, ScriptedAgent, ScriptedAgents};
#[cfg(test)]
pub(crate) use stand_in::StandIn;
pub use unasked_language_model::with_unasked_language_model;

use crate::component::ComponentRegistry;
use crate::error::refusal;
use crate::kernel::{
    kernel_service, locks, Kernel, KernelBuilder, KernelPlugin, ParticipantRuntime,
};
use crate::plugin::Plugin;
use crate::procedure::project::Move;
use crate::procedure::template::Create;
use crate::procedure::workspace::{AttachWorkspace, DetachWorkspace};
use crate::project::procedure;
use crate::session::actor::user::{ChannelWatch, UserActor};
use crate::session::channel::ChannelLoop;
use crate::session::command::{CommandContext, CommandExecutor, SessionOperations};
use crate::session::procedure::follower::SessionFollower;
use crate::session::procedure::in_session::{ChannelAt, SessionAt};
use crate::session::procedure::participant::{take_in, Entry, TakeIn};
use crate::session::procedure::{
    channel, establish, record_creation, resume_interrupted, shut_down, Delete, Open, Purge,
    Restore, Stop,
};
use crate::session::testing::SharedStore;
use crate::session::view::{ChannelView, SessionView, Viewer};
use crate::session::{self, SessionError, SessionLoop, SessionSpec};
use crate::testing::checks::{Asking, Check};
use anyhow::{Error, Result};
use async_trait::async_trait;
use bytes::Bytes;
use caelumora_agents::plugin::AgentsPlugin;
use caelumora_agents::AgentError;
use caelumora_api::content::ByteStream;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::session_operations::InvokedIn;
use caelumora_api::workspace::files::{WorkspaceFilesReader, WorkspacePath};
use caelumora_api::workspace::WorkspaceError;
use caelumora_components::plugin::ComponentsPlugin;
use caelumora_content::plugin::ContentPlugin;
use caelumora_domain::actor::ActorEvent;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::{Agent, AgentId, Personality};
use caelumora_domain::approval::{ApprovalStrategy, Approver};
use caelumora_domain::channel::{
    moderation_components, Channel, ChannelId, HistoryAccess, InternalActor, Participant, ThreadId,
};
use caelumora_domain::component::ComponentConfig;
use caelumora_domain::confidentiality::{
    Classification, Clearance, Compartments, Confidentiality, Place, Reading,
};
use caelumora_domain::config::sections::Sections;
use caelumora_domain::config::AppConfig;
use caelumora_domain::config::{BackendConfig, ContentConfig, WorkspacesConfig};
use caelumora_domain::event::{EventPublisher, GlobalEvent};
use caelumora_domain::inquiry::{Inquiry, InquiryId};
use caelumora_domain::lock::Key;
use caelumora_domain::operation::Invoker;
use caelumora_domain::privacy::SessionPrivacy;
use caelumora_domain::project::{Project, ProjectId};
use caelumora_domain::query::Query;
use caelumora_domain::role::{RoleId, Roles};
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{Grant, SecurityAttributes, Subject};
use caelumora_domain::session::testing::make_session;
use caelumora_domain::session::{Session, SessionId};
use caelumora_domain::store::{EntityKind, StoreError, Stored};
use caelumora_domain::template::testing::{make_channel_template, make_template};
use caelumora_domain::template::{
    ChannelTemplate, InternalActorTemplate, ParticipantTemplate, ScopeTemplate, SessionTemplate,
    SessionTemplateId,
};
use caelumora_domain::testing::eventually;
use caelumora_domain::tool::ToolCallResult;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::user::{User, UserId, UserUpdateEvent};
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_domain::value::text::{Description, Introduction};
use caelumora_domain::workspace::WorkspaceId;
use caelumora_entity::compensation::CompensationLog;
use caelumora_events::plugin::EventsPlugin;
use caelumora_factory::Origin;
use caelumora_groups::plugin::GroupsPlugin;
use caelumora_locks::testing::SharedLocks;
use caelumora_locks::{Conflict, Locks, Procedure};
use caelumora_microkernel::{
    Binding, FrontendDecl, MicrokernelBuilder, PluginBuilder, Provided, WiringError,
};
use caelumora_projects::plugin::ProjectsPlugin;
use caelumora_projects::{ProjectError, ProjectResult};
use caelumora_secrets::plugin::SecretsPlugin;
use caelumora_secrets::SecretManager;
use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityRules};
use caelumora_security::plugin::PoliciesPlugin;
use caelumora_security::{
    AccessPolicy, ActionType, Admission, Enforcement, Memberships, OwnershipPolicy, Policies,
    SecurityContext, Verb,
};
use caelumora_store::memory::MemoryStore;
use caelumora_store::plugin::StorePlugin;
use caelumora_store::testing::record_users;
use caelumora_store::{EntityStore, Persistence};
use caelumora_templates::plugin::TemplatesPlugin;
use caelumora_users::plugin::UsersPlugin;
use caelumora_workspaces::plugin::WorkspacesPlugin;
use caelumora_workspaces::WorkspaceController;
use futures::stream;
use futures::StreamExt;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::future::Future;
use std::iter;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::time::timeout;

/// The ownership policy, recording every question it is asked to decide
/// (`check`; not the admission a list is narrowed by) - who acted
/// with whose rights and for whom, what, of whose entity, and what it
/// answered - so that a test says which permissions an action needs (issue
/// 198). Recorded as `principal as caller, asked by initiator`, each part
/// only where it differs from those before (issue 255): an agent acting on
/// its own initiates itself (issue 341). `check_each` stays the default, so
/// that the question the event bus asks of every party is recorded for each
/// by `check` (issue 503).
#[derive(Debug)]
pub struct Recorder {
    access_policy: OwnershipPolicy,
    /// The flow decisions (issue 304), recorded in the same list, so that
    /// the order of an action's questions shows both.
    rules: ConfidentialityRules,
    asked: Mutex<Vec<Check>>,
    /// The names actors are recorded by.
    pub names: Mutex<HashMap<ActorId, String>>,
}

impl Recorder {
    pub fn name(&self, actor: ActorId) -> String {
        match actor {
            ActorId::System => "system".to_string(),
            other => {
                self.names.lock().unwrap().get(&other).cloned().unwrap_or_else(|| other.to_string())
            }
        }
    }

    /// `action` as recorded: its kind, and whose entity it is about.
    fn label(&self, action: &ActionType<'_>) -> String {
        let kind = action.describe().split('(').next().unwrap_or_default().to_string();
        match action {
            ActionType::Authored { author, .. } => format!("{kind}({}'s)", self.name(*author)),
            ActionType::List(_) => action.describe(),
            _ => match attributes_of(action) {
                Some(attributes) => format!("{kind}({}'s)", self.name(attributes.owner_id)),
                None => kind,
            },
        }
    }

    /// The questions asked so far, in order, each actor by its name.
    pub fn lines(&self) -> Vec<String> {
        let asked = self.asked.lock().unwrap().clone();
        asked.into_iter().map(|check| self.named(check.line)).collect()
    }

    /// `line` with each actor of `names` by its name: agents are named only once they are made,
    /// after an action may have asked something of them.
    fn named(&self, line: String) -> String {
        let names = self.names.lock().unwrap();
        names.iter().fold(line, |line, (actor, name)| line.replace(&actor.to_string(), name))
    }

    /// Records `what` was asked in `context`, as `asking`, and the decision: `yes` if `allowed`.
    fn record(&self, context: &SecurityContext, asking: Asking, what: String, allowed: bool) {
        let answer = if allowed { "yes" } else { "no" };
        self.push(context, asking, what, answer.to_string(), allowed);
    }

    /// Records `what` was asked in `context`, as `asking`, of a question that answers data: how far
    /// `reading` reads (issue 655), so that the line tells what a refusal follows from - allowed if
    /// anything may be read.
    fn record_reading(
        &self,
        context: &SecurityContext,
        asking: Asking,
        what: &str,
        reading: &Reading,
    ) {
        let allowed = *reading != Reading::Nothing;
        self.push(context, asking, what.to_string(), reading.to_string(), allowed);
    }

    /// Records `what` was asked in `context`, as `asking`, with the `answer` given.
    fn push(
        &self,
        context: &SecurityContext,
        asking: Asking,
        what: String,
        answer: String,
        allowed: bool,
    ) {
        let acting = match (context.principal_id, context.caller_id) {
            (principal, caller) if caller == principal || caller == ActorId::None => {
                self.name(principal)
            }
            (principal, caller) => format!("{} as {}", self.name(principal), self.name(caller)),
        };
        let who = match context.initiator_id {
            initiator if initiator == context.principal_id || initiator == context.caller_id => {
                acting
            }
            initiator => format!("{acting}, asked by {}", self.name(initiator)),
        };
        self.asked.lock().unwrap().push(Check {
            principal: context.principal_id,
            caller: context.caller_id,
            owner: context.owner_id,
            initiator: context.initiator_id,
            asking,
            line: format!("{who}: {what} {answer}"),
            allowed,
        });
    }
}

#[async_trait]
impl AccessPolicy for Recorder {
    async fn check(&self, context: &SecurityContext, action: ActionType<'_>) -> bool {
        let allowed = self.access_policy.check(context, action).await;
        let asking = match action {
            ActionType::Entity {
                verb: Verb::Get | Verb::ReadDeleted | Verb::HearDeleted, ..
            }
            | ActionType::List(_) => Asking::Read,
            _ => Asking::Permission,
        };
        self.record(context, asking, self.label(&action), allowed);
        allowed
    }

    /// The ownership policy's, unrecorded: what a list is narrowed by is
    /// decided again by `check` for whatever it lets through.
    fn admission(
        &self,
        context: &SecurityContext,
        kind: EntityKind,
        verb: Verb,
    ) -> Option<Admission> {
        self.access_policy.admission(context, kind, verb)
    }
}

/// The flow decisions, recorded by the names the actions had before they
/// left the `AccessPolicy` (issue 304) - `Publish`, `CopyInformation` -, and
/// a clearance as `Cleared` with whom it clears: not as `JoinChannel`, its
/// name before, which is how the `Join` verb on a channel is recorded.
impl ConfidentialityPolicy for Recorder {
    fn may_publish(
        &self,
        context: &SecurityContext,
        classification: &Classification,
        into: &Classification,
    ) -> bool {
        let allowed = self.rules.may_publish(context, classification, into);
        self.record(context, Asking::Flow, "Publish".to_string(), allowed);
        allowed
    }

    /// Recorded by how far it may be copied.
    fn copyable(
        &self,
        context: &SecurityContext,
        channel: ChannelId,
        session: &SessionPrivacy,
        into: &Place,
    ) -> Reading {
        let reading = self.rules.copyable(context, channel, session, into);
        self.record_reading(context, Asking::Flow, "CopyInformation", &reading);
        reading
    }

    /// Recorded by how far the participant is cleared: the bound, which the questions apply to each
    /// classification without asking again.
    fn cleared(
        &self,
        context: &SecurityContext,
        participant: ActorId,
        roles: &[RoleId],
    ) -> Reading {
        let reading = self.rules.cleared(context, participant, roles);
        let cleared = format!("Cleared({})", self.name(participant));
        self.record_reading(context, Asking::Clearance(participant), &cleared, &reading);
        reading
    }

    fn compartments(&self) -> &Compartments {
        self.rules.compartments()
    }

    fn roles(&self) -> Option<&Roles> {
        self.rules.roles()
    }
}

/// What the tests of a command run alone are given.
impl<'p> CommandContext<'p> {
    /// A command `person` issued in `thread` of `channel`, the session's commands `executor`, as a
    /// person's line runs it (`SessionOperations::of_person`): for a test that runs a command
    /// outside the session's set.
    pub fn of_person(
        person: &'p UserActor,
        channel: Arc<ChannelLoop>,
        executor: Arc<CommandExecutor>,
        thread: ThreadId,
    ) -> Self {
        let invoked = InvokedIn { thread, turn_call: None };
        SessionOperations::of_person(person, channel, executor).invoked_in(invoked)
    }
}

/// What the tests of other crates ask of a session's view past its API: whether the session runs.
impl SessionView {
    /// Whether the session the view was made of runs.
    pub fn runs(&self) -> bool {
        self.session_loop().is_some()
    }
}

/// What the tests of other crates ask of a channel's view past its API: whether the channel runs,
/// as its viewer reaches it.
impl ChannelView {
    /// Whether the channel the view was made of runs, for a viewer who reads it whole (issue 655).
    pub fn runs(&self) -> bool {
        self.running().is_some()
    }
}

/// The attributes of the entity `action` is about, if it is about one.
pub fn attributes_of<'a>(action: &ActionType<'a>) -> Option<&'a SecurityAttributes> {
    use ActionType::*;
    match *action {
        Entity { attributes: a, .. }
        | ReadAgentTools { agent: a, .. }
        | InvokeOperation { agent: a, .. }
        | LeaveChannel(a)
        | LeaveSession(a)
        | ShowCommand { channel: a, .. }
        | ExecuteCommand { channel: a, .. } => Some(a),
        _ => None,
    }
}

/// What registers a test's component kinds with the registry (`TestKernel::components`).
pub type Registering =
    Box<dyn FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send>;

/// What makes the plugins of the microkernel of a test (`TestKernel::platform`) of the sections of
/// the plugins of its configuration: those with a section claim it.
pub type Platform = Box<dyn FnOnce(&mut Sections) -> Vec<Arc<dyn caelumora_microkernel::Plugin>>>;

/// A kernel of a test, built from its parts by the `KernelBuilder`: each part has a default, and a
/// test names only those it differs in, as `TestKernel { plugins: vec![Arc::new(Notes)],
/// ..Default::default() }`. It is built as a program builds it, as the service `kernel` of a
/// microkernel, and nothing of it is opened. Its secrets are always the vaults `test`, granted to
/// everyone, `withheld`, the system's alone, and `bound`, whose secrets go to
/// `https://bound.example` alone, none of which has a key (`SecretManager::of_test_vaults`), under
/// the access policy of its stores. Its stores and its secrets are given, so that a plugin of the
/// platform that brings backends of them goes unused: a test of such a backend builds the kernel by
/// `kernel_of`.
pub struct TestKernel {
    /// What the entities and the states are kept in, and the policies the kernel checks by: new,
    /// empty stores in memory, permitting everything by the default rules.
    pub store: Persistence,
    /// What the policies of `store` learn who belongs to a group from, bound to the memberships the
    /// service `groups` tells of its store of groups, as a program's are; bound to nothing yet.
    pub memberships: Binding<dyn Memberships>,
    /// The default configuration.
    pub config: AppConfig,
    /// Registers the component kinds of the test beside the built-in ones and those the plugins of
    /// the microkernel bring, before the plugins of the kernel register theirs; none. After the
    /// plugins, a model that is not to be asked is registered where none of them and no library
    /// declares one (`with_unasked_language_model`).
    pub components: Registering,
    /// None.
    pub plugins: Vec<Arc<dyn Plugin>>,
    /// What makes the plugins of the microkernel beside the kernel, such as one that brings
    /// backends; none.
    pub platform: Platform,
    /// Agents that answer "ok" (`ScriptedAgents`): the plugins of the agent side, listed after the
    /// platform, as a program lists its libraries.
    pub libraries: Vec<Arc<dyn caelumora_microkernel::Plugin>>,
}

impl Default for TestKernel {
    fn default() -> Self {
        Self {
            store: Persistence::in_memory(Policies::permitting_all()),
            memberships: Binding::default(),
            config: AppConfig::default(),
            components: Box::new(|_| Ok(())),
            plugins: Vec::new(),
            platform: Box::new(|_| Vec::new()),
            libraries: vec![Arc::new(ScriptedAgents(Script::Answers("ok".to_string())))],
        }
    }
}

impl TestKernel {
    /// The kernel, for a test that it is built in.
    pub fn build(self) -> Arc<Kernel> {
        self.try_build().expect("the kernel of a test is built")
    }

    /// The kernel, or why it could not be built - for a test of that.
    ///
    /// # Errors
    /// As `MicrokernelBuilder::build`, `KernelBuilder::new`, `plugin` and `build`.
    pub fn try_build(self) -> Result<Arc<Kernel>> {
        let Self { store, memberships, config, components, plugins, platform, libraries } = self;
        let mut sections = Sections::of_plugins(&config);
        let mut platform = platform(&mut sections);
        let built = Arc::new(Mutex::new(None));
        let policies = store.policies().clone();
        let secrets = SecretManager::of_test_vaults(Arc::clone(policies.access_policy()));
        platform.push(Arc::new(PoliciesPlugin::over(policies, memberships)));
        platform.push(Arc::new(SecretsPlugin::over(secrets)));
        platform.push(Arc::new(UsersPlugin::new(config.users.clone())));
        platform.push(Arc::new(GroupsPlugin));
        platform.push(Arc::new(AgentsPlugin));
        platform.push(Arc::new(ProjectsPlugin));
        platform.push(Arc::new(TemplatesPlugin));
        platform.push(Arc::new(ComponentsPlugin));
        platform.push(Arc::new(WorkspacesPlugin::new(config.workspaces.clone())));
        platform.push(Arc::new(ContentPlugin::new(config.content.clone())));
        platform.push(Arc::new(StorePlugin::over(store)));
        platform.push(Arc::new(Parts {
            config,
            sections,
            components: Arc::new(Mutex::new(Some(components))),
            plugins,
            built: Arc::clone(&built),
        }));
        let wired = microkernel_with(platform).with_agent_side(libraries).build();
        let built = built.lock().unwrap().take();
        match built {
            Some(Ok(kernel)) => {
                drop(wired?);
                Ok(kernel)
            }
            // What the kernel failed with, which the microkernel tells only as what it lacks.
            Some(Err(error)) => Err(error),
            None => {
                drop(wired?);
                unreachable!("the service kernel is made once the microkernel is built")
            }
        }
    }
}

/// The plugin of the microkernel a `TestKernel` is built by: the service `locks`, and the service
/// `kernel`, which puts the kernel it builds, or why it could not, into `built`. It holds the parts
/// of the `TestKernel` but its policies, its secrets, its users, its groups, its storages of
/// content, its stores and its platform, which are plugins of their own.
struct Parts {
    config: AppConfig,
    /// The sections of the plugins of `config`, as the platform left them.
    sections: Sections,
    /// Taken as the service `kernel` is made.
    components: Arc<Mutex<Option<Registering>>>,
    plugins: Vec<Arc<dyn Plugin>>,
    built: Arc<Mutex<Option<Result<Arc<Kernel>>>>>,
}

impl caelumora_microkernel::Plugin for Parts {
    fn name(&self) -> &'static str {
        "test"
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(locks(&self.config))?;
        let (config, sections) = (self.config.clone(), self.sections.clone());
        let plugins = self.plugins.clone();
        let built = Arc::clone(&self.built);
        let components = Arc::clone(&self.components);
        builder.service(kernel_service(move |wiring| {
            let components = components.lock().unwrap().take();
            let components = components.expect("the service kernel is made once");
            let mut provisions = Provided::new();
            let sections = sections.clone();
            let kernel = KernelBuilder::new(&config, sections, wiring).and_then(|mut builder| {
                builder.registering_as(Origin::Test, |builder| components(builder.components()))?;
                for plugin in &plugins {
                    builder.plugin(plugin.as_ref())?;
                }
                builder.registering_as(Origin::Test, |builder| {
                    with_unasked_language_model(builder.components())
                })?;
                provisions = Provided::new().with(Arc::clone(builder.scope_holders()));
                builder.build()
            });
            if let Ok(kernel) = &kernel {
                provisions = provisions.with(Arc::clone(kernel.component_registry()));
            }
            *built.lock().unwrap() = Some(kernel);
            Ok(provisions)
        }))
    }
}

/// The kernel `config` describes, with `plugins` and without libraries, beside the plugins of the
/// microkernel `platform` makes of the sections of `config`, made and opened as a program does it:
/// by the microkernel, once the sections of the libraries are checked as the programs do.
///
/// # Errors
/// If `config` has a section of a library, which none claims; as `MicrokernelBuilder::build` and
/// `WiredMicrokernel::open`.
pub async fn kernel_of(
    config: AppConfig,
    plugins: Vec<Arc<dyn Plugin>>,
    platform: impl FnOnce(&mut Sections) -> Vec<Arc<dyn caelumora_microkernel::Plugin>>,
) -> Result<Arc<Kernel>> {
    Sections::of_libraries(&config).require_all_claimed()?;
    let mut sections = Sections::of_plugins(&config);
    let mut platform = platform(&mut sections);
    platform.push(Arc::new(PoliciesPlugin::new(&config)));
    platform.push(Arc::new(SecretsPlugin::new(config.secrets.clone())));
    platform.push(Arc::new(UsersPlugin::new(config.users.clone())));
    platform.push(Arc::new(GroupsPlugin));
    platform.push(Arc::new(AgentsPlugin));
    platform.push(Arc::new(ProjectsPlugin));
    platform.push(Arc::new(TemplatesPlugin));
    platform.push(Arc::new(ComponentsPlugin));
    platform.push(Arc::new(WorkspacesPlugin::new(config.workspaces.clone())));
    platform.push(Arc::new(ContentPlugin::new(config.content.clone())));
    platform.push(Arc::new(StorePlugin::new(config.persistence.clone())));
    platform.push(Arc::new(KernelPlugin::new(config, sections, plugins)));
    let wired = microkernel_with(platform).build()?;
    let test = FrontendDecl::new("test", |wiring| wiring.get::<Kernel>());
    Ok(wired.open().await?.frontend(test.uses::<Kernel>())?)
}

/// The microkernel of a test, with the event bus and the plugins of `platform`.
fn microkernel_with(platform: Vec<Arc<dyn caelumora_microkernel::Plugin>>) -> MicrokernelBuilder {
    let events: Arc<dyn caelumora_microkernel::Plugin> = Arc::new(EventsPlugin);
    MicrokernelBuilder::new().with_platform([events]).with_platform(platform)
}

/// The role every user of the world holds.
pub static STAFF: LazyLock<RoleId> = LazyLock::new(RoleId::new);

/// The rules of confidentiality of a world: no compartments, and the staff (`STAFF`) cleared for
/// what is internal - whoever holds no role sees what is public alone.
pub fn staff_rules() -> ConfidentialityRules {
    let clearance = Clearance { level: Confidentiality::Internal, compartment: None };
    let roles = Roles::new([(*STAFF, "staff".to_string(), vec![clearance])])
        .expect("the staff's role is one");
    let compartments = Compartments::new([]).expect("no compartments are some");
    ConfidentialityRules::new(compartments).with_roles(roles)
}

/// The kernel with the ownership policy, and three users: alice and bob on the staff, carol a
/// stranger to everything of theirs.
pub struct World {
    pub access_policy: Arc<Recorder>,
    pub store: Persistence,
    pub kernel: Arc<Kernel>,
    /// What its running sessions are to follow - whether their agents exist, the delegations let
    /// go - followed as long as the world lasts (issues 593, 598), unless it is `unfollowed`.
    followed: Option<SessionFollower>,
    pub alice: UserId,
    pub bob: UserId,
    pub carol: UserId,
    /// What holds the sessions against another process that shares the stores (issue 554).
    pub locks: Arc<SharedLocks>,
    /// Where the storage "main" keeps the workspaces' files, the storage
    /// "shell" in `shell` below it, and the storage of content "kept" what
    /// it keeps in `content` below it (issue 282).
    pub files: TempDir,
}

impl World {
    pub async fn new() -> Self {
        Self::with(Vec::new(), Vec::new(), |_| Ok(())).await
    }

    /// The files the storage of content "kept" holds of attachments, of every channel.
    pub fn attachments_kept(&self) -> Vec<PathBuf> {
        fn below(dir: &Path) -> Vec<PathBuf> {
            let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
            entries
                .flat_map(|entry| {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        below(&path)
                    } else {
                        vec![path]
                    }
                })
                .collect()
        }
        below(&self.files.path().join("content").join("attachments"))
    }

    /// The world with the plugins of the microkernel `platform`, which claim no section of the
    /// configuration, the libraries `libraries` and the component kinds `register` adds besides the
    /// built-in ones. It runs no agent unless a library brings them: in the agents' tests, the
    /// kinds' own (`InternalAgentLibrary`, `ExternalAgentLibrary`) do.
    pub async fn with(
        platform: Vec<Arc<dyn caelumora_microkernel::Plugin>>,
        libraries: Vec<Arc<dyn caelumora_microkernel::Plugin>>,
        register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
    ) -> Self {
        Self::configured(|_| platform, libraries, register, |_| {}).await
    }

    /// The world `with` makes, with the plugins of the microkernel `platform` makes of the sections
    /// of its configuration, which `configure` changes before the kernel is built: to one without a
    /// storage of content, say.
    pub async fn configured(
        platform: impl FnOnce(&mut Sections) -> Vec<Arc<dyn caelumora_microkernel::Plugin>> + 'static,
        libraries: Vec<Arc<dyn caelumora_microkernel::Plugin>>,
        register: impl FnOnce(&mut ComponentRegistry) -> Result<(), RegisteredTwice> + Send + 'static,
        configure: impl FnOnce(&mut AppConfig),
    ) -> Self {
        let rules = staff_rules();
        // The policy learns who takes part where from the store it guards, as the kernel tells it.
        let memberships = Binding::default();
        let recorder = Arc::new(Recorder {
            access_policy: OwnershipPolicy::with_memberships(Arc::new(memberships.clone())),
            rules,
            asked: Mutex::new(Vec::new()),
            names: Mutex::new(HashMap::new()),
        });
        let policies =
            Policies::new(Arc::<Recorder>::clone(&recorder), Arc::<Recorder>::clone(&recorder));
        // Shared with another process, as far as its sessions go (issue 554): the entities and the
        // states in stores of their own, as a program may keep them.
        let store =
            Persistence::new(Arc::new(MemoryStore::new()), Arc::new(MemoryStore::new()), policies);
        let store = store.unwrap();
        let shared = SharedStore::default();
        let files = tempfile::tempdir().unwrap();
        let shell = BackendConfig::new(
            "local",
            json!({
                "root": files.path().join("shell"),
                "shell": true,
                "destination": { "level": "internal" },
            }),
        );
        let workspaces = WorkspacesConfig {
            storage: [
                ("main".to_string(), BackendConfig::new("local", json!({ "root": files.path() }))),
                ("shell".to_string(), shell),
            ]
            .into(),
        };
        let content = ContentConfig {
            storage: [(
                "kept".to_string(),
                BackendConfig::new("local", json!({ "root": files.path().join("content") })),
            )]
            .into(),
        };
        let mut config = AppConfig { workspaces, content, ..Default::default() };
        SharedStore::configure(&mut config);
        configure(&mut config);
        let kernel = TestKernel {
            store: store.clone(),
            memberships,
            config,
            components: Box::new(register),
            plugins: Vec::new(),
            platform: Box::new({
                let shared = shared.clone();
                move |sections| {
                    let mut made = platform(sections);
                    made.push(Arc::new(shared));
                    made
                }
            }),
            libraries,
        }
        .build();
        let followed = SessionFollower::spawn(&kernel);
        let mut world = Self {
            access_policy: recorder,
            store,
            kernel,
            followed: Some(followed),
            alice: UserId::new(),
            bob: UserId::new(),
            carol: UserId::new(),
            locks: Arc::clone(&shared.locks),
            files,
        };
        world.alice = world.user("alice").await;
        world.bob = world.user("bob").await;
        world.carol = world.user("carol").await;
        world
    }

    /// The world with its follower stopped (issue 598): what the session follower would carry
    /// out stays undone - for a test of what is announced to it.
    #[must_use]
    pub fn unfollowed(mut self) -> Self {
        self.followed = None;
        self
    }

    /// The store of the kind `T` - a plugin's -, checked as the kernel checks it.
    pub fn entity_store<T: Stored>(&self) -> Arc<dyn EntityStore<T>> {
        self.store.entity_store().unwrap()
    }

    pub fn system() -> SecurityContext {
        SecurityContext::system()
    }

    /// What `user` does, in their name.
    /// The context of `user` acting for themselves, as their controller
    /// gives it (issue 304): with the role every user of the world holds.
    pub fn as_user(user: UserId) -> SecurityContext {
        SecurityContext::new(ActorId::User(user)).with_roles(vec![*STAFF], None)
    }

    pub async fn user(&self, name: &str) -> UserId {
        let user = User { roles: vec![*STAFF], ..make_user(name) };
        record_users(self.kernel.entity_stores(), &[&user]).await;
        self.access_policy.names.lock().unwrap().insert(ActorId::User(user.id), name.to_string());
        user.id
    }

    /// Takes every role from `user`, as an administrator does: stored and announced, as the
    /// `UserManager` stores and announces roles that changed, and waited for until their
    /// controller has read it anew - the next context built of them holds none (issue 516).
    pub async fn take_roles(&self, user: UserId) {
        let system = SecurityContext::system();
        let controller = self.kernel.user_manager().controller(&system, user).await;
        let controller = controller.unwrap();
        let users = &self.kernel.entity_stores().users;
        let mut stored = users.get(&system, user).await.unwrap();
        stored.roles.clear();
        users.update(&system, &mut stored).await.unwrap();
        let taken = GlobalEvent::updated::<User>(&user, &UserUpdateEvent::RolesChanged(Vec::new()));
        self.kernel.event_bus().publish(taken, SecurityAttributes::systems());
        let read = async || controller.load().roles.is_empty().then_some(());
        eventually(Duration::from_secs(5), "read anew by their controller", read).await;
    }

    /// What the policy was asked in someone's name while `action` ran - a user's, or an agent's on
    /// its owner's behalf - in order. What the kernel asks in its own name is left out: it may do
    /// everything, and asks only to read what it needs. So is what it asks in someone's name on its
    /// own, while the action runs - whether a command may still run (issue 254): no action asks it.
    /// Its order is checked as `recorded` checks it.
    pub async fn asked<T>(&self, action: impl Future<Output = T>) -> (T, Checks) {
        let (result, asked) = self.recorded(action).await;
        (result, asked.without_the_systems())
    }

    /// What the policy was asked in someone's name while `action` ran, by the action or by the
    /// kernel on its own, in order - which panics where it breaks the order every action keeps
    /// (`Checks::assert_in_order`).
    pub async fn recorded<T>(&self, action: impl Future<Output = T>) -> (T, Checks) {
        self.access_policy.asked.lock().unwrap().clear();
        let result = action.await;
        let asked = mem::take(&mut *self.access_policy.asked.lock().unwrap());
        // Agents made by the action are recorded by their names, too.
        for agent in self
            .kernel
            .entity_stores()
            .agents
            .list(&Self::system(), &Query::all())
            .await
            .map(|page| page.items)
            .unwrap()
        {
            self.access_policy
                .names
                .lock()
                .unwrap()
                .insert(ActorId::Agent(agent.id), agent.name.name.to_string());
        }
        let asked = asked
            .into_iter()
            .filter(|check| !check.of_the_system())
            .map(|check| Check { line: self.access_policy.named(check.line), ..check })
            .collect();
        let asked = Checks::new(asked);
        asked.assert_in_order();
        (result, asked)
    }

    /// A personality of `owner` - the system's if `None` - shared with
    /// `contributors`.
    pub async fn personality(
        &self,
        name: &str,
        owner: Option<UserId>,
        contributors: &[UserId],
    ) -> Personality {
        let mut personality = Personality {
            description: Some(Description::new(format!("{name}, privately described")).unwrap()),
            introduction: Some(Introduction::new(format!("I am {name}.")).unwrap()),
            security_attributes: attributes(owner, contributors),
            ..make_personality(name)
        };
        self.kernel
            .entity_stores()
            .personalities
            .create(&Self::system(), &mut personality)
            .await
            .unwrap();
        personality
    }

    /// A template of `owner` - the system's if `None` - shared with
    /// `contributors`: its owner and an agent `name` of `personality`, of
    /// the owner's scope, in one channel.
    pub async fn template(
        &self,
        owner: Option<UserId>,
        contributors: &[UserId],
        agent: &str,
        personality: &Personality,
    ) -> SessionTemplateId {
        let mut template = SessionTemplate {
            participants: vec![
                ParticipantTemplate::User { name: "user".to_string() },
                ParticipantTemplate::Agent {
                    name: Name::new(agent).unwrap(),
                    scope: ScopeTemplate::UserScope,
                    personality: personality.name.clone(),
                },
            ],
            channels: vec![ChannelTemplate {
                components: quiet(),
                participants: vec!["user".to_string(), agent.to_string()],
                internal_actors: vec![InternalActorTemplate::Approver {
                    strategy: ApprovalStrategy::Any,
                }],
                ..make_channel_template("main")
            }],
            security_attributes: attributes(owner, contributors),
            ..make_template(&format!("with-{agent}"))
        };
        self.kernel
            .entity_stores()
            .session_templates
            .create(&Self::system(), &mut template)
            .await
            .unwrap();
        template.id
    }

    /// A global agent of `owner` and `personality`, as made before.
    pub async fn agent(&self, name: &str, owner: UserId, personality: &Personality) -> AgentId {
        self.agent_in(name, Scope::GlobalScope, owner, personality).await
    }

    /// An agent of `owner` and `personality` in `scope`, as made before.
    pub async fn agent_in(
        &self,
        name: &str,
        scope: Scope,
        owner: UserId,
        personality: &Personality,
    ) -> AgentId {
        let mut agent =
            Agent::new(ScopedName::new(name, scope).unwrap(), personality.id, ActorId::User(owner));
        self.kernel.entity_stores().agents.create(&Self::system(), &mut agent).await.unwrap();
        self.access_policy.names.lock().unwrap().insert(ActorId::Agent(agent.id), name.to_string());
        agent.id
    }

    /// A session of alice with bob in it, and a channel "main" of both of
    /// them and `agents`; the session also has `waiting`, in no channel.
    /// Made as `session_of` makes it.
    pub async fn shared_session(
        &self,
        agents: &[AgentId],
        waiting: &[AgentId],
    ) -> Arc<SessionLoop> {
        self.session_of(&[self.bob], agents, waiting).await
    }

    /// A session of alice with `others` in it, and a channel "main" of them all and `agents`, its
    /// founders; the session also has `waiting`, in no channel. Made by alice as the kernel makes a
    /// session (`Kernel::create_session`) - with a project of its own -, then opened by her.
    pub async fn session_of(
        &self,
        others: &[UserId],
        agents: &[AgentId],
        waiting: &[AgentId],
    ) -> Arc<SessionLoop> {
        self.open_made(
            self.make_session_of(others, agents, waiting, Some(ApprovalStrategy::Any)).await,
        )
        .await
    }

    /// As `shared_session`, its channel's approver deciding by `strategy` (issue 645) - `None`: a
    /// channel without one.
    pub async fn shared_session_deciding_by(
        &self,
        agents: &[AgentId],
        strategy: Option<ApprovalStrategy>,
    ) -> Arc<SessionLoop> {
        self.open_made(self.make_session_of(&[self.bob], agents, &[], strategy).await).await
    }

    /// The session `make_session_of` `made`, opened by alice, who made it.
    async fn open_made(&self, made: Result<SessionId>) -> Arc<SessionLoop> {
        let id = made.expect("the session is made");
        self.kernel
            .open_session(&Self::as_user(self.alice), id)
            .await
            .expect("alice opens her session")
    }

    /// As `shared_session`, made but not opened, or what making it reports - for a test of what
    /// refuses a session.
    ///
    /// # Errors
    /// What `Kernel::create_session` reports.
    pub async fn try_shared_session(&self, agents: &[AgentId]) -> Result<SessionId> {
        self.make_session_of(&[self.bob], agents, &[], Some(ApprovalStrategy::Any)).await
    }

    /// The session `session_of` makes, its channel's approver deciding by `strategy` - `None`: a
    /// channel without one -, made by alice; its id.
    async fn make_session_of(
        &self,
        others: &[UserId],
        agents: &[AgentId],
        waiting: &[AgentId],
        strategy: Option<ApprovalStrategy>,
    ) -> Result<SessionId> {
        let alice = ActorId::User(self.alice);
        let users: Vec<Participant> =
            iter::once(self.alice).chain(others.iter().copied()).map(Participant::User).collect();
        let in_channel: Vec<Participant> =
            users.iter().cloned().chain(agents.iter().map(|a| Participant::Agent(*a))).collect();
        let in_session: Vec<Participant> = in_channel
            .iter()
            .cloned()
            .chain(waiting.iter().map(|a| Participant::Agent(*a)))
            .collect();
        let session = make_session("shared", self.alice);
        let mut channel = Channel::build(
            ChannelId::new(),
            session.id,
            alice,
            Name::new("main").unwrap(),
            quiet(),
            Classification::general(Confidentiality::Internal),
            None,
        );
        channel.participants = in_channel;
        channel.internal_actors = strategy
            .map(|strategy| InternalActor::Approver(Approver::new(strategy)))
            .into_iter()
            .collect();
        let session =
            Session { participants: in_session.clone(), channels: vec![channel.id], ..session };
        let id = session.id;
        self.kernel.create_session(&Self::as_user(self.alice), session, vec![channel]).await?;
        Ok(id)
    }

    /// The ids of the participants of `channel` as `user` sees them.
    pub async fn participants(
        &self,
        user: UserId,
        session: SessionId,
        channel: ChannelId,
    ) -> Vec<ActorId> {
        let view = self
            .kernel
            .views(Viewer::new(Self::as_user(user)))
            .channel(session, channel)
            .await
            .unwrap();
        view.participants().await.iter().map(|m| m.id()).collect()
    }
}

/// Owned by `owner` - the system if `None` - read by `readers`.
pub fn attributes(owner: Option<UserId>, readers: &[UserId]) -> SecurityAttributes {
    let owned = SecurityAttributes::owned_by(owner.map(ActorId::User).unwrap_or(ActorId::System));
    readers.iter().fold(owned, |attributes, reader| {
        attributes.granting(Subject::Actor(ActorId::User(*reader)), Grant::Read)
    })
}

/// A channel in which nobody is asked to respond unless mentioned: no agent
/// starts a turn, and no model is called.
pub fn quiet() -> ComponentConfig {
    moderation_components(None, Some("mentions_only_policy"))
}

/// Whether `error` says that what was asked for is not there - which is
/// also what is answered for what the caller may not see or reach.
pub fn not_found(error: &Error) -> bool {
    matches!(error.downcast_ref::<StoreError>(), Some(StoreError::NotFound { .. }))
        || matches!(
            error.downcast_ref::<WorkspaceError>(),
            Some(WorkspaceError::NotFound(_) | WorkspaceError::Store(StoreError::NotFound { .. }))
        )
        || matches!(
            error.downcast_ref::<AgentError>(),
            Some(AgentError::NotFound(_) | AgentError::Store(StoreError::NotFound { .. }))
        )
        || matches!(
            error.downcast_ref::<SessionError>(),
            Some(
                SessionError::NotFound(_)
                    | SessionError::TemplateNotFound(_)
                    | SessionError::Store(StoreError::NotFound { .. })
            )
        )
        || matches!(
            error.downcast_ref::<ProjectError>(),
            Some(ProjectError::NotFound(_) | ProjectError::Store(StoreError::NotFound { .. }))
        )
}

/// A refusal, with what was refused (issue 323).
pub fn denied(error: &Error) -> bool {
    refusal(error).is_some()
}

/// The runtime of `actor` in `channel`, as its turns act through it and navigate from it: the
/// participant's, in its context as the controllers hold it, or, for an actor that takes no part,
/// one in its own name without roles (issue 516).
pub fn participant_runtime_in(channel: &Arc<ChannelLoop>, actor: ActorId) -> ParticipantRuntime {
    channel.new_participant_runtime(actor)
}

/// Waits until `line` is asked, as `Recorder::lines` names it.
pub async fn asked_for(world: &World, line: &str) {
    eventually(Duration::from_secs(5), "asked", async || {
        world.access_policy.lines().iter().any(|l| l == line).then_some(())
    })
    .await;
}

/// What `found` finds first of what `watch` is shown from now on: what a test waits for, `what`
/// naming it where it is not shown in time.
pub async fn shown_where<T>(
    watch: &mut ChannelWatch,
    what: &str,
    mut found: impl FnMut(ActorEvent) -> Option<T>,
) -> T {
    timeout(Duration::from_secs(5), async {
        loop {
            let envelope = watch.recv().await.expect("the channel runs");
            if let Some(found) = found(envelope.event) {
                break found;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what} is shown"))
}

/// What `watch` is shown next of the kind `wanted`.
pub async fn shown(watch: &mut ChannelWatch, wanted: &str) -> ActorEvent {
    shown_where(watch, wanted, |event| (event.kind() == wanted).then_some(event)).await
}

/// The result of the next call `watch` is shown answered that is not the model's - a person's
/// call an agent carried out (issue 645) -, as it is published.
pub async fn call_answered(watch: &mut ChannelWatch) -> ToolCallResult {
    shown_where(watch, "a person's call answered", |event| {
        let ActorEvent::CompleteMessageGenerated(message) = event else { return None };
        message.tool_results.into_iter().find(|result| result.invoker != Invoker::Model)
    })
    .await
}

/// The approval `watch` is shown put up next (issue 645): what whoever answers for an agent
/// answers to have a call run.
pub async fn approval_put(watch: &mut ChannelWatch) -> InquiryId {
    shown_where(watch, "an approval put up", |event| match event {
        ActorEvent::InquiryPut { inquiry: Inquiry::Approval(approval), .. } => Some(approval.id),
        _ => None,
    })
    .await
}

/// The component kinds a test builds components with that has no kernel: the kernel's own
/// (`session::register_all`), built by `component::testing::builder_of`. Those of an agent and a
/// model are the agents' tests' (`caelumora_agent_internal::testing::test_registry`).
pub fn test_registry() -> ComponentRegistry {
    let mut registry = ComponentRegistry::default();
    session::register_all(&mut registry).expect("the kernel's kinds registered once");
    registry
}

/// The content of a file to write, as a workspace's files are given it.
pub fn file(text: &'static str) -> ByteStream {
    Box::pin(stream::iter([Ok(Bytes::from_static(text.as_bytes()))]))
}

/// The content of the file `path` of `files`, as text.
pub async fn read(files: &dyn WorkspaceFilesReader, path: &str) -> String {
    let (_, content) = files.read(&WorkspacePath::parse(path).unwrap()).await.unwrap();
    let chunks: Vec<_> = content.collect().await;
    String::from_utf8(chunks.into_iter().flat_map(|chunk| chunk.unwrap().to_vec()).collect())
        .unwrap()
}

/// The controller through which what workspace `id` is changes (issue 344).
pub async fn workspace(world: &World, id: WorkspaceId) -> Arc<WorkspaceController> {
    let system = SecurityContext::system();
    world.kernel.workspace_manager().controller(&system, id).await.expect("the workspace")
}

/// What the tests do with sessions and projects as the entry points do (issues 593, 601, 633): each
/// a procedure, carried out by the kernel's executor (`Kernel::procedures`), under the verb the
/// entry points ask for and the kind it acts on - the managers themselves keep what makes and what
/// runs, and the lifecycles -, so that an act that comes to be carried out otherwise changes
/// the tests here alone. Each fails as the tests looked into it before: a session's as the building
/// block failed (`SessionError::untyped`), a project's in the procedure's own `ProjectError`.
impl Kernel {
    /// Creates `session` with its `channels` on behalf of `context`, as a template would
    /// (`Built`).
    ///
    /// # Errors
    /// As `session::procedure::establish` and taking the founders in.
    pub async fn create_session(
        &self,
        context: &SecurityContext,
        session: Session,
        channels: Vec<Channel>,
    ) -> Result<Arc<SessionLoop>> {
        let creating = Built { context: context.clone(), session, channels };
        self.procedures().run(creating).await.map_err(SessionError::untyped)
    }

    /// Creates a session from the template `template_id` as `spec` asks, on behalf of `context`
    /// (`procedure::template::Create::from_template`).
    ///
    /// # Errors
    /// As `procedure::template::Create`.
    pub async fn create_session_from_template(
        &self,
        context: &SecurityContext,
        template_id: SessionTemplateId,
        spec: SessionSpec,
    ) -> Result<Arc<SessionLoop>> {
        let creating = Create::from_template(context, template_id, spec);
        self.procedures().run(creating).await.map_err(SessionError::untyped)
    }

    /// Opens session `id` for `context` (`session::procedure::Open`), and builds again the channels
    /// left out as it started (`session::procedure::channel::Start`), as the REST server does.
    ///
    /// # Errors
    /// As `Open`.
    pub async fn open_session(
        &self,
        context: &SecurityContext,
        id: SessionId,
    ) -> Result<Arc<SessionLoop>> {
        let procedures = self.procedures();
        let opened = procedures.run(Open::new(context, id)).await;
        let opened = opened.map_err(SessionError::untyped)?;
        // Its channels left out as it started built again, as the REST server has them (issue 463).
        let starting = channel::Start::left_out(id);
        procedures.run(starting).await.map_err(SessionError::untyped)?;
        Ok(opened)
    }

    /// Stops session `id` on behalf of `context` (`session::procedure::Stop`).
    ///
    /// # Errors
    /// As `Stop`.
    pub async fn stop_session(&self, context: &SecurityContext, id: SessionId) -> Result<bool> {
        self.procedures().run(Stop::new(context, id)).await.map_err(SessionError::untyped)
    }

    /// Deletes session `id` on behalf of `context` (`session::procedure::Delete`).
    ///
    /// # Errors
    /// As `session::procedure::delete`.
    pub async fn delete_session(&self, context: &SecurityContext, id: SessionId) -> Result<bool> {
        self.procedures().run(Delete::new(context, id)).await.map_err(SessionError::untyped)
    }

    /// Restores session `id` on behalf of `context` (`session::procedure::Restore`).
    ///
    /// # Errors
    /// As `session::procedure::restore`.
    pub async fn restore_session(
        &self,
        context: &SecurityContext,
        id: SessionId,
    ) -> Result<Session> {
        self.procedures().run(Restore::new(context, id)).await.map_err(SessionError::untyped)
    }

    /// Purges session `id` on behalf of `context` (`session::procedure::Purge`).
    ///
    /// # Errors
    /// As `session::procedure::purge`.
    pub async fn purge_session(&self, context: &SecurityContext, id: SessionId) -> Result<bool> {
        self.procedures().run(Purge::new(context, id)).await.map_err(SessionError::untyped)
    }

    /// Puts session `id` into `project` on behalf of `context`, or into its own with `None`
    /// (`procedure::project::Move`).
    ///
    /// # Errors
    /// As `Move`.
    pub async fn move_session(
        &self,
        context: &SecurityContext,
        id: SessionId,
        project: Option<ProjectId>,
    ) -> Result<()> {
        self.procedures().run(Move::new(context, id, project)).await.map_err(SessionError::untyped)
    }

    /// Attaches `workspace` to session `id` on behalf of `context`, shared as `share` says
    /// (`procedure::workspace::AttachWorkspace`).
    ///
    /// # Errors
    /// As `AttachWorkspace`.
    pub async fn attach_workspace(
        &self,
        context: &SecurityContext,
        id: SessionId,
        workspace: WorkspaceId,
        share: Option<Grant>,
    ) -> Result<()> {
        let attaching = AttachWorkspace::new(context, id, workspace, share);
        self.procedures().run(attaching).await.map_err(SessionError::untyped)
    }

    /// Takes the workspace attached to session `id` away on behalf of `context`
    /// (`procedure::workspace::DetachWorkspace`).
    ///
    /// # Errors
    /// As `DetachWorkspace`.
    pub async fn detach_workspace(&self, context: &SecurityContext, id: SessionId) -> Result<()> {
        let detaching = DetachWorkspace::new(context, id);
        self.procedures().run(detaching).await.map_err(SessionError::untyped)
    }

    /// Takes `participant` into session `id` by their own act, as `TakeIn::joining` does.
    ///
    /// # Errors
    /// As `TakeIn::joining`.
    pub async fn join_session(
        &self,
        context: &SecurityContext,
        id: SessionId,
        participant: ActorId,
        into: Option<ChannelId>,
    ) -> Result<()> {
        let joining = TakeIn::joining(context, id, participant, into);
        self.procedures().run(joining).await.map_err(SessionError::untyped)
    }

    /// Shuts the sessions down as the process ends (`session::procedure::shut_down`).
    pub async fn shut_down_sessions(&self) {
        shut_down(self.procedures()).await;
    }

    /// Starts the sessions interrupted again (`session::procedure::resume_interrupted`).
    pub async fn resume_interrupted_sessions(&self) -> usize {
        resume_interrupted(self).await
    }

    /// Deletes the shared project `id` on behalf of `context` (`project::procedure::Delete`).
    ///
    /// # Errors
    /// As `project::procedure::Delete`.
    pub async fn delete_project(
        &self,
        context: &SecurityContext,
        id: ProjectId,
    ) -> ProjectResult<bool> {
        self.procedures().run(procedure::Delete::new(context, id)).await
    }

    /// Restores the shared project `id` on behalf of `context` (`project::procedure::Restore`).
    ///
    /// # Errors
    /// As `project::procedure::Restore`.
    pub async fn restore_project(
        &self,
        context: &SecurityContext,
        id: ProjectId,
    ) -> ProjectResult<Project> {
        self.procedures().run(procedure::Restore::new(context, id)).await
    }

    /// Purges the shared project `id` on behalf of `context` (`project::procedure::Purge`).
    ///
    /// # Errors
    /// As `project::procedure::Purge`.
    pub async fn purge_project(
        &self,
        context: &SecurityContext,
        id: ProjectId,
    ) -> ProjectResult<bool> {
        self.procedures().run(procedure::Purge::new(context, id)).await
    }

    /// Lifts project `id` into `scope` under `name` on behalf of `context`
    /// (`project::procedure::Lift`).
    ///
    /// # Errors
    /// As `project::procedure::Lift`.
    pub async fn lift_project(
        &self,
        context: &SecurityContext,
        id: ProjectId,
        name: &str,
        scope: Scope,
    ) -> ProjectResult<()> {
        self.procedures().run(procedure::Lift::new(context, id, name, scope)).await
    }
}

/// Creates `session` with its `channels` on behalf of `context`, as a template would build them,
/// and starts it - holding it, and rolling its creation back if it fails, as
/// `procedure::template::Create` does: asked to create it (`CreateSession`) before anything else,
/// its results going to a project of its own, made with it, whatever project it names (issue
/// 467), and the participants the channels name joining them as their founders once it runs, as a
/// template's do (issue 420).
struct Built {
    context: SecurityContext,
    session: Session,
    channels: Vec<Channel>,
}

#[async_trait]
impl Procedure for Built {
    type Plan = ();
    type Output = Arc<SessionLoop>;
    type Error = SessionError;
    type Context = Kernel;

    async fn enumerate(&self, _: &Kernel, locks: &mut Locks<'_>) -> Result<(), Conflict> {
        locks.exclusive(Key::Session(self.session.id))
    }

    async fn carry_out(
        self,
        (): (),
        kernel: &Kernel,
        locks: &Locks<'_>,
        log: &mut CompensationLog,
    ) -> Result<Arc<SessionLoop>, SessionError> {
        let Self { context, mut session, mut channels } = self;
        record_creation(log, &kernel.session_register().kernel()?, session.id);
        let creating = ActionType::create(Session::KIND, &session.security_attributes);
        kernel.access_policy().require(&context, creating, StoreError::PermissionDenied).await?;
        // In a project of its own, made with it.
        session.project = ProjectId::new();
        let founders: Vec<(ChannelId, Vec<Participant>)> = channels
            .iter_mut()
            .map(|channel| (channel.id, mem::take(&mut channel.participants)))
            .collect();
        let session_loop = establish(kernel, &context, session, channels).await?;
        let in_session = SessionAt::Running(Arc::clone(&session_loop));
        for (channel, participants) in founders {
            let channel = session_loop
                .channel(channel)
                .ok_or(SessionError::ChannelNotFound { session: session_loop.id(), channel })?;
            let line = ThreadId::line(channel.id());
            let channel = ChannelAt::Running(channel);
            let into = Some((&channel, HistoryAccess::None, line));
            for participant in participants {
                let founder = participant.actor_id();
                let founding = Entry::Founding;
                take_in(log, kernel, &in_session, &context, locks, founder, founding, into).await?;
            }
        }
        Ok(session_loop)
    }
}
