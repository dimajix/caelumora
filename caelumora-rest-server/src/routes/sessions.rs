//! Sessions in the API: making them - in a shared project if asked (issue 467) -, listing,
//! reading, changing, deleting and restoring them, and taking participants in and letting them go.

use crate::auth::AuthenticatedUser;
use crate::error::ApiError;
use crate::error::{Json, Path, Query};
use crate::routes::{change_error, session_response, views};
use crate::state::AppState;
use axum::response::{IntoResponse, Response};
use axum::{extract::State, http::StatusCode};
use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::session::SessionId;
use caelumora_domain::snapshot::Detail;
use caelumora_domain::value::name::NameMatch;
use caelumora_kernel::procedure::template::Create;
use caelumora_kernel::session::procedure::participant::{LetGo, TakeIn};
use caelumora_kernel::session::procedure::{Delete, Purge, Restore, Update};
use caelumora_kernel::session::view::SessionView;
use caelumora_kernel::session::SessionSpec;
use caelumora_rest_api::actor::ActorPath;
use caelumora_rest_api::deleted::{DeletedResponse, ListOptions};
use caelumora_rest_api::session::{
    AddSessionParticipantRequest, CandidateResponse, CandidatesQuery, CreateSessionRequest,
    JoinSessionRequest, PurposeRequest, RenameSessionRequest, SessionPrivacyRequest,
    SessionResponse, SessionSnapshot,
};
use std::sync::Arc;

pub(super) async fn create_session(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Json(payload): Json<CreateSessionRequest>,
) -> Result<Json<SessionResponse>, ApiError> {
    // The logged-in user owns the session and is its template's "user".
    let spec = SessionSpec {
        name: payload.name,
        language: payload.language,
        time_zone: payload.time_zone,
        workspace: payload.workspace.map(Into::into),
        project: payload.project_id,
    };
    let context = user.security_context();
    let creating = Create::from_template(&context, payload.template_id, spec);
    let session_loop = state.kernel.procedures().run(creating).await?;

    Ok(Json(listed(&state, &user, session_loop.id()).await?))
}

/// The sessions the user may read - or, with `?deleted=true`, those they
/// deleted and may read as such (issue 164).
pub(super) async fn list_sessions(
    State(state): State<Arc<AppState>>,
    Query(options): Query<ListOptions>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    let views = views(&state, &user);
    if options.deleted {
        let deleted = views.deleted_sessions().await.map_err(|e| {
            ApiError::internal("sessions_unavailable", "listing the deleted sessions", &e.into())
        })?;
        return Ok(Json(deleted.into_iter().map(DeletedResponse::from).collect::<Vec<_>>())
            .into_response());
    }
    let sessions = views.sessions().await.map_err(|e| {
        ApiError::internal("sessions_unavailable", "listing the sessions", &e.into())
    })?;
    Ok(Json(all_listed(sessions).await).into_response())
}

/// `sessions` as a list shows them: without their channels, the project their results go to where
/// the user reads it.
pub(super) async fn all_listed(sessions: Vec<SessionView>) -> Vec<SessionResponse> {
    let mut listed = Vec::with_capacity(sessions.len());
    for session in sessions {
        listed.push(SessionResponse::from(session.snapshot(Detail::empty()).await));
    }
    listed
}

/// One session with its channels, in the form the global snapshot uses - so
/// that a client can follow an event that names a session by id alone
/// (issue 35). Does not start a stopped session.
pub(super) async fn get_session(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
) -> Result<Json<SessionSnapshot>, ApiError> {
    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Restores the deleted session `id` (issue 164) and answers it as `GET`
/// does. It is not started; opening it starts it.
pub(super) async fn restore_session(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let restoring = Restore::new(&user.security_context(), session_id);
    state.kernel.procedures().run(restoring).await?;
    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Removes the deleted session `id` for good, with its channels and their
/// state (issue 164) - as the policy allows, by default the system's alone.
pub(super) async fn purge_session(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let purging = Purge::new(&user.security_context(), session_id);
    match state.kernel.procedures().run(purging).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "session_not_found",
            format!("There is no deleted session {session_id}"),
        )),
    }
}

