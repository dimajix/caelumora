//! Artifacts through the whole kernel (issues 271, 23, 316, 328): the plugin joined to the world of
//! the security suite - the ownership policy, recording what it is asked, and alice, bob and carol
//! (`caelumora_kernel::testing`), whose storage of content "kept" lies beside the workspaces'
//! files. The tests of an action that acts in someone's name assert what it asks, as the suite does
//! for the kernel's.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use axum::body::{to_bytes, Body};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{Request, StatusCode};
use axum::response::IntoResponse;
use axum::Router;
use bytes::Bytes;
use caelumora_agent_body::agent_channel::AgentChannel;
use caelumora_agent_internal::testing::InternalAgents;
use caelumora_agent_internal::testing::{
    self as agent_testing, asked_as_a_call_on_the_workspace, asked_for_a_call, calling,
    register_scripted, tool_named, ONCE_MODEL_KIND,
};
use caelumora_agent_internal::tool::{Invocation, ToolError, ToolProvider};
use caelumora_api::content::ByteStream;
use caelumora_api::error::ContentError;
use caelumora_api::error::StorageGone;
use caelumora_api::library::Library;
use caelumora_api::reader::ViewError;
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_artifacts::artifact::{
    Artifact, ArtifactId, ArtifactUpdateEvent, PublicationSnapshot, VersionAccess,
};
use caelumora_artifacts::component::{
    ARTIFACTS_KIND, ARTIFACT_PUBLISH_PRESENTATION, PUBLISH_ARTIFACT,
};
use caelumora_artifacts::extension::ArtifactError;
use caelumora_artifacts::library::ArtifactsLibrary;
use caelumora_artifacts::manager::ArtifactManager;
use caelumora_artifacts::plugin::ArtifactsPlugin;
use caelumora_artifacts::routes::ArtifactRoutes;
use caelumora_artifacts::view::{ArtifactChannelViews, ArtifactProjectViews, ArtifactView};
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::AgentId;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::{Classification, Confidentiality};
use caelumora_domain::config::sections::Sections;
use caelumora_domain::config::{
    AppConfig, AttachmentsConfig, AuthConfig, BackendConfig, ContentConfig,
};
use caelumora_domain::digest;
use caelumora_domain::event::GlobalEvent;
use caelumora_domain::group::{Group, GroupId};
use caelumora_domain::project::Project;
use caelumora_domain::scope::ScopeNotEmpty;
use caelumora_domain::scope::{Holder, Scope};
use caelumora_domain::security::{AclEntry, Grant, Refused, Secured, SecurityAttributes, Subject};
use caelumora_domain::session::SessionId;
use caelumora_domain::store::{StoreError, Stored};
use caelumora_domain::user::UserId;
use caelumora_domain::value::name::ScopedName;
use caelumora_domain::value::text::Description;
use caelumora_domain::workspace::Workspace;
use caelumora_events::bus::{EventSubscription, SubscriptionTopic};
use caelumora_groups::GroupSpec;
use caelumora_kernel::component::testing::{built, descriptor};
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::session::view::ProjectView;
use caelumora_kernel::session::view::{EntityView, Viewer};
use caelumora_kernel::session::{ChannelSpec, SessionError, SessionLoop};
use caelumora_kernel::testing::{lines, permissions, quiet, TestKernel, World};
use caelumora_kernel::workspace::testing::{files_in, reader_in};
use caelumora_projects::ProjectSpec;
use caelumora_rest_server::auth::{Auth, TokenService};
use caelumora_rest_server::error::ApiError;
use caelumora_rest_server::plugin::PluginRoutes;
use caelumora_rest_server::routes::api;
use caelumora_rest_server::state::AppState;
use caelumora_security::{Policies, SecurityContext};
use caelumora_store::testing::ContendedStore;
use caelumora_store::{EntityStore, Persistence};
use caelumora_workspaces::WorkspaceSpec;
use futures::stream;
use futures::StreamExt;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio::time;
use tower::ServiceExt;

/// The plugins of the platform of a world with artifacts: theirs, with their section of
/// `sections`.
fn artifacts(sections: &mut Sections) -> Vec<Arc<dyn caelumora_microkernel::Plugin>> {
    vec![Arc::new(ArtifactsPlugin::configured(sections).expect("the section of artifacts"))]
}

/// The world with artifacts.
async fn world() -> World {
    World::configured(
        artifacts,
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)],
        |_| Ok(()),
        |_| {},
    )
    .await
}

/// The one owner of artifacts of `world`.
fn manager(world: &World) -> Arc<ArtifactManager> {
    Arc::clone(world.kernel.services().get::<ArtifactManager>().expect("a service of the plugin"))
}

/// Gives artifact `id` the access list `acl` on behalf of `ctx`, through its controller, handed on
/// to its versions as `versions` says.
async fn set_access(
    world: &World,
    ctx: &SecurityContext,
    id: ArtifactId,
    acl: Vec<AclEntry>,
    versions: VersionAccess,
) -> Result<(), ArtifactError> {
    manager(world).controller(ctx, id).await?.set_access(ctx, acl, versions).await
}

/// The store of artifacts of `world`, as the plugin has it.
fn store(world: &World) -> Arc<dyn EntityStore<Artifact>> {
    world.entity_store::<Artifact>()
}

fn file(text: &'static str) -> ByteStream {
    Box::pin(stream::iter([Ok(Bytes::from_static(text.as_bytes()))]))
}

/// Waits until `events` has received each of `wanted`, in any order -
/// compared as they are shown, since an event has no equality.
async fn hears<const N: usize>(events: &mut EventSubscription, wanted: [GlobalEvent; N]) {
    let mut missing: Vec<String> = wanted.iter().map(|event| format!("{event:?}")).collect();
    let _ = time::timeout(Duration::from_secs(5), async {
        while !missing.is_empty() {
            let Some(event) = events.recv().await else { break };
            let shown = format!("{event:?}");
            missing.retain(|wanted| *wanted != shown);
        }
    })
    .await;
    assert!(missing.is_empty(), "not heard: {missing:?}");
}

// --- The component --------------------------------------------------------

/// A session of alice's and bob's with alice's agent `helper` and alice's
/// workspace `docs` attached for writing, and the tool of a component
/// configured with `params`.
async fn with_the_tool(
    world: &World,
    params: Value,
) -> (Arc<SessionLoop>, AgentId, Workspace, Arc<dyn ToolProvider>) {
    let alice = World::as_user(world.alice);
    let personality = world.personality("plain", None, &[]).await;
    let helper = world.agent("helper", world.alice, &personality).await;
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[helper], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let tool =
        built::<dyn ToolProvider>(&world.kernel, descriptor("artifacts", ARTIFACTS_KIND, params))
            .await
            .expect("parameters it takes");
    (session, helper, docs, tool)
}

