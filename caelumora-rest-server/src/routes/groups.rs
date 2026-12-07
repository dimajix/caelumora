//! Groups (issue 286): a user makes teams, names their members and shares
//! workspaces and artifacts with them by naming a team in an access list.
//! Whoever may read a group - its owner and its members - lists and reads
//! it; its owner renames it, sets its members, deletes and restores it. The
//! participants of a session or a channel are a group too, read here but
//! changed only by taking part.
use crate::auth::AuthenticatedUser;
use crate::error::{ApiError, Json, Path, Query};
use crate::routes::views;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use caelumora_domain::group::GroupId;
use caelumora_domain::user::UserId;
use caelumora_kernel::group::GroupSpec;
use caelumora_kernel::view::GroupView;
use caelumora_rest_api::deleted::{DeletedResponse, ListOptions};
use caelumora_rest_api::group::{CreateGroupRequest, GroupResponse, RenameGroupRequest};
use std::sync::Arc;

/// The teams the user owns or belongs to - or, with `?deleted=true`, those
/// they deleted.
pub(super) async fn list_groups(
    State(state): State<Arc<AppState>>,
    Query(options): Query<ListOptions>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    let views = views(&state, &user);
    if options.deleted {
        let deleted = views.deleted::<GroupView>().await?;
        return Ok(Json(deleted.into_iter().map(DeletedResponse::from).collect::<Vec<_>>())
            .into_response());
    }
    let groups = views.entities::<GroupView>().await?;
    let mut listed = Vec::with_capacity(groups.len());
    for group in groups {
        listed.push(GroupResponse::from(group.snapshot().await));
    }
    Ok(Json(listed).into_response())
}

/// Makes a team of the user's, in their scope or the global one.
pub(super) async fn create_group(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Json(request): Json<CreateGroupRequest>,
) -> Result<(StatusCode, Json<GroupResponse>), ApiError> {
    let scope = request.scope.of_user(user.id).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "A group of a session's scope is its participants, made with it",
        )
    })?;
    let made = state
        .kernel
        .group_manager()
        .create(&user.security_context(), GroupSpec::new(request.name, scope))
        .await?;
    Ok((StatusCode::CREATED, Json(readable(&state, &user, made.id).await?)))
}

/// Group `id`, with its members.
pub(super) async fn get_group(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<GroupId>,
    user: AuthenticatedUser,
) -> Result<Json<GroupResponse>, ApiError> {
    Ok(Json(readable(&state, &user, group_id).await?))
}

pub(super) async fn rename_group(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<GroupId>,
    user: AuthenticatedUser,
    Json(request): Json<RenameGroupRequest>,
) -> Result<Json<GroupResponse>, ApiError> {
    let ctx = user.security_context();
    let team = state.kernel.controller_manager().team_controller(&ctx, group_id).await?;
    team.set_name(&ctx, &request.name).await?;
    Ok(Json(readable(&state, &user, group_id).await?))
}

/// Makes the users the body names the members of the team, replacing who
/// was in it.
pub(super) async fn set_members(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<GroupId>,
    user: AuthenticatedUser,
    Json(members): Json<Vec<UserId>>,
) -> Result<Json<GroupResponse>, ApiError> {
    let ctx = user.security_context();
    let team = state.kernel.controller_manager().team_controller(&ctx, group_id).await?;
    team.set_members(&ctx, members).await?;
    Ok(Json(readable(&state, &user, group_id).await?))
}

/// Deletes the team: kept until it is purged; who it was shared with
/// through it reads it no longer.
pub(super) async fn delete_group(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<GroupId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let deleted = state.kernel.group_manager().delete(&user.security_context(), group_id).await?;
    match deleted {
        true => Ok(StatusCode::NO_CONTENT),
        false => {
            Err(ApiError::not_found("group_not_found", format!("There is no group {group_id}")))
        }
    }
}

/// Restores the deleted team; `409` if another took its name meanwhile.
pub(super) async fn restore_group(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<GroupId>,
    user: AuthenticatedUser,
) -> Result<Json<GroupResponse>, ApiError> {
    state.kernel.group_manager().restore(&user.security_context(), group_id).await?;
    Ok(Json(readable(&state, &user, group_id).await?))
}

/// Removes the deleted team for good - as the policy allows, by default the
/// system's alone.
pub(super) async fn purge_group(
    State(state): State<Arc<AppState>>,
    Path(group_id): Path<GroupId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let purged = state.kernel.group_manager().purge(&user.security_context(), group_id).await?;
    match purged {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "group_not_found",
            format!("There is no deleted group {group_id}"),
        )),
    }
}

/// Group `id` as the user sees it.
async fn readable(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: GroupId,
) -> Result<GroupResponse, ApiError> {
    let group = views(state, user).entity::<GroupView>(id).await?;
    Ok(group.snapshot().await.into())
}
