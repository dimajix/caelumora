//! The routes of the API (issue 323): the kernel's, behind the login, with the plugins', and what
//! the handlers share to reach the kernel as the user who asks.

mod agents;
mod attachments;
mod channels;
mod compartments;
mod events;
mod groups;
mod profile;
mod projects;
mod sessions;
mod templates;
#[cfg(test)]
mod testing;
mod workspaces;

use crate::auth::{require_auth, require_stream_auth, router, AuthenticatedUser};
use crate::error::ApiError;
use crate::plugin::RestPlugin;
use crate::state::AppState;
use anyhow::Error;
use axum::body::Body;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::Response;
use axum::routing;
use axum::{
    routing::{get, post},
    Router,
};
use caelumora_api::content::ByteStream;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::session::SessionId;
use caelumora_domain::snapshot::Detail;
use caelumora_domain::store::StoreError;
use caelumora_kernel::session::channel::ChannelLoop;
use caelumora_kernel::session::procedure::channel::Start;
use caelumora_kernel::session::procedure::Open;
use caelumora_kernel::session::view::{ChannelView, Viewer, Views};
use caelumora_kernel::session::SessionLoop;
use caelumora_rest_api::channel::ChannelResponse;
use caelumora_rest_api::session::SessionSnapshot;
use std::sync::Arc;

/// Session `session_id` as `user` may read it, opened (`session::procedure::Open`) - the running
/// one, or loaded from the store and started -, and its channels left out as it started built
/// again where they can be now (`session::procedure::channel::Start`): how `open_channel`
/// reaches the session of a channel a handler acts in. A handler that only reads reaches the
/// session through the views, and one whose change is a procedure makes the procedure, which
/// reaches the session itself: neither starts it (issues 593, 659).
async fn ensure_session(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    session_id: SessionId,
) -> Result<Arc<SessionLoop>, ApiError> {
    // The running session, or loaded from the store and started - either way
    // only if this user may read it (issue 11).
    let opening = Open::new(&user.security_context(), session_id);
    let session = state.kernel.procedures().run(opening).await?;
    // Its channels left out as it started built again, where they can be now (issue 463).
    state.kernel.procedures().run(Start::left_out(session_id)).await?;
    Ok(session)
}

/// Session `session_id` and its channel `channel_id`, as `user` may read them - the one way a
/// handler reaches a channel (issue 102). A channel the user may not read is answered as absent,
/// like one that does not exist; the kernel decides that (`SessionLoop::channel_for`).
pub async fn open_channel(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    session_id: SessionId,
    channel_id: ChannelId,
) -> Result<(Arc<SessionLoop>, Arc<ChannelLoop>), ApiError> {
    let session = ensure_session(state, user, session_id).await?;
    let channel = session.channel_for(&user.security_context(), channel_id).await?;
    Ok((session, channel))
}

/// Channel `channel_id` of session `session_id` as `user` sees it (issue 80) - what a handler
/// answers with a channel, with what is new in it to the user (issue 404). Described by the kernel,
/// which decides what the user may read and do; does not start the session.
pub async fn channel_response(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    session_id: SessionId,
    channel_id: ChannelId,
) -> Result<ChannelResponse, ApiError> {
    Ok(channel_view(state, user, session_id, channel_id)
        .await?
        .snapshot(
            Detail::PARTICIPANTS
                | Detail::BRIEFING
                | Detail::UNREAD
                | Detail::THREADS
                | Detail::WAITING,
        )
        .await
        .into())
}

/// Session `session_id` as `user` sees it now, with its channels and their participants, the
/// briefings (issue 245), what is new to the user in each (issue 404) and what waits for them there
/// (issue 594) - what `GET` of one session and every change of one answer.
pub async fn session_response(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    session_id: SessionId,
) -> Result<SessionSnapshot, ApiError> {
    let session = views(state, user).session(session_id).await?;
    Ok(session
        .snapshot(
            Detail::CHANNELS
                | Detail::PARTICIPANTS
                | Detail::BRIEFING
                | Detail::UNREAD
                | Detail::WAITING,
        )
        .await
        .into())
}