#[tokio::test]
async fn a_file_is_published_as_versions_of_an_artifact_kept_apart_from_the_workspace() {
    let world = world().await;
    let (session, helper, docs, tool) = with_the_tool(&world, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    let dir = world.files.path().join(docs.id.to_string());
    fs::create_dir_all(dir.join("out")).unwrap();
    fs::write(dir.join("out/report.csv"), "a,b").unwrap();

    let (first, asked) = world
        .asked(tool_named(tool.as_ref(), PUBLISH_ARTIFACT).execute(
            &Invocation::by_model(
                &json!({ "path": "out/report.csv", "description": "The figures" }),
            ),
            &turn.view(),
        ))
        .await;
    let first = first.unwrap();
    assert_eq!(
        asked.lines(),
        lines(&[
            // The session read for its project.
            "alice as helper: GetSession(alice's) yes",
            // The workspace's reader handed out (issue 516): the session reached, and the
            // workspace found usable in the channel...
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes",
            "alice as helper: GetWorkspace(alice's) yes",
            "alice as helper: Publish yes",
            "alice as helper: Publish yes",
            // ...then reading the file asks again what using the workspace in the channel asks.
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetChannel(alice's) yes",
            "alice as helper: GetWorkspace(alice's) yes",
            "alice as helper: Publish yes",
            "alice as helper: Publish yes",
            // The publisher handed out, then publishing.
            "alice as helper: GetSession(alice's) yes",
            "alice as helper: GetProject(alice's) yes",
            "alice as helper: CreateArtifact(alice's) yes",
            "alice as helper: CreateArtifact(alice's) yes",
        ]),
        "as its owner: the workspace found and read, then the artifact"
    );
    assert_eq!(
        first.classification.as_ref(),
        Some(&docs.classification),
        "classified as the workspace"
    );
    let first = first.value;
    assert_eq!(
        (
            first["name"].as_str(),
            first["version"].as_u64(),
            first["size"].as_u64(),
            first["description"].as_str()
        ),
        (Some("report.csv"), Some(1), Some(3), Some("The figures"))
    );
    assert_eq!(first["digest"], digest::content(b"a,b").to_string());

    fs::write(dir.join("out/report.csv"), "a,b\n1,2").unwrap();
    let second = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(
            &Invocation::by_model(&json!({ "path": "out/report.csv", "name": "report.csv" })),
            &turn.view(),
        )
        .await
        .unwrap()
        .value;
    assert_eq!(
        (second["artifact"].clone(), second["version"].as_u64()),
        (first["artifact"].clone(), Some(2)),
        "a version of the same artifact"
    );
    let id: ArtifactId = first["artifact"].as_str().unwrap().parse().unwrap();
    let artifact = store(&world).get(&World::system(), id).await.unwrap();
    let project = artifact.project().unwrap().to_string();
    let kept =
        world.files.path().join("content").join("artifacts").join(project).join(id.to_string());
    let content = |number: usize| kept.join(artifact.versions[number - 1].content.to_string());
    assert_eq!(fs::read_to_string(content(1)).unwrap(), "a,b", "the first as it was");
    assert_eq!(fs::read_to_string(content(2)).unwrap(), "a,b\n1,2");
    fs::remove_file(dir.join("out/report.csv")).unwrap();
    assert!(content(2).is_file(), "kept beyond the file");

    let missing = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(&Invocation::by_model(&json!({ "path": "out/report.csv" })), &turn.view())
        .await;
    assert!(matches!(missing, Err(ToolError::InvalidParameter(_))), "{missing:?}");
    let directory = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(&Invocation::by_model(&json!({ "path": "out" })), &turn.view())
        .await;
    assert!(matches!(directory, Err(ToolError::InvalidParameter(_))), "{directory:?}");
    fs::write(dir.join("out/x.csv"), "x").unwrap();
    let long = tool_named(tool.as_ref(), PUBLISH_ARTIFACT)
        .execute(
            &Invocation::by_model(&json!({ "path": "out/x.csv", "name": "x".repeat(101) })),
            &turn.view(),
        )
        .await;
    assert!(
        matches!(long, Err(ToolError::InvalidParameter(_))),
        "a name of at most 100 characters: {long:?}"
    );
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

/// Issue 290: the tool is offered where a file can be published - where
/// the turn may use a workspace in its channel - and not where it may not,
/// saying why.
#[tokio::test]
async fn the_tool_is_offered_where_the_channel_uses_a_workspace() {
    let world = world().await;
    let (session, helper, _, tool) = with_the_tool(&world, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert_eq!(
        tool.offered(&turn.situation()).await.map(|tools| tools.len()),
        Ok(1),
        "offered where it is used"
    );
    drop(turn);

    let alice = World::as_user(world.alice);
    session.channels()[0].controller().set_uses_workspace(&alice, false).await.unwrap();
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert_eq!(
        tool.offered(&turn.situation()).await.map(|tools| tools.len()),
        Err("there is no workspace you can use in this channel".to_string()),
        "not where the channel uses none"
    );
    drop(turn);
    world.kernel.stop_session(&alice, session.id()).await.unwrap();
}

/// Issue 282: without a storage of content the tool is not offered, and says why - asked of the
/// publisher the plugin binds to the work (issue 516), not of the session.
#[tokio::test]
async fn the_tool_is_not_offered_without_a_storage_of_content() {
    let world = World::configured(
        artifacts,
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)],
        |_| Ok(()),
        |config| {
            config.content = Default::default();
        },
    )
    .await;
    let (session, helper, _, tool) = with_the_tool(&world, json!({})).await;
    let mut agent_channel = AgentChannel::default();
    let turn = agent_testing::turn(&session, helper, world.alice, &mut agent_channel);
    assert_eq!(
        tool.offered(&turn.situation()).await.map(|tools| tools.len()),
        Err("no storage of content is configured".to_string())
    );
    drop(turn);
    world.kernel.stop_session(&World::as_user(world.alice), session.id()).await.unwrap();
}

#[tokio::test]
async fn a_publication_is_approved_as_a_change_and_presented_as_one() {
    let world = world().await;
    let tool = |params: Value| {
        built::<dyn ToolProvider>(&world.kernel, descriptor("artifacts", ARTIFACTS_KIND, params))
    };
    let asks = async |mode: Value| {
        tool(json!({ "requires_approval": mode })).await.unwrap().tools()[0]
            .description()
            .requires_approval
    };
    assert!(
        asks(json!(true)).await && asks(json!("unless_read_only")).await,
        "it changes what is kept"
    );
    assert!(!asks(json!(false)).await);
    let unconfigured = tool(json!({})).await.unwrap();
    assert!(unconfigured.tools()[0].description().requires_approval, "unless configured");
    assert_eq!(unconfigured.tools()[0].description().presentation, ARTIFACT_PUBLISH_PRESENTATION);
    assert_eq!(
        tool_named(unconfigured.as_ref(), PUBLISH_ARTIFACT)
            .describe(&json!({ "path": "out/r.csv", "name": "Report.csv" }))
            .unwrap()
            .unwrap(),
        "Publish 'out/r.csv' in the workspace as the artifact 'Report.csv'"
    );
    let refused = tool(json!({ "requires": true })).await.unwrap_err().to_string();
    assert!(refused.contains("requires"), "nor parameters it does not take: {refused}");
}

// --- The plugin -----------------------------------------------------------

/// A storage of content takes no version classified above its
/// `destination` (`require_storable`, issue 282): refused before anything
/// is kept.
/// A kernel over `store` with the plugin and one storage of content, "kept", a local one whose
/// destination is public: what a test of publishing into it needs.
struct Kept {
    /// Where "kept" keeps its files.
    files: TempDir,
    manager: Arc<ArtifactManager>,
    /// A user with a project of her own.
    alice: SecurityContext,
    /// A name in her project's scope.
    name: ScopedName,
}

async fn kept_in(store: Persistence) -> Kept {
    let files = tempfile::tempdir().unwrap();
    let storage = [(
        "kept".to_string(),
        BackendConfig::new(
            "local",
            json!({ "root": files.path(), "destination": { "level": "public" } }),
        ),
    )]
    .into();
    let config = AppConfig { content: ContentConfig { storage }, ..Default::default() };
    let kernel = TestKernel {
        store,
        config,
        platform: Box::new(artifacts),
        libraries: vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)],
        ..Default::default()
    }
    .build();
    let manager = Arc::clone(kernel.services().get::<ArtifactManager>().unwrap());
    let owner = UserId::new();
    let alice = SecurityContext::new(ActorId::User(owner));
    let mut project = Project::new(
        ScopedName::new("report", Scope::UserScope { user_id: owner }).unwrap(),
        ActorId::User(owner),
    );
    kernel.entity_stores().projects.create(&SecurityContext::system(), &mut project).await.unwrap();
    let name = ScopedName::new("r.csv", project.holds()).unwrap();
    Kept { files, manager, alice, name }
}

#[tokio::test]
async fn a_storage_of_content_takes_nothing_above_its_destination() {
    let Kept { files, manager, alice, name } =
        kept_in(Persistence::in_memory(Policies::permitting_all())).await;
    let internal = Classification::general(Confidentiality::Internal);
    let refused = manager
        .publish(
            &alice,
            (SessionId::new(), ChannelId::new()),
            (3, file("a,b")),
            &internal,
            &name,
            None,
        )
        .await;
    assert!(
        matches!(refused, Err(ArtifactError::StorageNotCleared(ref name)) if name == "kept"),
        "{refused:?}"
    );
    assert!(fs::read_dir(files.path()).unwrap().next().is_none(), "nothing kept");
    let public = manager
        .publish(
            &alice,
            (SessionId::new(), ChannelId::new()),
            (3, file("a,b")),
            &Classification::PUBLIC,
            &name,
            None,
        )
        .await;
    assert!(public.is_ok(), "what it may hold it takes: {public:?}");
}

