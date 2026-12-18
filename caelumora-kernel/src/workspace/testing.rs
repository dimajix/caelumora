//! What tests that reach a workspace share: a running session whose channel "main" an agent takes
//! part in, with a workspace attached that its storage gives a shell; and the workspace's files and
//! shell in a channel, as a frontend reaches them.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use crate::command::SHELL_KIND;
use crate::kernel::Kernel;
use crate::session::SessionLoop;
use crate::testing::TestKernel;
use crate::workspace::WorkspaceSpec;
use caelumora_api::workspace::files::{WorkspaceFiles, WorkspaceFilesReader};
use caelumora_api::workspace::shell::Shell;
use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::testing::make_personality;
use caelumora_domain::agent::AgentId;
use caelumora_domain::approval::{ApprovalStrategy, Approver};
use caelumora_domain::channel::{Channel, ChannelId, InternalActor, Participant};
use caelumora_domain::command::default_commands;
use caelumora_domain::component::ComponentDescriptor;
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::config::AppConfig;
use caelumora_domain::config::{BackendConfig, WorkspacesConfig};
use caelumora_domain::scope::Scope;
use caelumora_domain::session::testing::make_session;
use caelumora_domain::session::Session;
use caelumora_domain::user::testing::make_user;
use caelumora_domain::value::name::Name;
use caelumora_domain::workspace::Workspace;
use caelumora_security::SecurityContext;
use caelumora_store::testing::record_users;
use caelumora_store::testing::stored_agent;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;

/// The largest file the workspace takes.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

pub struct WithWorkspace {
    /// Where the storage keeps the workspace's files.
    pub files: TempDir,
    pub session: Arc<SessionLoop>,
    pub agent: AgentId,
    /// The context the agent acts in, as the kernel builds it for the agent, a participant: for the
    /// workspace's owner, on their word - what a test asks the kernel in the agent's name.
    pub context: SecurityContext,
    pub workspace: Workspace,
    /// What it runs on: where skills are made (issue 22).
    pub kernel: Arc<Kernel>,
}

impl WithWorkspace {
    /// Where the workspace's files lie on the host.
    pub fn dir(&self) -> PathBuf {
        self.files.path().join(self.workspace.id.to_string())
    }
}

/// A session of a stored user with the channel "main" of the user and an agent, the workspace
/// "docs" of the user attached, made as the kernel makes a session (`Kernel::create_session`, issue
/// 486) and running, with the commands run in the workspace (`/workspace run`) beside those of
/// every deployment.
pub async fn session_with_workspace() -> WithWorkspace {
    let files = tempfile::tempdir().unwrap();
    let internal = Classification::general(Confidentiality::Internal);
    let storage = BackendConfig::new(
        "local",
        json!({
            "root": files.path(),
            "shell": true,
            "destination": { "level": "internal" },
            "max_file_bytes": MAX_FILE_BYTES,
        }),
    );
    let workspaces = WorkspacesConfig { storage: [("dev".to_string(), storage)].into() };
    // The commands of every deployment, and those run in the workspace (issue 587).
    let mut commands = default_commands();
    commands.component_nodes.push(ComponentDescriptor::new("shell", SHELL_KIND));
    let config = AppConfig { workspaces, commands, ..Default::default() };
    let kernel = TestKernel { config, ..Default::default() }.build();

    let owner = make_user("owner");
    record_users(kernel.entity_stores(), &[&owner]).await;
    let owner = owner.id;
    let as_owner =
        SecurityContext::new(ActorId::User(owner), Default::default(), Default::default());
    let spec = WorkspaceSpec {
        description: Some("Drafts".to_string()),
        classification: internal.clone(),
        ..WorkspaceSpec::new("docs", Scope::UserScope { user_id: owner }, "dev")
    };
    let workspace = kernel.workspace_manager().create(&as_owner, spec).await.unwrap();

    let agent = stored_agent(
        kernel.entity_stores(),
        "Jonathan",
        make_personality("plain"),
        ActorId::User(owner),
    )
    .await;
    let session = make_session("s", owner);
    let mut channel = Channel::build(
        ChannelId::new(),
        session.id,
        ActorId::User(owner),
        Name::new("main").unwrap(),
        Default::default(),
        internal,
        None,
    );
    channel.participants = vec![Participant::User(owner), Participant::Agent(agent.id)];
    channel.internal_actors = vec![InternalActor::Approver(Approver::new(ApprovalStrategy::Any))];
    let session = Session {
        workspace: Some(workspace.id),
        participants: channel.participants.clone(),
        channels: vec![channel.id],
        ..session
    };
    let session = kernel.create_session(&as_owner, session, vec![channel]).await.unwrap();
    let context = SecurityContext::new(
        ActorId::User(owner),
        session.id(),
        session.channels()[0].id(),
    )
    .next(ActorId::Agent(agent.id), ActorId::User(owner), ActorId::User(owner));
    WithWorkspace { files, session, agent: agent.id, context, workspace, kernel }
}

/// The session's workspace and its files in channel `channel` of `session`, to change them, as a
/// frontend reaches them (`WorkspaceController::files_in`): of the session and the channel as the
/// running session holds them.
///
/// # Errors
/// `NotUsableInChannel` where no workspace is attached (`SessionLoop::workspace`) or the channel
/// does not run, else what `files_in` reports.
pub async fn files_in(
    session: &SessionLoop,
    channel: ChannelId,
    ctx: &SecurityContext,
) -> WorkspaceResult<(Workspace, Arc<dyn WorkspaceFiles>)> {
    let workspace = session.workspace()?;
    let (session, channel) = documents_of(session, channel)?;
    workspace.files_in(ctx, &session, &channel).await
}

/// The session's workspace and its files to read in channel `channel` of `session`, as `files_in`
/// reaches its files (`WorkspaceController::reader_in`).
///
/// # Errors
/// As `files_in`.
pub async fn reader_in(
    session: &SessionLoop,
    channel: ChannelId,
    ctx: &SecurityContext,
) -> WorkspaceResult<(Workspace, Arc<dyn WorkspaceFilesReader>)> {
    let workspace = session.workspace()?;
    let (session, channel) = documents_of(session, channel)?;
    workspace.reader_in(ctx, &session, &channel).await
}

/// The session's workspace and its shell as channel `channel` of `session` sees it, as a frontend
/// reaches them (`WorkspaceController::shell_in`).
///
/// # Errors
/// As `files_in`.
pub async fn shell_in(
    session: &SessionLoop,
    channel: ChannelId,
    ctx: &SecurityContext,
) -> WorkspaceResult<(Workspace, Option<Arc<dyn Shell>>)> {
    let workspace = session.workspace()?;
    let (session, channel) = documents_of(session, channel)?;
    workspace.shell_in(ctx, &session, &channel).await
}

/// The session and its channel `channel` as `session` holds them.
///
/// # Errors
/// `NotUsableInChannel` where the channel does not run.
fn documents_of(
    session: &SessionLoop,
    channel: ChannelId,
) -> WorkspaceResult<(Arc<Session>, Arc<Channel>)> {
    let channel = session.channel(channel).ok_or(WorkspaceError::NotUsableInChannel)?;
    Ok((session.session(), channel.channel()))
}
