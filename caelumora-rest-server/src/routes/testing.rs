//! What the tests of the routes share: an API's state on a kernel of memory stores, logging in to
//! it, asking it, a session of a user's in it, and reading a stream it sends.

use crate::auth::{Auth, TokenService};
use crate::routes::api;
use crate::state::AppState;
use axum::body::{to_bytes, Body, BodyDataStream};
use axum::http::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use caelumora_domain::channel::{ChannelId, Participant};
use caelumora_domain::config::{AppConfig, AuthConfig};
use caelumora_domain::role::RoleId;
use caelumora_domain::session::testing::make_session;
use caelumora_domain::session::SessionId;
use caelumora_domain::user::UserId;
use caelumora_kernel::event::EventBus;
use caelumora_kernel::kernel::Kernel;
use caelumora_kernel::session::testing::create;
use caelumora_kernel::testing::{staff_rules, TestKernel, STAFF};
use caelumora_kernel::user::accept_any::AcceptAnyUserBackend;
use caelumora_kernel::user::UserManager;
use caelumora_security::SecurityContext;
use futures::StreamExt;
use serde_json::Value;
use std::collections::BTreeMap;
use std::iter;
use std::sync::Arc;
use std::time::Duration;
use tokio::time;
use tower::ServiceExt;

/// The state of an API that lets anybody log in and permits everything, on a kernel of memory
/// stores.
pub(super) fn state() -> Arc<AppState> {
    state_with(AppConfig::default())
}

/// The state `state` makes, of a kernel configured by `config`.
pub(super) fn state_with(config: AppConfig) -> Arc<AppState> {
    let kernel = TestKernel { config, plugins: Vec::new(), ..Default::default() }.build();
    state_on(kernel, BTreeMap::new())
}

/// The state `state` makes, of a kernel whose rules clear the staff for what is internal (issue
/// 655): alice on the staff, everybody else cleared for what is public alone.
pub(super) fn state_with_alice_on_the_staff() -> Arc<AppState> {
    let rules = Arc::new(staff_rules());
    let kernel = TestKernel { confidentiality: rules, plugins: Vec::new(), ..Default::default() };
    state_on(kernel.build(), BTreeMap::from([("alice".to_string(), vec![*STAFF])]))
}

/// The state of an API on `kernel` that lets anybody log in, giving the users named in `roles`
/// theirs and everybody else none.
fn state_on(kernel: Arc<Kernel>, roles: BTreeMap<String, Vec<RoleId>>) -> Arc<AppState> {
    let users = Arc::clone(&kernel.entity_stores().users);
    let backend = AcceptAnyUserBackend::with_roles(Arc::clone(&users), roles, Vec::new());
    let auth = Arc::new(Auth {
        tokens: TokenService::new(b"0123456789abcdef0123456789abcdef", &AuthConfig::default())
            .unwrap(),
        users: Arc::new(UserManager::new(
            vec![Arc::new(backend)],
            users,
            Arc::<EventBus>::clone(kernel.event_bus()),
        )),
        controllers: Arc::clone(kernel.controller_manager()),
    });
    // No session follower (`SessionFollower`): what the server's tests ask follows no agent's
    // deletion, and the state the server is given holds none - the server program does.
    Arc::new(AppState {
        auth,
        kernel,
        compartments: Default::default(),
        shutdown: Default::default(),
    })
}

/// The cookie `api` answers `username` logging in with.
pub(super) async fn login(api: &Router, username: &str) -> String {
    let body = format!(r#"{{"username":"{username}","password":"x"}}"#);
    let login = Request::post("/auth/login")
        .header(CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap();
    let logged_in = api.clone().oneshot(login).await.unwrap();
    logged_in
        .headers()
        .get(SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .unwrap()
        .to_string()
}

/// What `api` answers `method` on `uri`, with `body` as JSON if given, for whoever `cookie` logs
/// in: its status and its body as JSON, `null` for none.
pub(super) async fn send(
    api: &Router,
    cookie: &str,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request = Request::builder().method(method).uri(uri).header(COOKIE, cookie);
    let request = match body {
        Some(body) => {
            request.header(CONTENT_TYPE, "application/json").body(Body::from(body.to_string()))
        }
        None => request.body(Body::empty()),
    };
    let answer = api.clone().oneshot(request.unwrap()).await.unwrap();
    let status = answer.status();
    let bytes = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// The id of whoever `cookie` logs in to `api`, as `/auth/me` answers it.
pub(super) async fn user_id(api: &Router, cookie: &str) -> UserId {
    let (status, me) = send(api, cookie, Method::GET, "/auth/me", None).await;
    let id = me["id"].as_str().unwrap_or_else(|| panic!("{status}: {me}"));
    UserId(id.parse().unwrap())
}

/// A session of `user` in `state`, made and started as the system with them and `others` in its
/// main channel: its id and the main channel's.
pub(super) async fn session_of(
    state: &AppState,
    user: UserId,
    others: &[Participant],
) -> (SessionId, ChannelId) {
    let mut session = make_session("talk", user);
    session.participants =
        iter::once(Participant::User(user)).chain(others.iter().cloned()).collect();
    let ids = (session.id, session.channels[0]);
    create(&state.kernel, &SecurityContext::system(), session).await.unwrap();
    ids
}

/// The API on `state`, the cookie of alice, and a session of hers with her in its main channel,
/// started and stopped again: its id and the main channel's.
pub(super) async fn stopped_session_of_alice(
    state: &Arc<AppState>,
) -> (Router, String, SessionId, ChannelId) {
    let api = api(Arc::clone(state), &[]);
    let cookie = login(&api, "alice").await;
    let alice = user_id(&api, &cookie).await;
    let (session_id, channel_id) = session_of(state, alice, &[]).await;
    state.kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    (api, cookie, session_id, channel_id)
}

/// What `stream` sent, read on until `seen` holds of all of it.
pub(super) async fn read_until(
    stream: &mut BodyDataStream,
    read: &mut String,
    seen: impl Fn(&str) -> bool,
) {
    while !seen(read) {
        let chunk = time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap_or_else(|_| panic!("nothing more came of the stream: {read}"))
            .unwrap_or_else(|| panic!("the stream ended: {read}"))
            .unwrap();
        read.push_str(&String::from_utf8_lossy(&chunk));
    }
}