/// New artifacts are kept in the storage of content the section names, or
/// the one there is (issue 282); one it cannot have is said naming
/// `plugins.artifacts.keep_in`.
#[tokio::test]
async fn new_artifacts_go_to_the_storage_the_section_names_or_the_one_there_is() {
    let world = world().await;
    assert!(manager(&world).is_configured(), "kept, the one there is");

    fn built(names: &[&str], section: Value) -> Result<Arc<Kernel>, String> {
        let storage = names
            .iter()
            .map(|name| (name.to_string(), BackendConfig::new("local", json!({ "root": name }))))
            .collect();
        // Attachments kept in the first, so that only the artifacts' choice is asked.
        let attachments = AttachmentsConfig {
            keep_in: names.first().map(|name| name.to_string()),
            ..Default::default()
        };
        let config = AppConfig {
            content: ContentConfig { storage },
            attachments,
            plugins: [("artifacts".to_string(), section)].into(),
            ..Default::default()
        };
        TestKernel {
            config,
            platform: Box::new(artifacts),
            libraries: vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)],
            ..Default::default()
        }
        .try_build()
        .map_err(|e| format!("{e:#}"))
    }
    let configured = |kernel: Arc<Kernel>| {
        kernel.services().get::<ArtifactManager>().is_some_and(|manager| manager.is_configured())
    };
    assert!(!configured(built(&[], json!({})).unwrap()), "no storage unless configured");
    let message = built(&["a", "b"], json!({})).map(|_| ()).expect_err("which one");
    assert!(
        message.contains("plugins.artifacts.keep_in"),
        "which one, among several, must be said: {message}"
    );
    let message = built(&["a", "b"], json!({ "keep_in": "c" })).map(|_| ()).expect_err("none such");
    assert!(
        message.contains("plugins.artifacts.keep_in") && message.contains("'c'"),
        "not one that is not there: {message}"
    );
    assert!(configured(built(&["a", "b"], json!({ "keep_in": "b" })).unwrap()));
}

/// What the API answers for what went wrong with an artifact: its status
/// and its code.
#[tokio::test]
async fn an_artifacts_errors_answer_with_status_and_code() {
    async fn answer(error: ArtifactError) -> (u16, String) {
        let response = ApiError::from(error).into_response();
        let status = response.status().as_u16();
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 1 << 16).await.unwrap())
                .unwrap();
        (status, body["code"].as_str().unwrap_or_default().to_string())
    }
    let refused = Refused { subject: "artifact", action: "UpdateArtifact".to_string() };
    let artifact = ArtifactId::new();
    assert_eq!(
        answer(ArtifactError::NotFound(artifact)).await,
        (404, "artifact_not_found".to_string())
    );
    let gone = StoreError::NotFound { entity: "project", id: "p1".to_string() };
    assert_eq!(
        answer(ArtifactError::Store(gone)).await,
        (404, "project_not_found".to_string()),
        "what is missing of another kind, named by it"
    );
    assert_eq!(
        answer(ArtifactError::VersionNotFound { artifact, version: 2 }).await,
        (404, "version_not_found".to_string())
    );
    assert_eq!(
        answer(ArtifactError::ClassifiedOtherwise("r.csv".to_string())).await,
        (409, "classified_otherwise".to_string())
    );
    assert_eq!(
        answer(ArtifactError::Store(StoreError::PermissionDenied(refused))).await,
        (403, "artifact_forbidden".to_string())
    );
    assert_eq!(
        answer(ArtifactError::Store(StoreError::NameTaken { entity: "artifact" })).await,
        (409, "name_taken".to_string())
    );
    let unavailable = (503, "storage_unavailable".to_string());
    assert_eq!(
        answer(ArtifactError::Content(ContentError::Unavailable("broken".to_string()))).await,
        unavailable,
        "as an attachment's storage, and a workspace's"
    );
    assert_eq!(
        answer(ArtifactError::StorageGone(StorageGone("old".to_string()))).await,
        unavailable,
        "named by what is kept, not by the request"
    );
    assert_eq!(
        answer(ArtifactError::Content(ContentError::TooLarge { limit: 1 })).await,
        (413, "file_too_large".to_string())
    );
    assert_eq!(
        answer(ArtifactError::Content(ContentError::Changed)).await,
        (400, "changed".to_string())
    );
    assert_eq!(answer(ArtifactError::NotJoined).await.0, 500, "nor a kernel without the plugin");
}

/// What publishing failed of, as the artifact tool tells its model (issue 466): what a storage of
/// content reported as everywhere else, a file that changed with what the model can do about it.
#[test]
fn an_artifacts_errors_are_told_the_model_as_a_storages_are() {
    assert!(matches!(
        ToolError::from(ArtifactError::Content(ContentError::TooLarge { limit: 1 })),
        ToolError::InvalidParameter(_)
    ));
    assert!(matches!(
        ToolError::from(ArtifactError::Content(ContentError::Unavailable("broken".to_string()))),
        ToolError::ExecutionFailed(_)
    ));
    let changed = ToolError::from(ArtifactError::Content(ContentError::Changed));
    assert!(
        matches!(&changed, ToolError::InvalidParameter(m) if m.contains("publish it again")),
        "{changed}"
    );
}

// --- The routes -----------------------------------------------------------

/// The API of `world` with the plugin's routes, whose kernel names the user backends.
fn api_of(world: &World) -> Router {
    let auth = Arc::new(Auth {
        tokens: TokenService::new(b"0123456789abcdef0123456789abcdef", &AuthConfig::default())
            .unwrap(),
        users: Arc::clone(world.kernel.user_manager()),
    });
    let state = Arc::new(AppState {
        auth,
        kernel: Arc::clone(&world.kernel),
        compartments: Default::default(),
        shutdown: Default::default(),
    });
    let routes: [Arc<dyn PluginRoutes>; 1] = [Arc::new(ArtifactRoutes)];
    api(state, &routes)
}

/// The cookie `name` is logged in by.
async fn logged_in(api: &Router, name: &str) -> String {
    let login = Request::post("/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(format!(r#"{{"username":"{name}","password":"x"}}"#)))
        .unwrap();
    let response = api.clone().oneshot(login).await.unwrap();
    response
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .unwrap()
        .to_string()
}

/// What `uri` answers whoever is logged in by `cookie`: its status and its
/// body.
async fn get(api: &Router, cookie: &str, uri: &str) -> (StatusCode, Vec<u8>) {
    let response = api
        .clone()
        .oneshot(Request::get(uri).header(COOKIE, cookie).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    (status, to_bytes(response.into_body(), 1 << 20).await.unwrap().to_vec())
}

/// The plugin's routes are served behind the kernel's login, under the paths and in the form the
/// web UI knows: the artifacts of a user, one with where its versions were published, a version's
/// content, and the artifacts of a channel.
#[tokio::test]
async fn the_routes_serve_artifacts_as_the_web_ui_knows_them() {
    let libraries: Vec<Arc<dyn Library>> =
        vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)];
    let anybody_on_the_staff = |config: &mut AppConfig| {
        let params = json!({ "default_roles": ["staff"] });
        config.users.backends = vec![BackendConfig::new("accept_any", params)];
    };
    let world =
        World::configured(artifacts, Vec::new(), libraries, |_| Ok(()), anybody_on_the_staff).await;
    let api = api_of(&world);
    let anonymous =
        api.clone().oneshot(Request::get("/artifacts").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let (_, files) = files_in(&session, main, &alice).await.unwrap();
    let at = WorkspacePath::parse("report.csv").unwrap();
    files.write(&at, file("a,b")).await.unwrap();
    let (artifact, _) =
        publish(&world, &alice, session_id, main, &at, "report.csv", Some("The figures"))
            .await
            .unwrap();

    let cookie = logged_in(&api, "alice").await;
    let (status, body) = get(&api, &cookie, "/artifacts").await;
    let listed: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, listed[0]["id"].clone(), listed[0]["can_change"].clone()),
        (StatusCode::OK, json!(artifact.id), json!(true)),
        "{listed}"
    );
    assert!(
        listed[0]["versions"][0].get("channel_name").is_none(),
        "not where it was published, where artifacts are listed"
    );
    let (_, body) = get(&api, &cookie, &format!("/artifacts/{}", artifact.id)).await;
    let one: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (one["versions"][0]["channel_name"].clone(), one["versions"][0]["description"].clone()),
        (json!("main"), json!("The figures")),
        "{one}"
    );
    let (status, content) =
        get(&api, &cookie, &format!("/artifacts/{}/versions/1/content", artifact.id)).await;
    assert_eq!((status, content), (StatusCode::OK, b"a,b".to_vec()));

    let his = logged_in(&api, "bob").await;
    let (status, body) =
        get(&api, &his, &format!("/sessions/{session_id}/channels/{main}/artifacts")).await;
    let in_channel: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, in_channel[0]["id"].clone(), in_channel[0]["can_change"].clone()),
        (StatusCode::OK, json!(artifact.id), json!(false)),
        "{in_channel}"
    );
    let (status, body) =
        get(&api, &cookie, &format!("/projects/{}/artifacts", session.session().project)).await;
    let in_project: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, in_project[0]["id"].clone(), in_project[0]["project_id"].clone()),
        (StatusCode::OK, json!(artifact.id), json!(session.session().project)),
        "{in_project}"
    );
    let (status, body) = get(&api, &his, &format!("/artifacts/{}", ArtifactId::new())).await;
    let problem: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (status, problem["code"].clone()),
        (StatusCode::NOT_FOUND, json!("artifact_not_found"))
    );
    world.kernel.stop_session(&alice, session_id).await.unwrap();
}

