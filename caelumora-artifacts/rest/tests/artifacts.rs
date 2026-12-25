//! The routes of artifacts through the whole kernel, served behind its login as the web UI reads
//! them.
//!
//! They run in the world of the security suite (`caelumora_kernel::testing`), whose users are
//! accepted as they log in.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use axum::body::{to_bytes, Body};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{Request, StatusCode};
use axum::Router;
use caelumora_api::workspace::files::WorkspacePath;
use caelumora_artifacts::testing::{file, platform, publish};
use caelumora_artifacts_domain::artifact::ArtifactId;
use caelumora_artifacts_rest::ArtifactsRoutes;
use caelumora_domain::config::{AppConfig, AuthConfig, BackendConfig};
use caelumora_domain::scope::Scope;
use caelumora_domain::security::Grant;
use caelumora_kernel::testing::World;
use caelumora_kernel::workspace::testing::files_in;
use caelumora_procedures::testing::configured;
use caelumora_procedures::Procedures;
use caelumora_rest_server::auth::{Auth, TokenService};
use caelumora_rest_server::plugin::PluginRoutes;
use caelumora_rest_server::routes::api;
use caelumora_rest_server::state::AppState;
use caelumora_workspaces::WorkspaceSpec;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

/// The API of `world`, whose procedures across services are `procedures`, with the plugin's
/// routes, whose kernel names the user backends.
fn api_of(world: &World, procedures: &Arc<Procedures>) -> Router {
    let auth = Arc::new(Auth {
        tokens: TokenService::new(b"0123456789abcdef0123456789abcdef", &AuthConfig::default())
            .unwrap(),
        users: Arc::clone(world.kernel.user_manager()),
    });
    let state = Arc::new(AppState {
        auth,
        kernel: Arc::clone(&world.kernel),
        procedures: Arc::clone(procedures),
        compartments: Default::default(),
        shutdown: Default::default(),
    });
    let routes: [Arc<dyn PluginRoutes>; 1] = [Arc::new(ArtifactsRoutes)];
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

/// The routes are served behind the kernel's login, under the paths and in the form the
/// web UI knows: the artifacts of a user, one with where its versions were published, a version's
/// content, and the artifacts of a channel.
#[tokio::test]
async fn the_routes_serve_artifacts_as_the_web_ui_knows_them() {
    let anybody_on_the_staff = |config: &mut AppConfig| {
        let params = json!({ "default_roles": ["staff"] });
        config.users.backends = vec![BackendConfig::new("accept_any", params)];
    };
    let (world, procedures) =
        configured(platform(), Vec::new(), |_| Ok(()), anybody_on_the_staff).await;
    let api = api_of(&world, &procedures);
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
    procedures.attach_workspace(&alice, session.id(), docs.id, Some(Grant::Write)).await.unwrap();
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
