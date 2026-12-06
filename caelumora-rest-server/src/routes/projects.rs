//! Projects (issue 467): a user makes shared projects, names their members, shares and lifts
//! them; whoever may read a project - its owner, its members, whom its list names, the
//! participants of a session that lies in it - lists and reads it; its owner changes, deletes and
//! restores it. A session is put into a project, or taken out into its own, by whoever may change
//! the session.

use crate::auth::AuthenticatedUser;
use crate::error::{ApiError, Json, Path, Query};
use crate::routes::sessions::all_listed;
use crate::routes::{session_response, views};
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use caelumora_domain::project::ProjectId;
use caelumora_domain::session::SessionId;
use caelumora_domain::user::UserId;
use caelumora_kernel::controller::ProjectController;
use caelumora_kernel::procedure::project::{Delete, Lift, Purge, Restore};
use caelumora_kernel::procedure::session::Move;
use caelumora_kernel::project::ProjectSpec;
use caelumora_kernel::view::ProjectView;
use caelumora_rest_api::access::AccessEntry;
use caelumora_rest_api::deleted::{DeletedResponse, ListOptions};
use caelumora_rest_api::project::{
    CreateProjectRequest, LiftProjectRequest, ProjectResponse, RenameProjectRequest,
    SessionProjectRequest,
};
use caelumora_rest_api::scope::ItemDescriptionRequest;
use caelumora_rest_api::session::{SessionResponse, SessionSnapshot};
use std::sync::Arc;

/// The shared projects the user reaches - or, with `?deleted=true`, those deleted they may read
/// as such.
pub(super) async fn list_projects(
    State(state): State<Arc<AppState>>,
    Query(options): Query<ListOptions>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    let views = views(&state, &user);
    if options.deleted {
        let deleted = views.deleted::<ProjectView>().await?;
        return Ok(Json(deleted.into_iter().map(DeletedResponse::from).collect::<Vec<_>>())
            .into_response());
    }
    let projects = views.entities::<ProjectView>().await?;
    let mut listed = Vec::with_capacity(projects.len());
    for project in projects {
        listed.push(ProjectResponse::from(project.snapshot().await));
    }
    Ok(Json(listed).into_response())
}

/// Makes a shared project of the user's, in their scope or the global one.
pub(super) async fn create_project(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Json(request): Json<CreateProjectRequest>,
) -> Result<(StatusCode, Json<ProjectResponse>), ApiError> {
    let scope = request.scope.of_user(user.id).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "A project of a session's scope is its own, made with it",
        )
    })?;
    let made = state
        .kernel
        .project_manager()
        .create(
            &user.security_context(),
            ProjectSpec {
                description: request.description,
                ..ProjectSpec::new(request.name, scope)
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(readable(&state, &user, made.id).await?)))
}

/// Project `id`, as the user sees it.
pub(super) async fn get_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
) -> Result<Json<ProjectResponse>, ApiError> {
    Ok(Json(readable(&state, &user, project_id).await?))
}

pub(super) async fn rename_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
    Json(request): Json<RenameProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    controller(&state, &user, project_id)
        .await?
        .update_name(&user.security_context(), &request.name)
        .await?;
    Ok(Json(readable(&state, &user, project_id).await?))
}

/// Says what the project is for; `null` or empty takes it away.
pub(super) async fn describe_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
    Json(request): Json<ItemDescriptionRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    controller(&state, &user, project_id)
        .await?
        .update_description(&user.security_context(), request.description.as_deref())
        .await?;
    Ok(Json(readable(&state, &user, project_id).await?))
}

/// Makes the users the body names the members of the project, replacing who was among them.
pub(super) async fn set_members(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
    Json(members): Json<Vec<UserId>>,
) -> Result<Json<ProjectResponse>, ApiError> {
    controller(&state, &user, project_id)
        .await?
        .update_members(&user.security_context(), members)
        .await?;
    Ok(Json(readable(&state, &user, project_id).await?))
}