// --- Who may do what (issues 271, 23, 316, the security suite) -------------

/// Publishes the file `at` of the workspace of channel `channel` as a
/// version of the artifact `name`, in `ctx`'s name, as the component
/// `artifacts` does (issue 296): the workspace reached there for reading, the file read, and
/// what was read handed to the `ArtifactManager`, named in the scope of the
/// session's project (issue 467).
async fn publish(
    world: &World,
    ctx: &SecurityContext,
    session: SessionId,
    channel: ChannelId,
    at: &WorkspacePath,
    name: &str,
    description: Option<&str>,
) -> Result<(Artifact, u32), ArtifactError> {
    let running = world.kernel.open_session(&World::system(), session).await.expect("the session");
    let name =
        ScopedName::new(name, Scope::ProjectScope { project_id: running.session().project })?;
    let (workspace, files) =
        reader_in(&running, channel, ctx).await.expect("the workspace, to read");
    let content = files.read(at).await.expect("the file");
    manager(world)
        .publish(ctx, (session, channel), content, &workspace.classification, &name, description)
        .await
}

/// G4 (issue 308): an artifact shared with a team is among the artifacts
/// of its participants while they are participants - with its versions where it was
/// shared with them, without where it was not, since reading a version
/// needs its own list besides the artifact's (issue 316). What was
/// published in a channel is shared with the channel's participants and
/// stays found through it, not among theirs.
#[tokio::test]
async fn an_artifact_shared_with_a_team_is_among_its_members_artifacts() {
    let world = world().await;
    let alice = World::as_user(world.alice);
    let bob = World::as_user(world.bob);
    let carol = World::as_user(world.carol);
    let groups = world.kernel.group_manager();
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let (_, files) = files_in(&session, main, &alice).await.expect("hers to use");
    let at = WorkspacePath::parse("report.md").unwrap();
    files.write(&at, file("final")).await.unwrap();
    let (whole, _) = publish(&world, &alice, session_id, main, &at, "report.md", None)
        .await
        .expect("one to share with its versions");
    let (alone, _) = publish(&world, &alice, session_id, main, &at, "notes.md", None)
        .await
        .expect("one to share without them");
    let listed = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move {
            let mut ids = views
                .entities::<ArtifactView>()
                .await
                .unwrap()
                .iter()
                .map(|a| a.entity().id)
                .collect::<Vec<_>>();
            ids.sort();
            ids
        }
    };
    assert!(listed(&bob).await.is_empty(), "the participants of the channel are not named");

    let project = groups
        .create(&alice, GroupSpec::new("project", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let team = world.kernel.group_manager().controller(&alice, project.id).await.unwrap();
    team.set_members(&alice, vec![world.carol]).await.unwrap();
    let the_team = AclEntry { subject: Subject::Group(project.id), grant: Grant::Read };
    let with_the_team =
        |artifact: &Artifact| [artifact.security_attributes.acl.clone(), vec![the_team]].concat();
    set_access(&world, &alice, whole.id, with_the_team(&whole), VersionAccess::Handed)
        .await
        .expect("shared with the team, with its versions");
    set_access(&world, &alice, alone.id, with_the_team(&alone), VersionAccess::Kept)
        .await
        .expect("shared with the team alone");

    let mut both = vec![whole.id, alone.id];
    both.sort();
    assert_eq!(listed(&carol).await, both, "a member finds both among hers");
    assert_eq!(
        read_version(&world, &carol, whole.id, 1).await,
        Read::Content(5, "final".to_string()),
        "and reads the version of the one shared with its versions"
    );
    assert_eq!(
        read_version(&world, &carol, alone.id, 1).await,
        Read::NoVersion,
        "not that of the other, whose own list does not name the team"
    );
    assert!(listed(&bob).await.is_empty(), "who is not in the team does not");
    team.set_members(&alice, Vec::new()).await.unwrap();
    assert!(listed(&carol).await.is_empty(), "who left it no longer does");
    world.kernel.stop_session(&alice, session_id).await.unwrap();
}

/// The content of an artifact's version, as text.
async fn kept(content: ByteStream) -> String {
    let chunks: Vec<_> = content.collect().await;
    String::from_utf8(chunks.into_iter().flat_map(|chunk| chunk.unwrap().to_vec()).collect())
        .unwrap()
}

/// How reading version `number` of artifact `id` in `ctx`'s name went, as a
/// frontend reads it - through the views (issue 292): its size and text, the
/// artifact not being there for them, or the version not.
#[derive(Debug, PartialEq)]
enum Read {
    Content(u64, String),
    NoArtifact,
    NoVersion,
}

async fn read_version(world: &World, ctx: &SecurityContext, id: ArtifactId, number: u32) -> Read {
    let artifact =
        match world.kernel.views(Viewer::new(ctx.clone())).entity::<ArtifactView>(id).await {
            Ok(artifact) => artifact,
            Err(ViewError::NotFound { entity: "artifact", .. }) => return Read::NoArtifact,
            Err(e) => panic!("{e}"),
        };
    match artifact.content(number).await {
        Ok((size, content)) => Read::Content(size, kept(content).await),
        Err(ArtifactError::VersionNotFound { .. }) => Read::NoVersion,
        Err(e) => panic!("{e}"),
    }
}

/// An artifact (issue 271) is published from the workspace of a channel,
/// in the name of whoever publishes - its owner, who makes it
/// (`CreateArtifact`), or whom its list lets add a version
/// (`WriteArtifact`, issue 23) -, into the scope of its session's project
/// (issue 467). Its owner reads every version; a version is read by the
/// participants of the channel it was published in, by the artifact,
/// wherever they act; only its owner shares it; and what lies in a
/// session's own project goes with the session, its content too.
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn an_artifact_is_published_in_a_channel_for_its_publisher_and_read_by_who_reads_the_channel()
{
    let world = world().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let in_main = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move { views.channel(session_id, main).await.unwrap() }
    };
    let (_, files) = files_in(&session, main, &alice).await.expect("hers to use");
    let at = WorkspacePath::parse("out/report.csv").unwrap();
    files.write(&at, file("a,b")).await.unwrap();

    let (published, asked) = world
        .asked(publish(&world, &alice, session_id, main, &at, "report.csv", Some("The figures")))
        .await;
    let asked = asked.lines();
    let (artifact, first) = published.expect("published");
    let own = session.session().project;
    assert_eq!(
        (first, &artifact.name.scope, artifact.owner()),
        (1, &Scope::ProjectScope { project_id: own }, Some(world.alice)),
        "in its session's own project"
    );
    assert!(
        asked.contains(&"alice: GetProject(alice's) yes".to_string())
            && asked.contains(&"alice: CreateArtifact(alice's) yes".to_string()),
        "the project reached, the artifact made, in her name: {asked:?}"
    );
    let members =
        AclEntry { subject: Subject::Group(GroupId::of_project(own)), grant: Grant::Read };
    assert!(
        artifact.security_attributes.acl.contains(&members)
            && !artifact.versions[0].acl.contains(&members),
        "the project's members read the artifact, not the version"
    );
    files.write(&at, file("a,b\n1,2")).await.unwrap();
    let (published, asked) =
        world.asked(publish(&world, &alice, session_id, main, &at, "report.csv", None)).await;
    let asked = asked.lines();
    assert_eq!(published.expect("a second version").1, 2);
    let adding = asked.iter().filter(|line| *line == "alice: WriteArtifact(alice's) yes");
    assert_eq!(adding.count(), 2, "added to as hers, asked ahead and again: {asked:?}");

    assert_eq!(
        read_version(&world, &alice, artifact.id, 1).await,
        Read::Content(3, "a,b".to_string()),
        "its owner reads every version, as it was then"
    );
    assert_eq!(
        read_version(&world, &bob, artifact.id, 2).await,
        Read::Content(7, "a,b\n1,2".to_string()),
        "a member of the channel reads what was published there"
    );
    assert_eq!(read_version(&world, &bob, artifact.id, 3).await, Read::NoVersion);
    assert_eq!(
        read_version(&world, &World::as_user(world.carol), artifact.id, 1).await,
        Read::NoArtifact,
        "nobody else, who learns nothing"
    );
    let (found, asked) = world.asked(store(&world).get(&bob, artifact.id)).await;
    let asked = asked.lines();
    assert!(found.is_ok(), "the store finds it in his name, by its list, which publishing gave the channel's members (issue 316)");
    assert_eq!(
        asked.first().map(String::as_str),
        Some("bob: GetArtifact(alice's) yes"),
        "asked in his name: {asked:?}"
    );
    assert!(
        store(&world).get(&World::as_user(world.carol), artifact.id).await.is_err(),
        "not in carol's"
    );

    assert!(in_main(&bob).await.workspace().await.unwrap().is_some(), "bob uses it too");
    let refused = publish(&world, &bob, session_id, main, &at, "report.csv", None).await;
    assert!(
        matches!(refused, Err(ArtifactError::Store(StoreError::PermissionDenied(_)))),
        "nor adds to alice's artifact of that name: {refused:?}"
    );
    let listed = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move {
            views
                .entities::<ArtifactView>()
                .await
                .unwrap()
                .iter()
                .map(|a| a.entity().id)
                .collect::<Vec<_>>()
        }
    };
    let in_channel = in_main(&bob)
        .await
        .artifacts()
        .await
        .unwrap()
        .iter()
        .map(|a| a.entity().id)
        .collect::<Vec<_>>();
    assert_eq!(in_channel, [artifact.id], "a member finds what was published in the channel there");
    assert!(
        listed(&bob).await.is_empty(),
        "not among his own (issue 293): it was shared with the channel, not with him"
    );
    assert_eq!(listed(&alice).await, [artifact.id], "among its owner's");
    let writers = SecurityAttributes {
        owner_id: ActorId::User(world.alice),
        acl: artifact.security_attributes.acl.clone(),
    }
    .granting(Subject::Actor(ActorId::User(world.bob)), Grant::Write)
    .acl;
    let refused =
        set_access(&world, &bob, artifact.id, writers.clone(), VersionAccess::Handed).await;
    assert!(
        matches!(refused, Err(ArtifactError::Store(StoreError::PermissionDenied(_)))),
        "nor shares it - refused, since he reads it (issue 316): {refused:?}"
    );
    set_access(&world, &alice, artifact.id, writers, VersionAccess::Handed)
        .await
        .expect("its owner shares it");
    assert_eq!(listed(&bob).await, [artifact.id], "shared with him by name, it is among his");
    let (added, third) = publish(&world, &bob, session_id, main, &at, "report.csv", None)
        .await
        .expect("whom it is shared with to write adds a version");
    assert_eq!((third, added.owner()), (3, Some(world.alice)), "hers still");
    let (draft, _) =
        publish(&world, &alice, session_id, main, &at, "draft.csv", None).await.unwrap();

    world.kernel.stop_session(&alice, session_id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session_id).await.unwrap());
    // Not restored into its own project while the session is deleted (issue 458).
    let refused = manager(&world).restore(&alice, draft.id).await;
    assert!(matches!(refused, Err(ArtifactError::NotFound(_))), "{refused:?}");
    assert!(world.kernel.purge_session(&World::system(), session_id).await.unwrap());
    let project = artifact.project().unwrap().to_string();
    let content = world.files.path().join("content").join("artifacts").join(project);
    for gone in [artifact.id, draft.id] {
        assert!(
            store(&world).get_deleted(&World::system(), gone).await.is_err(),
            "what lay in its own project went with the session"
        );
        assert!(!content.join(gone.to_string()).exists(), "its content too");
    }
}