pub(super) async fn delete_session(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    // Deleting stops the running loop, marks the session deleted - kept with its channels until
    // it is purged (issue 164) - and emits the corresponding lifecycle events.
    let deleting = Delete::new(&user.security_context(), session_id);
    match state.kernel.procedures().run(deleting).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "session_not_found",
            format!("There is no session {session_id}"),
        )),
    }
}

pub(super) async fn rename_session(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(payload): Json<RenameSessionRequest>,
) -> Result<Json<SessionResponse>, ApiError> {
    let name = payload.name;
    let renaming = Update::new(&user.security_context(), session_id, move |session, context| {
        Box::pin(async move { session.set_name(&context, &name).await })
    });
    state.kernel.procedures().run(renaming).await?;

    Ok(Json(listed(&state, &user, session_id).await?))
}

/// Has the channels of session `id` that hold no language of their own held
/// in the language the body names - a BCP 47 tag such as `"de"` - or in none
/// in particular (`null`, issue 425): whoever may change the session. Their
/// agents are told from their next turn on. Answers with the session as the
/// user sees it now.
pub(super) async fn set_session_language(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(language): Json<Option<String>>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let changing = Update::new(&user.security_context(), session_id, move |session, context| {
        Box::pin(async move { session.set_language(&context, language.as_deref()).await })
    });
    state.kernel.procedures().run(changing).await?;

    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Has session `id` held in the time zone the body names - an IANA name
/// such as `"Europe/Berlin"` - or in UTC (`null`, issue 424): whoever may
/// change the session. Its agents' models are given the times of messages
/// in it from their next turn on. Answers with the session as the user sees
/// it now.
pub(super) async fn set_session_time_zone(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(time_zone): Json<Option<String>>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let changing = Update::new(&user.security_context(), session_id, move |session, context| {
        Box::pin(async move { session.set_time_zone(&context, time_zone.as_deref()).await })
    });
    state.kernel.procedures().run(changing).await?;

    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Changes whom session `id` lets read what was said in it (issue 134);
/// only its owner may. Answers the session as the snapshot shows it.
pub(super) async fn update_session_privacy(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(payload): Json<SessionPrivacyRequest>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let privacy = payload.privacy;
    let changing = Update::new(&user.security_context(), session_id, move |session, context| {
        Box::pin(async move { session.set_privacy(&context, privacy).await })
    });
    state.kernel.procedures().run(changing).await?;

    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Sets what the session restricts of the tool calls made in any of its
/// channels (issue 13): rules that ask or deny, replacing those it had -
/// whoever may change the session. Answers `400 invalid_rule` for a rule
/// that would allow, is narrower than the session or cannot be matched, and
/// otherwise the session as the user sees it now.
pub(super) async fn update_session_approval_rules(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(rules): Json<Vec<ApprovalRule>>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let changing = Update::new(&user.security_context(), session_id, move |session, context| {
        Box::pin(async move { session.set_approval_rules(&context, rules).await })
    });
    let changed = state.kernel.procedures().run(changing).await;
    changed.map_err(|e| change_error(e.untyped(), "invalid_rule"))?;

    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Says what session `id` is for (issue 245): its summary and briefing,
/// `null` or empty to remove one - whoever may change the session. They are
/// public to everybody in it. Answers `400 invalid_value` for one that does
/// not fit, and otherwise the session as the user sees it now.
pub(super) async fn update_session_purpose(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(payload): Json<PurposeRequest>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let PurposeRequest { summary, briefing } = payload;
    let changing = Update::new(&user.security_context(), session_id, move |session, context| {
        Box::pin(async move {
            session.set_purpose(&context, summary.as_deref(), briefing.as_deref()).await
        })
    });
    state.kernel.procedures().run(changing).await?;

    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Whom the user could take into session `id` (issue 221): the users and agents whose names begin
/// with `prefix`, each with whether they take part already - in the session, in `channel` if
/// named - and why they cannot be taken in. Only for whoever may change the session. Read through
/// the views, whether the session runs or not; one that does not is not started for it (issue
/// 659).
pub(super) async fn candidates(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    Query(query): Query<CandidatesQuery>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<CandidateResponse>>, ApiError> {
    let session = views(&state, &user).session(session_id).await?;
    let found = session.candidates(&NameMatch::Prefix(query.prefix), query.channel).await?;
    Ok(Json(found.into_iter().filter_map(CandidateResponse::of).collect()))
}

/// Takes a user or an agent into session `id` (issue 221), and with
/// `channel` into that channel at once: whoever may change the session, and
/// the channel. Answers the session as the snapshot shows it.
pub(super) async fn add_participant(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(payload): Json<AddSessionParticipantRequest>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let into = payload.channel.map(|channel| (channel, payload.history));
    let context = user.security_context();
    let adding = TakeIn::added(&context, session_id, payload.participant, into);
    state.kernel.procedures().run(adding).await?;
    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Lets the user or agent `aid` go from session `id` (issue 590): out of the session and every
/// channel of it, by whoever may change the session - who removes themselves leaves it, asked as
/// leaving (`Exit::removing`, issue 679). `404 participant_not_found` for one who takes part in
/// neither.
pub(super) async fn remove_participant(
    State(state): State<Arc<AppState>>,
    Path((session_id, ActorPath(participant))): Path<(SessionId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let removing = LetGo::removed(&context, session_id, participant, None);
    state.kernel.procedures().run(removing).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Takes participant `aid` - the authenticated user, or an agent of theirs - out of session `id`
/// and every channel of it by their own act (issue 590), without the right to change it.
pub(super) async fn leave_session(
    State(state): State<Arc<AppState>>,
    Path((session_id, ActorPath(participant))): Path<(SessionId, ActorPath)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let context = user.security_context();
    let leaving = LetGo::leaving(&context, session_id, participant, None);
    state.kernel.procedures().run(leaving).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Joins session `id` by the user's own act (issue 221) - the user, or
/// their own agent -, where its access list lets them, and with `channel`
/// that channel at once. `404` for a session they may neither join nor
/// read.
pub(super) async fn join_session(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(payload): Json<JoinSessionRequest>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let context = user.security_context();
    let participant = payload.participant.unwrap_or(context.principal_id);
    let joining = TakeIn::joining(&context, session_id, participant, payload.channel);
    state.kernel.procedures().run(joining).await?;
    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Session `id` as a list shows it to `user`: as the views reach it, the project its results go
/// to where they read it.
async fn listed(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: SessionId,
) -> Result<SessionResponse, ApiError> {
    Ok(views(state, user).session(id).await?.snapshot(Detail::empty()).await.into())
}

#[cfg(test)]
mod tests {
    use crate::routes::testing::{send, state, stopped_session_of_alice};
    use axum::http::{Method, StatusCode};
    use caelumora_domain::approval::{ApprovalRule, Reach, RuleDecision, ToolMatcher};
    use caelumora_kernel::session::view::Viewer;
    use caelumora_security::SecurityContext;
    use serde_json::json;

    /// Issue 659: an attribute of a session that does not run is changed without starting it, and
    /// the session is answered as it now stands.
    #[tokio::test]
    async fn an_attribute_of_a_stopped_session_is_changed_without_starting_it() {
        let state = state();
        let (api, cookie, session, _) = stopped_session_of_alice(&state).await;

        let uri = format!("/sessions/{}/language", session.0);
        let (status, answer) = send(&api, &cookie, Method::PUT, &uri, Some(json!("de"))).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["language"], "de", "{answer}");
        let views = state.kernel.views(Viewer::new(SecurityContext::system()));
        let read = views.session(session).await.unwrap();
        assert!(!read.runs(), "not started");
    }

    /// Issue 13: a rule that would allow is no rule a session keeps, answered `400 invalid_rule`.
    #[tokio::test]
    async fn a_rule_of_a_session_that_would_allow_is_answered_invalid_rule() {
        let state = state();
        let (api, cookie, session, _) = stopped_session_of_alice(&state).await;

        let matcher = ToolMatcher { tool: "test_tool".to_string(), arguments: Default::default() };
        let rule = ApprovalRule::new(matcher, RuleDecision::Allow, Reach::Everywhere, None);
        let rules = json!([rule.unwrap()]);
        let uri = format!("/sessions/{}/approval-rules", session.0);
        let (status, answer) = send(&api, &cookie, Method::PUT, &uri, Some(rules)).await;
        assert_eq!(
            (status, &answer["code"]),
            (StatusCode::BAD_REQUEST, &json!("invalid_rule")),
            "{answer}"
        );
    }
}