/// Gives the project the access list in the body, replacing the one it had: its owner's act.
pub(super) async fn set_access(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
    Json(entries): Json<Vec<AccessEntry>>,
) -> Result<Json<ProjectResponse>, ApiError> {
    let acl =
        AccessEntry::acl_of(entries).map_err(|e| ApiError::bad_request("invalid_access", e))?;
    controller(&state, &user, project_id)
        .await?
        .update_access(&user.security_context(), acl)
        .await?;
    Ok(Json(readable(&state, &user, project_id).await?))
}

/// Lifts a session's own project into the user's scope or the global one, under a name of its
/// own: a shared project then, with the session in it.
pub(super) async fn lift_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
    Json(request): Json<LiftProjectRequest>,
) -> Result<Json<ProjectResponse>, ApiError> {
    let scope = request.scope.of_user(user.id).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "A project is lifted into its owner's scope or the global one",
        )
    })?;
    let lifting = Lift::new(&user.security_context(), project_id, &request.name, scope);
    state.kernel.procedures().run(lifting).await?;
    Ok(Json(readable(&state, &user, project_id).await?))
}

/// Deletes the project, with the sessions that lie in it and what lies in its scope: kept until
/// it is purged.
pub(super) async fn delete_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let deleting = Delete::new(&user.security_context(), project_id);
    match state.kernel.procedures().run(deleting).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "project_not_found",
            format!("There is no project {project_id}"),
        )),
    }
}

/// Restores the deleted project, with what went with it as far as the user may; `409` if another
/// took its name meanwhile.
pub(super) async fn restore_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
) -> Result<Json<ProjectResponse>, ApiError> {
    let restoring = Restore::new(&user.security_context(), project_id);
    state.kernel.procedures().run(restoring).await?;
    Ok(Json(readable(&state, &user, project_id).await?))
}

/// Removes the deleted project for good, with what went with it - as the policy allows, by
/// default the system's alone.
pub(super) async fn purge_project(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let purging = Purge::new(&user.security_context(), project_id);
    match state.kernel.procedures().run(purging).await? {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "project_not_found",
            format!("There is no deleted project {project_id}"),
        )),
    }
}

/// The sessions that lie in project `id` and the user may read, as `GET /sessions` lists them.
pub(super) async fn project_sessions(
    State(state): State<Arc<AppState>>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<SessionResponse>>, ApiError> {
    let sessions = views(&state, &user).entity::<ProjectView>(project_id).await?.sessions().await?;
    Ok(Json(all_listed(sessions).await))
}

/// Puts the session into the shared project the body names: whoever may change the session and
/// read the project.
pub(super) async fn put_into_project(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(request): Json<SessionProjectRequest>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    update_project(&state, &user, session_id, Some(request.project_id)).await
}

/// Takes the session out of the project it lies in, into its own.
pub(super) async fn take_out_of_project(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
) -> Result<Json<SessionSnapshot>, ApiError> {
    update_project(&state, &user, session_id, None).await
}

async fn update_project(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    session_id: SessionId,
    project: Option<ProjectId>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let moving = Move::new(&user.security_context(), session_id, project);
    state.kernel.procedures().run(moving).await?;
    Ok(Json(session_response(state, user, session_id).await?))
}

/// The controller of project `id`, through which what it is changes, if the user may read the
/// project (issue 659); whoever changes it is asked as they do.
async fn controller(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: ProjectId,
) -> Result<Arc<ProjectController>, ApiError> {
    let context = user.security_context();
    Ok(state.kernel.controller_manager().project_controller(&context, id).await?)
}

/// Project `id` as the user sees it.
async fn readable(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: ProjectId,
) -> Result<ProjectResponse, ApiError> {
    let project = views(state, user).entity::<ProjectView>(id).await?;
    Ok(project.snapshot().await.into())
}