/// A session of alice's with her workspace attached for writing and a file
/// in it, and an artifact published from it in its channel "main" by each
/// of alice and bob - each his publisher's (issue 271), in the session's
/// scope.
async fn session_with_artifacts(world: &World) -> (Arc<SessionLoop>, Artifact, Artifact) {
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let (_, files) = files_in(&session, main, &alice).await.unwrap();
    let at = WorkspacePath::parse("out/report.csv").unwrap();
    files.write(&at, file("a,b")).await.unwrap();
    let (hers, _) = publish(world, &alice, session_id, main, &at, "hers.csv", None).await.unwrap();
    let (his, _) = publish(world, &bob, session_id, main, &at, "his.csv", None).await.unwrap();
    assert_eq!((hers.owner(), his.owner()), (Some(world.alice), Some(world.bob)));
    (session, hers, his)
}

/// Issue 320: what lies in a session's scope goes with it in the name of
/// whoever deletes it, as far as they may. An artifact another participant
/// published in the session is his: deleting the session deletes hers - in
/// its own project (issue 467) -, in her name, and keeps the session,
/// telling her what is left - until he deletes his.
#[tokio::test]
async fn an_artifact_goes_with_its_session_only_as_far_as_whoever_deletes_it_may() {
    let world = world().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let (session, hers, his) = session_with_artifacts(&world).await;
    let session_id = session.id();
    // Read by her by name, not only by the groups of the session's participants, which go with
    // its mark before what lies in its scope is gone through (issue 639).
    let to_her =
        AclEntry { subject: Subject::Actor(ActorId::User(world.alice)), grant: Grant::Read };
    let acl = [his.security_attributes.acl.clone(), vec![to_her]].concat();
    set_access(&world, &bob, his.id, acl, VersionAccess::Handed).await.expect("his to share");

    let (refused, asked) = world.asked(world.kernel.delete_session(&alice, session_id)).await;
    let refused = refused.expect_err("bob's artifact is left");
    assert!(
        matches!(
            refused.downcast_ref::<SessionError>(),
            Some(SessionError::ScopeNotEmpty(ScopeNotEmpty { left, .. }))
                if *left == [(Artifact::KIND, 1)]
        ),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("1 artifact") && !refused.to_string().contains("his.csv"),
        "what is left, by kind, not by name: {refused}"
    );
    // Each artifact deleted in her name: bob's she reads, as he shared it with her, but may not
    // delete.
    assert_eq!(
        asked.permissions(),
        permissions(&[
            "alice: DeleteSession(alice's) yes",
            "alice: DeleteArtifact(bob's) no",
            "alice: DeleteArtifact(alice's) yes",
        ]),
        "asked in her name, who reads bob's but may not delete it"
    );
    assert!(
        world.kernel.entity_stores().sessions.get(&alice, session_id).await.is_ok(),
        "the session is kept"
    );
    assert!(
        world.kernel.views(Viewer::new(alice.clone())).session(session_id).await.is_ok(),
        "and runs on"
    );
    assert!(store(&world).get(&bob, his.id).await.is_ok(), "bob's artifact stays");
    let removal =
        store(&world).get_deleted(&World::system(), hers.id).await.expect("hers went").removal;
    assert_eq!(removal.by, ActorId::User(world.alice), "in her name");

    assert!(manager(&world).delete(&bob, his.id).await.expect("bob deletes his"));
    // What was deleted is listed to its owner alone, among the artifacts listed to them (issue
    // 640): not to whom it was shared with by name.
    let deleted = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move {
            views.deleted::<ArtifactView>().await.unwrap().iter().map(|d| d.id).collect::<Vec<_>>()
        }
    };
    let hers_deleted = deleted(&alice).await;
    let his_deleted = deleted(&bob).await;
    assert!(hers_deleted.contains(&hers.id) && !hers_deleted.contains(&his.id), "{hers_deleted:?}");
    assert!(his_deleted.contains(&his.id) && !his_deleted.contains(&hers.id), "{his_deleted:?}");
    assert!(world
        .kernel
        .delete_session(&alice, session_id)
        .await
        .expect("nothing of anybody else's is left"));
}