/// The view of channel `channel_id` of session `session_id` as `user` reaches it (issue 163) -
/// what a handler reads a channel through, running or not, unless it keeps the views for longer,
/// as the channel's stream does; what it answers with is `channel_response`.
pub async fn channel_view(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    session_id: SessionId,
    channel_id: ChannelId,
) -> Result<ChannelView, ApiError> {
    Ok(views(state, user).channel(session_id, channel_id).await?)
}

/// The views as `user` navigates them (issue 163): what a handler reads
/// through; `open_channel` is for what it does.
pub fn views(state: &Arc<AppState>, user: &AuthenticatedUser) -> Views {
    state.kernel.views(Viewer::new(user.security_context()))
}

/// `content` of `size` bytes, streamed, as a download named `name`: always
/// an attachment of `application/octet-stream`, never shown inline and
/// never sniffed - a file of a workspace or a plugin's content, such as an
/// artifact's, is anybody's content, and HTML or SVG would otherwise run in
/// the web UI's origin (issues 208, 253, 271) -, and not cached.
pub fn attachment_response(size: u64, content: ByteStream, name: &str) -> Response {
    content_response(size, content, name, None)
}

/// `content` of `size` bytes, streamed, named `name`: shown inline as the
/// image of the media type `image` names - png, jpeg or webp, which a
/// browser shows without running anything (`ContentRef::is_image`, issue
/// 282) -, otherwise as `attachment_response` answers; never sniffed, and
/// not cached.
pub(super) fn content_response(
    size: u64,
    content: ByteStream,
    name: &str,
    image: Option<&str>,
) -> Response {
    use axum::http::{header, HeaderValue};
    use axum::response::IntoResponse;
    let mut response = Body::from_stream(content).into_response();
    let headers = response.headers_mut();
    let (media_type, disposition) = match image.and_then(|image| HeaderValue::from_str(image).ok())
    {
        Some(image) => (image, "inline"),
        None => (HeaderValue::from_static("application/octet-stream"), "attachment"),
    };
    headers.insert(header::CONTENT_TYPE, media_type);
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(disposition) = HeaderValue::from_str(&content_disposition(disposition, name)) {
        headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    response
}

/// `Content-Disposition` of `disposition` - `attachment` or `inline` -
/// named `name` (RFC 6266): the name as it is, encoded, and plain for the
/// clients that read only that.
fn content_disposition(disposition: &str, name: &str) -> String {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    let plain: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' })
        .collect();
    format!(
        "{disposition}; filename=\"{plain}\"; filename*=UTF-8''{}",
        utf8_percent_encode(name, NON_ALPHANUMERIC)
    )
}

/// What changing a place failed with, as the API answers it: `400` with
/// `code` - `invalid_rule` for an approval rule the place may not keep
/// (issue 13) - and why, for what the place refused to keep; otherwise as
/// the error answers itself.
pub fn change_error(error: Error, code: &'static str) -> ApiError {
    match error.downcast_ref::<StoreError>() {
        Some(StoreError::Validation(reason)) => {
            ApiError::new(StatusCode::BAD_REQUEST, code, reason.clone())
        }
        _ => error.into(),
    }
}

/// The routes of the API: the kernel's and those of `plugins`, as the API serves them below the
/// path the program nests them at (issue 323). Everything except `/auth/login` and `/auth/logout`
/// requires a session (see `crate::auth`), the plugins' routes too.
pub fn api(state: Arc<AppState>, plugins: &[Arc<dyn RestPlugin>]) -> Router {
    let protected = Router::new()
        .route("/templates", get(templates::list_templates))
        .route("/compartments", get(compartments::list_compartments))
        .route("/profile", get(profile::get_profile).put(profile::update_profile))
        .route("/profile/approval-rules", post(profile::add_approval_rule))
        .route("/profile/approval-rules/{id}", routing::delete(profile::remove_approval_rule))
        .route("/agents", get(agents::list_agents).post(agents::create_agent))
        .route(
            "/agents/{id}",
            get(agents::get_agent).patch(agents::rename_agent).delete(agents::delete_agent),
        )
        .route("/agents/{id}/restore", post(agents::restore_agent))
        .route("/agents/{id}/purge", post(agents::purge_agent))
        .route("/personalities", get(agents::list_personalities))
        .route("/groups", get(groups::list_groups).post(groups::create_group))
        .route(
            "/groups/{id}",
            get(groups::get_group).patch(groups::rename_group).delete(groups::delete_group),
        )
        .route("/groups/{id}/members", routing::put(groups::set_members))
        .route("/groups/{id}/restore", post(groups::restore_group))
        .route("/groups/{id}/purge", post(groups::purge_group))
        .route("/projects", get(projects::list_projects).post(projects::create_project))
        .route(
            "/projects/{id}",
            get(projects::get_project)
                .patch(projects::rename_project)
                .delete(projects::delete_project),
        )
        .route("/projects/{id}/description", routing::put(projects::describe_project))
        .route("/projects/{id}/members", routing::put(projects::set_members))
        .route("/projects/{id}/sessions", get(projects::project_sessions))
        .route("/projects/{id}/access", routing::put(projects::set_access))
        .route("/projects/{id}/lift", post(projects::lift_project))
        .route("/projects/{id}/restore", post(projects::restore_project))
        .route("/projects/{id}/purge", post(projects::purge_project))
        .route("/workspaces", get(workspaces::list_workspaces).post(workspaces::create_workspace))
        .route("/workspaces/storages", get(workspaces::list_storages))
        .route(
            "/workspaces/{id}",
            get(workspaces::get_workspace)
                .patch(workspaces::rename_workspace)
                .delete(workspaces::delete_workspace),
        )
        .route("/workspaces/{id}/description", routing::put(workspaces::describe_workspace))
        .route("/workspaces/{id}/classification", routing::put(workspaces::reclassify_workspace))
        .route("/workspaces/{id}/restore", post(workspaces::restore_workspace))
        .route("/workspaces/{id}/purge", post(workspaces::purge_workspace))
        .route("/workspaces/{id}/access", routing::put(workspaces::set_access))
        .route("/workspaces/{id}/files", get(workspaces::files))
        .route(
            "/workspaces/{id}/files/{*path}",
            get(workspaces::download_file)
                .put(workspaces::upload_file)
                .delete(workspaces::delete_file),
        )
        .merge(session_routes())
        .route_layer(middleware::from_fn_with_state(Arc::clone(&state.auth), require_auth))
        .with_state(Arc::clone(&state));

    // The event streams authenticate like everything else, but do not renew
    // the session they run on - see `require_stream_auth` (issue 33).
    let streams = Router::new()
        .route("/sessions/{id}/channels/{cid}/events", get(channels::join_channel))
        .route("/events", get(events::global_events))
        .route_layer(middleware::from_fn_with_state(Arc::clone(&state.auth), require_stream_auth))
        .with_state(Arc::clone(&state));

    let mut api = router(Arc::clone(&state.auth)).merge(protected).merge(streams);
    for plugin in plugins {
        let routes = plugin
            .routes(Arc::clone(&state))
            .route_layer(middleware::from_fn_with_state(Arc::clone(&state.auth), require_auth));
        api = api.merge(routes);
    }
    api
}

/// The routes of sessions, their channels and what is reached through them - the participants,
/// the messages, the commands -, which `api` serves behind the login.
#[expect(clippy::too_many_lines, reason = "to be split, longer since rustfmt (issue 490)")]
fn session_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/sessions", get(sessions::list_sessions).post(sessions::create_session))
        .route(
            "/sessions/{id}",
            get(sessions::get_session)
                .delete(sessions::delete_session)
                .patch(sessions::rename_session),
        )
        .route("/sessions/{id}/privacy", routing::put(sessions::update_session_privacy))
        .route("/sessions/{id}/language", routing::put(sessions::set_session_language))
        .route("/sessions/{id}/time-zone", routing::put(sessions::set_session_time_zone))
        .route("/sessions/{id}/participants", post(sessions::add_participant))
        .route("/sessions/{id}/participants/{aid}", routing::delete(sessions::remove_participant))
        .route("/sessions/{id}/participants/{aid}/leave", post(sessions::leave_session))
        .route("/sessions/{id}/join", post(sessions::join_session))
        .route("/sessions/{id}/candidates", get(sessions::candidates))
        .route(
            "/sessions/{id}/approval-rules",
            routing::put(sessions::update_session_approval_rules),
        )
        .route("/sessions/{id}/purpose", routing::put(sessions::update_session_purpose))
        .route("/sessions/{id}/restore", post(sessions::restore_session))
        .route("/sessions/{id}/purge", post(sessions::purge_session))
        .route(
            "/sessions/{id}/workspace",
            routing::put(workspaces::attach_workspace).delete(workspaces::detach_workspace),
        )
        .route(
            "/sessions/{id}/project",
            routing::put(projects::put_into_project).delete(projects::take_out_of_project),
        )
        .route(
            "/sessions/{id}/channels",
            get(channels::list_channels).post(channels::create_channel),
        )
        .route(
            "/sessions/{id}/channels/{cid}",
            get(channels::get_channel).delete(channels::delete_channel),
        )
        .route("/sessions/{id}/channels/{cid}/history", get(channels::get_channel_history))
        .route("/sessions/{id}/channels/{cid}/read", routing::put(channels::mark_read))
        .route("/sessions/{id}/channels/{cid}/messages", routing::post(channels::send_message))
        .route(
            "/sessions/{id}/channels/{cid}/attachments",
            routing::post(attachments::upload_attachment),
        )
        .route(
            "/sessions/{id}/channels/{cid}/classification",
            routing::put(channels::reclassify_channel),
        )
        .route(
            "/sessions/{id}/channels/{cid}/language",
            routing::put(channels::set_channel_language),
        )
        .route(
            "/sessions/{id}/channels/{cid}/approval-rules",
            routing::put(channels::update_channel_approval_rules),
        )
        .route(
            "/sessions/{id}/channels/{cid}/purpose",
            routing::put(channels::update_channel_purpose),
        )
        .route("/sessions/{id}/channels/{cid}/restore", post(channels::restore_channel))
        .route(
            "/sessions/{id}/channels/{cid}/uses-workspace",
            routing::put(workspaces::set_uses_workspace),
        )
        .route(
            "/sessions/{id}/channels/{cid}/processes/{process_id}/kill",
            post(workspaces::kill_process),
        )
        .route(
            "/sessions/{id}/channels/{cid}/messages/{mid}",
            get(channels::get_message)
                .put(channels::modify_message)
                .delete(channels::revoke_message),
        )
        .route(
            "/sessions/{id}/channels/{cid}/messages/{mid}/classification",
            routing::put(channels::reclassify_message),
        )
        .route("/sessions/{id}/channels/{cid}/messages/{mid}/retry", post(channels::retry_message))
        .route(
            "/sessions/{id}/channels/{cid}/messages/{mid}/attachments/{aid}",
            get(attachments::download_attachment),
        )
        .route("/sessions/{id}/channels/{cid}/inquiries/{iid}", post(channels::answer_inquiry))
        .route("/sessions/{id}/channels/{cid}/cancel", post(channels::cancel_channel))
        .route("/sessions/{id}/channels/{cid}/participants", post(channels::add_participant))
        .route(
            "/sessions/{id}/channels/{cid}/participants/{aid}",
            get(channels::get_participant).delete(channels::remove_participant),
        )
        .route(
            "/sessions/{id}/channels/{cid}/participants/{aid}/usage",
            get(channels::get_participant_usage),
        )
        .route(
            "/sessions/{id}/channels/{cid}/participants/{aid}/cancel",
            post(channels::cancel_participant),
        )
        .route("/sessions/{id}/channels/{cid}/participants/{aid}/leave", post(channels::leave))
        .route("/sessions/{id}/channels/{cid}/participants/{aid}/retry", post(channels::retry_turn))
        .route("/sessions/{id}/channels/{cid}/threads", post(channels::open_thread))
        .route("/sessions/{id}/channels/{cid}/threads/{tid}/cancel", post(channels::cancel_thread))
        .route(
            "/sessions/{id}/channels/{cid}/threads/{tid}/read",
            routing::put(channels::mark_thread_read),
        )
        .route(
            "/sessions/{id}/channels/{cid}/threads/{tid}/participants",
            post(channels::add_thread_participant),
        )
        .route(
            "/sessions/{id}/channels/{cid}/threads/{tid}/participants/{aid}",
            routing::delete(channels::remove_thread_participant),
        )
        .route(
            "/sessions/{id}/channels/{cid}/threads/{tid}/participants/{aid}/join",
            post(channels::join_thread),
        )
        .route(
            "/sessions/{id}/channels/{cid}/threads/{tid}/participants/{aid}/leave",
            post(channels::leave_thread),
        )
        .route(
            "/sessions/{id}/channels/{cid}/participants/{aid}/tool-calls/{call_id}/cancel",
            post(channels::interrupt_tool_call),
        )
        .route(
            "/sessions/{id}/channels/{cid}/actors/{aid}/messages/{mid}/context",
            get(channels::message_context),
        )
        .route("/sessions/{id}/channels/{cid}/actors/{aid}/history", get(channels::agent_history))
        .route("/sessions/{id}/channels/{cid}/actors/{aid}/tools", get(channels::agent_tools))
        .route(
            "/sessions/{id}/channels/{cid}/actors/{aid}/components",
            get(channels::agent_components),
        )
        .route(
            "/sessions/{id}/channels/{cid}/commands",
            get(channels::list_commands).post(channels::execute_command),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::SESSION_COOKIE;
    use crate::routes::testing::{login, send, session_of, state, user_id};
    use anyhow::Result;
    use axum::body::Body;
    use axum::http::{Method, Request};
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::Participant;
    use caelumora_domain::template::testing::{make_channel_template, make_template};
    use caelumora_domain::template::{ChannelTemplate, SessionTemplate};
    use caelumora_kernel::kernel::KernelBuilder;
    use caelumora_kernel::plugin::Plugin;
    use caelumora_rest_api::actor::ActorPath;
    use caelumora_security::SecurityContext;
    use serde_json::json;
    use tower::ServiceExt;
    use uuid::Uuid;

    /// A plugin answering who asks.
    struct Hello;

    impl Plugin for Hello {
        fn name(&self) -> &'static str {
            "hello"
        }

        fn register(&self, _kernel: &mut KernelBuilder) -> Result<()> {
            Ok(())
        }
    }

    impl RestPlugin for Hello {
        fn routes(&self, _state: Arc<AppState>) -> Router {
            Router::new().route(
                "/hello",
                get(|user: AuthenticatedUser| async move {
                    user.security_context().caller_id.to_string()
                }),
            )
        }
    }

    /// The API with `plugins`, which lets anybody log in.
    fn api_with(plugins: &[Arc<dyn RestPlugin>]) -> Router {
        api(state(), plugins)
    }

    #[tokio::test]
    async fn a_plugins_routes_are_served_behind_the_login() {
        let api = api_with(&[Arc::new(Hello)]);
        let anonymous =
            api.clone().oneshot(Request::get("/hello").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

        let cookie = login(&api, "alice").await;
        assert!(cookie.starts_with(SESSION_COOKIE), "{cookie}");
        let (status, _) = send(&api, &cookie, Method::GET, "/hello", None).await;
        assert_eq!(status, StatusCode::OK);
    }

    /// Issue 467: a user makes a shared project, finds, renames, describes, deletes and restores
    /// it; a session's own scope is no place to make one in.
    #[tokio::test]
    async fn the_routes_serve_projects() {
        let api = api_with(&[]);
        let cookie = login(&api, "alice").await;
        let (status, made) = send(
            &api,
            &cookie,
            Method::POST,
            "/projects",
            Some(json!({ "name": "report", "description": "The yearly report" })),
        )
        .await;
        assert_eq!(
            (status, made["scope"].clone(), made["can_change"].clone()),
            (StatusCode::CREATED, json!("user"), json!(true)),
            "{made}"
        );
        let id = made["id"].as_str().unwrap().to_string();
        let (_, listed) = send(&api, &cookie, Method::GET, "/projects", None).await;
        assert_eq!(listed[0]["id"], json!(id), "{listed}");
        let (status, renamed) = send(
            &api,
            &cookie,
            Method::PATCH,
            &format!("/projects/{id}"),
            Some(json!({ "name": "annual" })),
        )
        .await;
        assert_eq!((status, renamed["name"].clone()), (StatusCode::OK, json!("annual")));
        let (_, described) = send(
            &api,
            &cookie,
            Method::PUT,
            &format!("/projects/{id}/description"),
            Some(json!({ "description": "The annual report" })),
        )
        .await;
        assert_eq!(described["description"], json!("The annual report"));
        let (status, refused) = send(
            &api,
            &cookie,
            Method::POST,
            "/projects",
            Some(json!({ "name": "own", "scope": "session" })),
        )
        .await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::BAD_REQUEST, json!("invalid_scope"))
        );
        let (status, _) =
            send(&api, &cookie, Method::DELETE, &format!("/projects/{id}"), None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, deleted) = send(&api, &cookie, Method::GET, "/projects?deleted=true", None).await;
        assert_eq!(deleted[0]["id"], json!(id), "{deleted}");
        let (status, restored) =
            send(&api, &cookie, Method::POST, &format!("/projects/{id}/restore"), None).await;
        assert_eq!((status, restored["name"].clone()), (StatusCode::OK, json!("annual")));
        let (status, missing) =
            send(&api, &cookie, Method::GET, &format!("/projects/{}", Uuid::new_v4()), None).await;
        assert_eq!(
            (status, missing["code"].clone()),
            (StatusCode::NOT_FOUND, json!("project_not_found"))
        );
    }

    /// Issue 475: what lies in a user's scope names that user, whose it is, to whoever reads it -
    /// a member reads another's project by its owner's name; a global one names nobody.
    #[tokio::test]
    async fn what_lies_in_a_user_s_scope_names_whose_it_is() {
        let api = api_with(&[]);
        let alice = login(&api, "alice").await;
        let bob = login(&api, "bob").await;
        let alice_id = user_id(&api, &alice).await;
        let bob_id = user_id(&api, &bob).await;
        let (_, made) =
            send(&api, &alice, Method::POST, "/projects", Some(json!({ "name": "report" }))).await;
        let id = made["id"].as_str().unwrap().to_string();
        let (status, _) = send(
            &api,
            &alice,
            Method::PUT,
            &format!("/projects/{id}/members"),
            Some(json!([bob_id])),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let (status, read) = send(&api, &bob, Method::GET, &format!("/projects/{id}"), None).await;
        assert_eq!(
            (status, read["scope"].clone(), read["user_id"].clone(), read["user_name"].clone()),
            (StatusCode::OK, json!("user"), json!(alice_id), json!("alice")),
            "{read}"
        );
        let (_, global) = send(
            &api,
            &alice,
            Method::POST,
            "/projects",
            Some(json!({ "name": "handbook", "scope": "global" })),
        )
        .await;
        assert_eq!(
            (global["scope"].clone(), global.get("user_id"), global.get("user_name")),
            (json!("global"), None, None),
            "{global}"
        );
    }

    /// Issue 590: a participant leaves a session by their own act, and whoever may change it lets
    /// one go; one who takes part no more is not found, and a bare UUID names nobody.
    #[tokio::test]
    async fn a_session_is_left_and_lets_someone_go_by_the_actor_its_path_names() {
        let state = state();
        let api = api(Arc::clone(&state), &[]);
        let alices = login(&api, "alice").await;
        let bobs = login(&api, "bob").await;
        let carols = login(&api, "carol").await;
        let alice = user_id(&api, &alices).await;
        let bob = ActorId::User(user_id(&api, &bobs).await);
        let carol = ActorId::User(user_id(&api, &carols).await);
        let others = [
            Participant::User(bob.as_user_id().unwrap()),
            Participant::User(carol.as_user_id().unwrap()),
        ];
        let (session_id, _) = session_of(&state, alice, &others).await;
        let participants = format!("/sessions/{}/participants", session_id.0);
        let system = SecurityContext::system();
        let takes_part = async |actor| {
            let session = state.kernel.open_session(&system, session_id).await.unwrap();
            session.session().takes_part(actor)
        };

        let leave = format!("{participants}/{}/leave", ActorPath(bob));
        let (status, _) = send(&api, &bobs, Method::POST, &leave, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "bob leaves by his own act");
        assert!(!takes_part(bob).await, "out of the session");
        let (status, again) = send(&api, &bobs, Method::POST, &leave, None).await;
        assert_eq!(
            (status, again["code"].clone()),
            (StatusCode::NOT_FOUND, json!("participant_not_found")),
            "not again"
        );

        let carols_path = format!("{participants}/{}", ActorPath(carol));
        let (status, _) = send(&api, &alices, Method::DELETE, &carols_path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "alice lets carol go");
        assert!(!takes_part(carol).await, "out of the session");

        let bare = format!("{participants}/{}", Uuid::new_v4());
        let (status, refused) = send(&api, &alices, Method::DELETE, &bare, None).await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::BAD_REQUEST, json!("invalid_path")),
            "a bare UUID names nobody"
        );
        state.kernel.stop_session(&SecurityContext::system(), session_id).await.unwrap();
    }

    /// The session templates a user may read are listed by their names, not in the order the
    /// store keeps them in, by their ids.
    #[tokio::test]
    async fn the_templates_a_user_may_read_are_listed_by_their_names() {
        let state = state();
        let system = SecurityContext::system();
        for (id, name) in [(1, "review"), (2, "pairing")] {
            let id = Uuid::from_u128(id).into();
            let mut template = SessionTemplate { id, ..make_template(name) };
            let templates = &state.kernel.entity_stores().session_templates;
            templates.create(&system, &mut template).await.unwrap();
        }
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;

        let (status, listed) = send(&api, &cookie, Method::GET, "/templates", None).await;

        let names: Vec<_> = listed.as_array().unwrap().iter().map(|t| t["name"].clone()).collect();
        let expected = (StatusCode::OK, vec![json!("pairing"), json!("review")]);
        assert_eq!((status, names), expected, "listed by their names");
    }

    /// Issue 467: a session asked for in a shared project is made in its own and put into that
    /// one; one that cannot be put there is not made.
    #[tokio::test]
    async fn a_session_is_made_in_the_project_asked_for_or_not_at_all() {
        let state = state();
        let mut template = SessionTemplate {
            channels: vec![ChannelTemplate {
                uses_workspace: false,
                ..make_channel_template("main")
            }],
            ..make_template("alone")
        };
        state
            .kernel
            .entity_stores()
            .session_templates
            .create(&SecurityContext::system(), &mut template)
            .await
            .unwrap();
        let api = api(Arc::clone(&state), &[]);
        let cookie = login(&api, "alice").await;
        let (_, project) =
            send(&api, &cookie, Method::POST, "/projects", Some(json!({ "name": "report" }))).await;
        let (status, made) = send(
            &api,
            &cookie,
            Method::POST,
            "/sessions",
            Some(json!({ "template_id": template.id, "project_id": project["id"] })),
        )
        .await;
        assert_eq!(
            (status, made["project_id"].clone()),
            (StatusCode::OK, project["id"].clone()),
            "{made}"
        );
        let (_, in_project) = send(
            &api,
            &cookie,
            Method::GET,
            &format!("/projects/{}/sessions", project["id"].as_str().unwrap()),
            None,
        )
        .await;
        assert_eq!(in_project[0]["id"], made["id"], "listed in its project: {in_project}");

        let (status, refused) = send(
            &api,
            &cookie,
            Method::POST,
            "/sessions",
            Some(json!({ "template_id": template.id, "project_id": Uuid::new_v4() })),
        )
        .await;
        assert_eq!(
            (status, refused["code"].clone()),
            (StatusCode::NOT_FOUND, json!("project_not_found")),
            "{refused}"
        );
        let (_, listed) = send(&api, &cookie, Method::GET, "/sessions", None).await;
        assert_eq!(
            listed.as_array().map(Vec::len),
            Some(1),
            "the session that could not be put there is not made: {listed}"
        );
    }

    #[test]
    fn a_download_is_named_plainly_and_as_it_is() {
        assert_eq!(
            content_disposition("attachment", "report.md"),
            "attachment; filename=\"report.md\"; filename*=UTF-8''report%2Emd"
        );
        assert_eq!(
            content_disposition("inline", "a.png"),
            "inline; filename=\"a.png\"; filename*=UTF-8''a%2Epng"
        );
        let named = content_disposition("attachment", "Bericht \"Q3\" ü.pdf");
        assert!(named.starts_with("attachment; filename=\"Bericht__Q3___.pdf\";"), "{named}");
        assert!(named.ends_with("filename*=UTF-8''Bericht%20%22Q3%22%20%C3%BC%2Epdf"), "{named}");
    }
}