/// Issue 320: what went with a session comes back with it in the name of
/// whoever restores it, as far as they may; the session comes back all the
/// same, and what they may not restore stays deleted for its owner to
/// restore.
#[tokio::test]
async fn an_artifact_comes_back_with_its_session_as_far_as_whoever_restores_it_may() {
    let world = world().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let (session, hers, his) = session_with_artifacts(&world).await;
    let session_id = session.id();
    assert!(world
        .kernel
        .delete_session(&World::system(), session_id)
        .await
        .expect("the system's to delete, all of it"));

    let (restored, asked) = world.asked(world.kernel.restore_session(&alice, session_id)).await;
    let asked = asked.lines();
    restored.expect("restored all the same");
    assert!(
        asked.contains(&"alice: ReadDeletedArtifact(bob's) no".to_string()),
        "asked in her name: {asked:?}"
    );
    assert!(store(&world).get(&alice, hers.id).await.is_ok(), "hers comes back with it");
    assert!(
        store(&world).get_deleted(&World::system(), his.id).await.is_ok(),
        "bob's stays deleted: not hers to restore"
    );
    manager(&world).restore(&bob, his.id).await.expect("bob restores his");
}

/// Issue 319: what is said of an artifact as a whole reaches whoever reads
/// it, however it went or came back - here with its session, to a participant of
/// the channel a version was published in, whom publishing let read it
/// (issue 316). And the groups of the participants, deleted
/// and restored with the session, are announced as a team is.
#[tokio::test]
async fn what_goes_and_comes_back_with_a_session_is_announced_to_whoever_reads_it() {
    let world = world().await;
    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let (_, files) = files_in(&session, main, &alice).await.unwrap();
    let at = WorkspacePath::parse("out/report.csv").unwrap();
    files.write(&at, file("a,b")).await.unwrap();
    let (artifact, _) =
        publish(&world, &alice, session_id, main, &at, "report.csv", None).await.unwrap();
    let id = artifact.id;
    let (of_session, of_channel) = (GroupId::of_session(session_id), GroupId::of_channel(main));
    let of_project = GroupId::of_project(session.session().project);
    let read_by = |group| AclEntry { subject: Subject::Group(group), grant: Grant::Read };
    assert_eq!(
        artifact.security_attributes.acl,
        [read_by(of_channel), read_by(of_project)],
        "bob reads it as a member of the channel"
    );

    let mut bobs =
        world.kernel.event_bus().subscribe(World::as_user(world.bob), vec![SubscriptionTopic::All]);
    world.kernel.stop_session(&alice, session_id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session_id).await.unwrap());
    hears(
        &mut bobs,
        [
            GlobalEvent::deleted::<Artifact>(&id),
            GlobalEvent::deleted::<Group>(&of_session),
            GlobalEvent::deleted::<Group>(&of_channel),
        ],
    )
    .await;

    world.kernel.restore_session(&alice, session_id).await.unwrap();
    hears(
        &mut bobs,
        [
            GlobalEvent::restored::<Artifact>(&id),
            GlobalEvent::restored::<Group>(&of_session),
            GlobalEvent::restored::<Group>(&of_channel),
        ],
    )
    .await;
}

/// Issues 23, 316: a version is read by the participants of the channel it was
/// published in, of those who read the artifact - publishing lets them read
/// it -, so drafts published where alice works alone reach nobody who
/// reads the version she published to the team, nor does what she said of
/// them, nor what is announced of them (`Artifact::part_announced`).
#[tokio::test]
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
async fn drafts_of_an_artifact_stay_with_the_channel_they_were_published_in() {
    let world = world().await;
    let (alice, bob) = (World::as_user(world.alice), World::as_user(world.bob));
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let drafts = session
        .create_channel(&alice, ChannelSpec { components: quiet(), ..ChannelSpec::new("drafts") })
        .await
        .expect("hers alone")
        .id();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let write_in = |channel, text| {
        let (alice, session) = (&alice, &session);
        async move {
            let (_, files) = files_in(session, channel, alice).await.expect("hers to use");
            files.write(&WorkspacePath::parse("report.md").unwrap(), file(text)).await.unwrap();
        }
    };
    let at = WorkspacePath::parse("report.md").unwrap();
    let mut bobs = world.kernel.event_bus().subscribe(bob.clone(), vec![SubscriptionTopic::All]);
    write_in(drafts, "rough").await;
    let (artifact, _) =
        publish(&world, &alice, session_id, drafts, &at, "report.md", Some("Still wrong about Q3"))
            .await
            .expect("a draft");
    write_in(main, "final").await;
    let (_, final_one) =
        publish(&world, &alice, session_id, main, &at, "report.md", Some("The report"))
            .await
            .expect("the final one");
    assert_eq!(final_one, 2);
    let about_artifacts = |events: Vec<GlobalEvent>| -> Vec<String> {
        let about = events.into_iter().filter(|event| event.kind == Artifact::KIND);
        about.map(|event| format!("{event:?}")).collect()
    };
    let published =
        GlobalEvent::updated::<Artifact>(&artifact.id, &ArtifactUpdateEvent::VersionPublished(2));
    assert_eq!(
        about_artifacts(bobs.drain().await),
        [format!("{published:?}")],
        "the final one published, not the draft made"
    );

    let his = world
        .kernel
        .views(Viewer::new(bob.clone()))
        .entity::<ArtifactView>(artifact.id)
        .await
        .expect("bob reads what reached the team")
        .snapshot_with_publications()
        .await;
    assert_eq!(
        his.artifact.versions.iter().map(|v| v.number).collect::<Vec<_>>(),
        [2],
        "the final one alone"
    );
    assert_eq!(
        his.artifact.versions[0].description.as_ref().map(|d| d.to_string()),
        Some("The report".to_string())
    );
    assert!(
        his.artifact.description.is_none()
            && his.access.is_empty()
            && his.version_access.is_empty(),
        "nothing said of the draft, nor whom it reaches"
    );
    let where_published = |publication: &PublicationSnapshot| {
        (publication.channel_name.clone(), publication.published_by.clone())
    };
    assert_eq!(
        his.publications.values().map(where_published).collect::<Vec<_>>(),
        [("main".to_string(), Some("alice".to_string()))],
        "where it was published and by whom, as a member of the channel"
    );
    assert_eq!(read_version(&world, &bob, artifact.id, 1).await, Read::NoVersion, "not the draft");
    assert_eq!(
        read_version(&world, &bob, artifact.id, 2).await,
        Read::Content(5, "final".to_string()),
        "the final one"
    );

    let hers = world
        .kernel
        .views(Viewer::new(alice.clone()))
        .entity::<ArtifactView>(artifact.id)
        .await
        .unwrap()
        .snapshot_with_publications()
        .await;
    assert_eq!(hers.artifact.versions.len(), 2, "its owner reads both");
    let names: Vec<Option<String>> =
        hers.version_access.values().map(|access| access[0].name.clone()).collect();
    assert_eq!(
        names,
        [Some("drafts".to_string()), Some("main".to_string())],
        "and sees where each reaches"
    );
    assert_eq!(
        hers.publications.values().map(|p| p.channel_name.clone()).collect::<Vec<_>>(),
        ["drafts", "main"],
        "and where each was published"
    );

    // Shared by name with carol, who takes part in neither channel: she
    // reads both, and learns nothing of where they were published.
    let carol = World::as_user(world.carol);
    let shared = [
        hers.artifact.security_attributes.acl.clone(),
        vec![AclEntry { subject: Subject::Actor(ActorId::User(world.carol)), grant: Grant::Read }],
    ]
    .concat();
    set_access(&world, &alice, artifact.id, shared, VersionAccess::Handed).await.unwrap();
    let theirs = world
        .kernel
        .views(Viewer::new(carol.clone()))
        .entity::<ArtifactView>(artifact.id)
        .await
        .expect("shared with carol")
        .snapshot_with_publications()
        .await;
    assert_eq!(theirs.artifact.versions.len(), 2, "carol reads both");
    assert!(theirs.publications.is_empty(), "but not where they were published, nor by whom");

    // Another draft: bob, who reads the artifact now, hears nothing of a version he does not read.
    bobs.drain().await;
    write_in(drafts, "rougher").await;
    publish(&world, &alice, session_id, drafts, &at, "report.md", None)
        .await
        .expect("another draft");
    assert_eq!(about_artifacts(bobs.drain().await), Vec::<String>::new(), "not the draft");
    world.kernel.stop_session(&alice, session_id).await.unwrap();
}

/// An artifact of a lifted project (issues 347, 467) outlives the session
/// it was published in, and names the channel, in its list and in its
/// version's, until the session is purged: then the entries go as the
/// artifact is next stored, since they name nobody; the project's members
/// read it still.
#[tokio::test]
async fn an_artifact_of_a_lifted_project_drops_its_channel_once_the_session_is_purged() {
    let world = world().await;
    let alice = World::as_user(world.alice);
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    let session_id = session.id();
    let main = session.channels()[0].id();
    let (_, files) = files_in(&session, main, &alice).await.expect("hers to use");
    let at = WorkspacePath::parse("report.md").unwrap();
    files.write(&at, file("final")).await.unwrap();
    let (artifact, _) =
        publish(&world, &alice, session_id, main, &at, "report.md", None).await.unwrap();
    let project = session.session().project;
    let mine = Scope::UserScope { user_id: world.alice };
    world.kernel.lift_project(&alice, project, "reports", mine).await.expect("kept as hers");
    let read_by = |group| AclEntry { subject: Subject::Group(group), grant: Grant::Read };
    let channel = read_by(GroupId::of_channel(main));
    let members = read_by(GroupId::of_project(project));
    assert_eq!(
        (artifact.security_attributes.acl.as_slice(), artifact.versions[0].acl.as_slice()),
        ([channel, members].as_slice(), [channel].as_slice()),
        "read by the channel's members, and the project's"
    );

    world.kernel.stop_session(&alice, session_id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session_id).await.unwrap());
    assert!(world.kernel.purge_session(&World::system(), session_id).await.unwrap());
    let mut alices =
        world.kernel.event_bus().subscribe(alice.clone(), vec![SubscriptionTopic::All]);
    let artifacts = manager(&world);
    let controller = artifacts.controller(&alice, artifact.id).await.expect("still hers");
    controller.set_description(&alice, Some("The report")).await.expect("in the lifted project");
    let described = store(&world).get(&World::system(), artifact.id).await.unwrap();
    let description = Description::new("The report").unwrap();
    hears(&mut alices, [GlobalEvent::described::<Artifact>(&artifact.id, Some(&description))])
        .await;
    assert_eq!(
        (described.security_attributes.acl.as_slice(), described.versions[0].acl.as_slice()),
        ([members].as_slice(), [].as_slice()),
        "the channel's entries go as it is stored: {described:?}"
    );
}

/// Issue 467: what is published in a session that lies in a shared project lies in the project
/// and outlives the session. A member of the project who took part in none of its channels finds
/// the artifact through the project, and reads no version: those are the channels'; a member who
/// took part in the channel reads the version published there.
#[tokio::test]
async fn an_artifact_of_a_shared_project_outlives_the_session_it_was_published_in() {
    let world = world().await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));
    let project = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("report", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    world
        .kernel
        .project_manager()
        .controller(&alice, project.id)
        .await
        .unwrap()
        .set_members(&alice, vec![world.bob, world.carol])
        .await
        .unwrap();
    let docs = world
        .kernel
        .workspace_manager()
        .create(
            &alice,
            WorkspaceSpec::new("docs", Scope::UserScope { user_id: world.alice }, "main"),
        )
        .await
        .unwrap();
    let session = world.shared_session(&[], &[]).await;
    world.kernel.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
    world.kernel.move_session(&alice, session.id(), Some(project.id)).await.unwrap();
    let (session_id, main) = (session.id(), session.channels()[0].id());
    let (_, files) = files_in(&session, main, &alice).await.unwrap();
    let at = WorkspacePath::parse("report.md").unwrap();
    files.write(&at, file("final")).await.unwrap();
    let (artifact, _) =
        publish(&world, &alice, session_id, main, &at, "report.md", None).await.unwrap();
    assert_eq!(artifact.project(), Some(project.id), "in the shared project");

    let in_project = |ctx: &SecurityContext| {
        let views = world.kernel.views(Viewer::new(ctx.clone()));
        async move { views.entity::<ProjectView>(project.id).await.unwrap().artifacts().await.unwrap() }
    };
    let hers = in_project(&carol).await;
    assert_eq!(
        hers.iter().map(|a| a.entity().id).collect::<Vec<_>>(),
        [artifact.id],
        "a member finds it through the project"
    );
    assert!(
        hers[0].entity().versions.is_empty(),
        "but reads no version of a channel she was not in"
    );
    assert_eq!(read_version(&world, &carol, artifact.id, 1).await, Read::NoVersion);
    let his = in_project(&World::as_user(world.bob)).await;
    assert_eq!(
        his[0].entity().versions.iter().map(|v| v.number).collect::<Vec<_>>(),
        [1],
        "a member who took part reads the version of his channel"
    );

    world.kernel.stop_session(&alice, session_id).await.unwrap();
    assert!(world.kernel.delete_session(&alice, session_id).await.unwrap());
    assert!(world.kernel.purge_session(&World::system(), session_id).await.unwrap());
    assert!(store(&world).get(&alice, artifact.id).await.is_ok(), "it outlives the session");
    assert_eq!(
        read_version(&world, &alice, artifact.id, 1).await,
        Read::Content(5, "final".to_string()),
        "with its content"
    );
    assert_eq!(in_project(&alice).await.len(), 1, "found through the project still");
}

/// Issue 467: an artifact is published into a project its publisher reads - asked in their name -,
/// and under a name in a project's scope alone, which the caller vouches for.
#[tokio::test]
async fn publishing_into_a_project_needs_reading_it() {
    let world = world().await;
    let alice = World::as_user(world.alice);
    let carols = world
        .kernel
        .project_manager()
        .create(
            &World::as_user(world.carol),
            ProjectSpec::new("hers", Scope::UserScope { user_id: world.carol }),
        )
        .await
        .unwrap();
    let internal = Classification::general(Confidentiality::Internal);
    let channel = (SessionId::new(), ChannelId::new());
    let into = |scope: Scope| ScopedName::new("r.csv", scope).unwrap();
    let (refused, asked) = world
        .asked(manager(&world).publish(
            &alice,
            channel,
            (3, file("a,b")),
            &internal,
            &into(carols.holds()),
            None,
        ))
        .await;
    assert!(
        matches!(refused, Err(ArtifactError::Store(StoreError::NotFound { .. }))),
        "not into a project she does not read: {refused:?}"
    );
    assert_eq!(
        asked.permissions(),
        permissions(&["alice: GetProject(carol's) no"]),
        "asked in her name, nothing else"
    );
    let refused = manager(&world)
        .publish(
            &alice,
            channel,
            (3, file("a,b")),
            &internal,
            &into(Scope::SessionScope { session_id: channel.0 }),
            None,
        )
        .await;
    assert!(
        matches!(refused, Err(ArtifactError::InvalidScope)),
        "nor anywhere but in a project: {refused:?}"
    );
}

/// Issue 677: an artifact's controller is handed out only to whom reaches the artifact, and what
/// it writes is asked by the store as it is stored - a change of its list reached once more before
/// that.
#[tokio::test]
async fn an_artifact_is_written_by_its_controller_for_whom_reaches_it() {
    let world = world().await;
    let (alice, carol) = (World::as_user(world.alice), World::as_user(world.carol));
    let hers = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("hers", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let internal = Classification::general(Confidentiality::Internal);
    let name = ScopedName::new("r.csv", hers.holds()).unwrap();
    let channel = (SessionId::new(), ChannelId::new());
    let (artifact, _) = manager(&world)
        .publish(&alice, channel, (3, file("a,b")), &internal, &name, None)
        .await
        .expect("into her project");

    let refused = manager(&world).controller(&carol, artifact.id).await.err();
    assert!(
        matches!(refused, Some(ArtifactError::NotFound(id)) if id == artifact.id),
        "not handed out to who does not reach it: {refused:?}"
    );
    let reached = [
        "alice: GetArtifact(alice's) yes".to_string(),
        "alice: Cleared(alice) internal".to_string(),
    ];
    let reached_and_updated = [
        reached.as_slice(),
        reached.as_slice(),
        &["alice: UpdateArtifact(alice's) yes".to_string()],
    ]
    .concat();
    let (described, asked) = world
        .asked(async {
            let controller = manager(&world).controller(&alice, artifact.id).await?;
            controller.set_description(&alice, Some("The figures")).await
        })
        .await;
    described.expect("hers to describe");
    assert_eq!(
        asked.lines(),
        reached_and_updated,
        "reached as handed out and as it is stored, then her own act"
    );
    let to_carol =
        AclEntry { subject: Subject::Actor(ActorId::User(world.carol)), grant: Grant::Read };
    let stored = store(&world).get(&World::system(), artifact.id).await.unwrap();
    let acl = [stored.security_attributes.acl, vec![to_carol]].concat();
    let (shared, asked) =
        world.asked(set_access(&world, &alice, artifact.id, acl, VersionAccess::Kept)).await;
    shared.expect("hers to share");
    let updated = ["alice: UpdateArtifact(alice's) yes".to_string()];
    let asked_ahead = [reached.as_slice(), &reached, &updated, &reached, &updated].concat();
    assert_eq!(
        asked.lines(),
        asked_ahead,
        "shared alike, naming no group anew, but reached and her own act asked ahead too (issue 677)"
    );
}

/// A change of an artifact drops the entries naming a group that is gone from each of its lists:
/// its own and its versions'.
#[tokio::test]
async fn a_change_drops_a_gone_group_from_the_versions_too() {
    let world = world().await;
    let alice = World::as_user(world.alice);
    let hers = world
        .kernel
        .project_manager()
        .create(&alice, ProjectSpec::new("hers", Scope::UserScope { user_id: world.alice }))
        .await
        .unwrap();
    let internal = Classification::general(Confidentiality::Internal);
    let name = ScopedName::new("r.csv", hers.holds()).unwrap();
    let channel = (SessionId::new(), ChannelId::new());
    let (artifact, _) = manager(&world)
        .publish(&alice, channel, (3, file("a,b")), &internal, &name, None)
        .await
        .expect("into her project");
    let gone = AclEntry { subject: Subject::Group(GroupId::new()), grant: Grant::Read };
    let system = World::system();
    let mut named = store(&world).get(&system, artifact.id).await.unwrap();
    named.security_attributes.acl.push(gone);
    named.versions[0].acl.push(gone);
    store(&world).update(&system, &mut named).await.unwrap();

    let controller = manager(&world).controller(&alice, artifact.id).await.unwrap();
    controller.set_description(&alice, Some("The figures")).await.expect("hers to describe");

    let changed = store(&world).get(&system, artifact.id).await.unwrap();
    assert!(!changed.security_attributes.acl.contains(&gone), "gone from its own list");
    assert!(!changed.versions[0].acl.contains(&gone), "and from its version's");
}

/// An agent's publication of an artifact (issue 271) asks what a call on
/// the workspace asks, and makes the artifact its owner's - asked in the
/// same context, `CreateArtifact` for alice.
#[tokio::test]
async fn an_agents_artifact_is_published_for_its_owner() {
    let call = calling(PUBLISH_ARTIFACT, json!({ "path": "notes/a.md" }));
    let world = World::configured(
        artifacts,
        Vec::new(),
        vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)],
        |registry| register_scripted(registry, ONCE_MODEL_KIND, vec![call]),
        |_| {},
    )
    .await;
    let kept = |files: &Path, _: &Path| {
        fs::read_dir(files.join("content").join("artifacts"))
            .is_ok_and(|mut entries| entries.next().is_some())
    };
    let asked = asked_for_a_call(&world, ARTIFACTS_KIND, &["notes/a.md"], kept, world.alice).await;
    asked_as_a_call_on_the_workspace(&asked);
    assert!(
        asked
            .lines()
            .contains(&"alice as helper, asked by bob: CreateArtifact(alice's) yes".to_string()),
        "its owner's: {asked:?}"
    );
}

/// Every file under `root`, by its content.
fn files_under(root: &Path) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(fs::read(&path).unwrap());
        }
    }
    found
}

/// Issue 492: a version published while another was written is added once more, numbered after
/// it, and each keeps its content under a key of its own.
#[tokio::test]
async fn a_version_published_meanwhile_is_numbered_after_what_was_published() {
    let (store, refusals) = ContendedStore::stores(Artifact::KIND);
    let Kept { files, manager, alice, name } = kept_in(store).await;
    let at = (SessionId::new(), ChannelId::new());
    let public = Classification::PUBLIC;
    let publish = |content: &'static str| {
        manager.publish(&alice, at, (content.len() as u64, file(content)), &public, &name, None)
    };
    let (_, first) = publish("a,b").await.expect("published");
    assert_eq!(first, 1);

    refusals.store(1, Ordering::SeqCst);
    let (artifact, second) = publish("c,d,e").await.expect("added once more");
    assert_eq!(second, 2, "numbered after what was published meanwhile");
    assert_eq!(refusals.load(Ordering::SeqCst), 0, "refused once");
    assert_ne!(
        artifact.versions[0].content, artifact.versions[1].content,
        "each under its own key"
    );
    let mut kept = files_under(files.path());
    kept.sort();
    assert_eq!(kept, [b"a,b".to_vec(), b"c,d,e".to_vec()], "both kept");
}

/// A first version whose document cannot be stored leaves no content, wherever it was kept.
#[tokio::test]
async fn a_first_version_whose_document_is_refused_leaves_no_content() {
    let (store, refusals) = ContendedStore::stores(Artifact::KIND);
    let Kept { files, manager, alice, name } = kept_in(store).await;
    refusals.store(1, Ordering::SeqCst);

    let refused = manager
        .publish(
            &alice,
            (SessionId::new(), ChannelId::new()),
            (3, file("a,b")),
            &Classification::PUBLIC,
            &name,
            None,
        )
        .await;

    assert!(matches!(refused, Err(ArtifactError::Store(_))), "{refused:?}");
    assert_eq!(refusals.load(Ordering::SeqCst), 0, "the document was refused");
    assert!(files_under(files.path()).is_empty(), "and what was kept for it is gone");
}

/// Issue 492: an artifact's purge is begun before its content goes, so that one that fails between
/// is restored by nobody and finished by the next purge.
#[tokio::test]
async fn a_purge_that_fails_between_is_restored_by_nobody_and_finished_by_the_next() {
    let persistence = Persistence::in_memory(Policies::permitting_all());
    let Kept { files: _files, manager, alice, name } = kept_in(persistence.clone()).await;
    let (artifact, _) = manager
        .publish(
            &alice,
            (SessionId::new(), ChannelId::new()),
            (3, file("a,b")),
            &Classification::PUBLIC,
            &name,
            None,
        )
        .await
        .unwrap();
    assert!(manager.delete(&alice, artifact.id).await.unwrap());
    // Another instance, which keeps content nowhere: its content cannot be removed there.
    let elsewhere = TestKernel {
        store: persistence.clone(),
        platform: Box::new(artifacts),
        libraries: vec![Arc::new(InternalAgents), Arc::new(ArtifactsLibrary)],
        ..Default::default()
    }
    .build();
    let stranded = Arc::clone(elsewhere.services().get::<ArtifactManager>().unwrap());
    let system = SecurityContext::system();

    let failed = stranded.purge(&system, artifact.id).await;
    // Its dependent answers in the store's type.
    let gone = matches!(failed, Err(ArtifactError::Store(StoreError::Backend(_))));
    assert!(gone, "{failed:?}");
    let artifacts = persistence.entity_store::<Artifact>().unwrap();
    let left = artifacts.get_deleted(&system, artifact.id).await.expect("still deleted");
    assert!(left.entity.record().purging(), "its purge begun");
    let refused = manager.restore(&system, artifact.id).await;
    assert!(matches!(refused, Err(ArtifactError::NotFound(_))), "restored by nobody: {refused:?}");
    assert!(manager.purge(&system, artifact.id).await.expect("finished"), "purged");
}

/// Issue 516: the library brings the tool, the plugin what it publishes through - the library alone
/// keeps the kernel from being built, as no plugin binds the publisher.
#[test]
fn the_library_needs_the_plugin() {
    let alone = TestKernel { libraries: vec![Arc::new(ArtifactsLibrary)], ..Default::default() }
        .try_build()
        .expect_err("no plugin binds the publisher");
    let message = format!("{alone:#}");
    assert!(message.contains("ArtifactPublisher, which no plugin binds"), "{message}");
    let both = TestKernel {
        platform: Box::new(artifacts),
        libraries: vec![Arc::new(ArtifactsLibrary)],
        ..Default::default()
    };
    both.try_build().expect("both");
}
