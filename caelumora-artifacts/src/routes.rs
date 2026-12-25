//! Artifacts (issue 271) in the API: their owner describes, shares, deletes and restores theirs;
//! whoever the artifact's list lets read it reads the versions whose own list lets them as well
//! (issues 23, 316), by the artifact, never through a channel - a channel lists what was published
//! in it, a project what lies in it (issue 467). A version is downloaded as an attachment
//! (`routes::attachment_response`), named as its artifact. Served behind the kernel's login
//! (`PluginRoutes`), each handler with the `ArtifactManager` in its state.

use crate::artifact::{ArtifactId, VersionAccess};
use crate::extension::ArtifactError;
use crate::manager::ArtifactManager;
use crate::view::{ArtifactChannelViews, ArtifactProjectViews, ArtifactView};
use crate::wire::{ArtifactResponse, ShareOptions};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::project::ProjectId;
use caelumora_domain::session::SessionId;
use caelumora_kernel::session::view::EntityView;
use caelumora_kernel::session::view::ProjectView;
use caelumora_rest_api::access::AccessEntry;
use caelumora_rest_api::deleted::{DeletedResponse, ListOptions};
use caelumora_rest_api::scope::ItemDescriptionRequest;
use caelumora_rest_server::auth::AuthenticatedUser;
use caelumora_rest_server::error::{ApiError, Json, Path, Query};
use caelumora_rest_server::plugin::PluginRoutes;
use caelumora_rest_server::routes::{attachment_response, channel_view, views};
use caelumora_rest_server::state::AppState;
use std::sync::Arc;

/// What the handlers of artifacts share: the state of every handler, and the one owner of
/// artifacts, taken from the kernel when the routes are built.
#[derive(Clone)]
struct Artifacts {
    app: Arc<AppState>,
    manager: Arc<ArtifactManager>,
}

/// The routes of artifacts, which serve the manager the plugin offers the kernel
/// (`ArtifactsPlugin`).
///
/// They are a type of their own, where the skills and the notes serve theirs by their plugin: the
/// plugin of artifacts is made of its section as the program composes its platform, so that the
/// list of routes cannot hold the same value.
#[derive(Debug)]
pub struct ArtifactRoutes;

impl PluginRoutes for ArtifactRoutes {
    fn routes(&self, app: Arc<AppState>) -> Router {
        // Without the plugin joined to the program there are no artifacts to serve.
        let Some(manager) = app.kernel.services().get::<ArtifactManager>().map(Arc::clone) else {
            tracing::error!(
                "The artifacts serve no routes: the program was built without the plugin"
            );
            return Router::new();
        };
        Router::new()
            .route("/artifacts", get(list_artifacts))
            .route("/artifacts/{id}", get(get_artifact).delete(delete_artifact))
            .route("/artifacts/{id}/description", put(describe_artifact))
            .route("/artifacts/{id}/restore", post(restore_artifact))
            .route("/artifacts/{id}/purge", post(purge_artifact))
            .route("/artifacts/{id}/access", put(set_access))
            .route("/artifacts/{id}/versions/{n}/content", get(download_version))
            .route("/sessions/{id}/channels/{cid}/artifacts", get(channel_artifacts))
            .route("/projects/{id}/artifacts", get(project_artifacts))
            .with_state(Artifacts { app, manager })
    }
}

/// How the API answers what went wrong with an artifact.
impl From<ArtifactError> for ApiError {
    fn from(error: ArtifactError) -> Self {
        let detail = error.to_string();
        match error {
            ArtifactError::NotFound(_) => Self::not_found("artifact_not_found", detail),
            ArtifactError::VersionNotFound { .. } => Self::not_found("version_not_found", detail),
            ArtifactError::NotConfigured => Self::bad_request("artifacts_not_configured", detail),
            ArtifactError::StorageNotCleared(_) => Self::bad_request("storage_not_cleared", detail),
            ArtifactError::ClassifiedOtherwise(_) => Self::conflict("classified_otherwise", detail),
            ArtifactError::Invalid(e) => e.into(),
            ArtifactError::Content(e) => e.into(),
            ArtifactError::StorageGone(e) => e.into(),
            ArtifactError::Store(e) => e.into(),
            // A name not in a project's scope - which the publisher vouches for, and which a stored
            // document has -, a kernel without artifacts: not the client's request.
            ArtifactError::InvalidScope | ArtifactError::NotJoined => {
                Self::internal("internal_error", "the request", &error.into())
            }
        }
    }
}

/// The artifacts the user may read anything of - their own and those
/// shared with them - or, with `?deleted=true`, those they deleted.
async fn list_artifacts(
    State(state): State<Artifacts>,
    Query(options): Query<ListOptions>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    let views = views(&state.app, &user);
    if options.deleted {
        let deleted = views.deleted::<ArtifactView>().await?;
        return Ok(Json(deleted.into_iter().map(DeletedResponse::from).collect::<Vec<_>>())
            .into_response());
    }
    Ok(Json(listed(views.entities::<ArtifactView>().await?).await).into_response())
}

/// Artifact `id`, with the versions the user may read.
async fn get_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
) -> Result<Json<ArtifactResponse>, ApiError> {
    Ok(Json(owned(&state, &user, artifact_id).await?))
}

/// Version `number` of artifact `id`: whoever its list or the version's
/// lets read it (issue 23).
async fn download_version(
    State(state): State<Artifacts>,
    Path((artifact_id, number)): Path<(ArtifactId, u32)>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    let artifact = views(&state.app, &user).entity::<ArtifactView>(artifact_id).await?;
    let (size, content) = artifact.content(number).await?;
    Ok(attachment_response(size, content, artifact.entity().name.as_str()))
}

/// Says what the artifact is; `null` or empty takes it away.
async fn describe_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
    Json(request): Json<ItemDescriptionRequest>,
) -> Result<Json<ArtifactResponse>, ApiError> {
    let ctx = user.security_context();
    let artifact = state.manager.controller(&ctx, artifact_id).await?;
    artifact.set_description(&ctx, request.description.as_deref()).await?;
    Ok(Json(owned(&state, &user, artifact_id).await?))
}

/// Deletes the artifact: kept, with its content, until it is purged.
async fn delete_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let deleted = state.manager.delete(&user.security_context(), artifact_id).await?;
    match deleted {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "artifact_not_found",
            format!("There is no artifact {artifact_id}"),
        )),
    }
}

/// Restores the deleted artifact; `409` if another took its name meanwhile.
async fn restore_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
) -> Result<Json<ArtifactResponse>, ApiError> {
    state.manager.restore(&user.security_context(), artifact_id).await?;
    Ok(Json(owned(&state, &user, artifact_id).await?))
}

/// Removes the deleted artifact for good, its content first - as the
/// policy allows, by default the system's alone.
async fn purge_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let purged = state.manager.purge(&user.security_context(), artifact_id).await?;
    match purged {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "artifact_not_found",
            format!("There is no deleted artifact {artifact_id}"),
        )),
    }
}

/// The artifacts with a version published in the channel, each with those
/// versions, as a reader of the channel sees them.
async fn channel_artifacts(
    State(state): State<Artifacts>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<ArtifactResponse>>, ApiError> {
    let channel = channel_view(&state.app, &user, session_id, channel_id).await?;
    Ok(Json(listed(channel.artifacts().await?).await))
}

/// The artifacts that lie in project `id` and the user may read (issue 467), each with the
/// versions they may read: a member reads every artifact, and the versions published where they
/// took part.
async fn project_artifacts(
    State(state): State<Artifacts>,
    Path(project_id): Path<ProjectId>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<ArtifactResponse>>, ApiError> {
    let project = views(&state.app, &user).entity::<ProjectView>(project_id).await?;
    Ok(Json(listed(project.artifacts().await?).await))
}

/// Gives the artifact the access list in the body (issues 23, 316),
/// replacing the one it had: its owner's act. Whom it newly names reads
/// every version there is as well, unless `?versions=false`.
async fn set_access(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    Query(options): Query<ShareOptions>,
    user: AuthenticatedUser,
    Json(entries): Json<Vec<AccessEntry>>,
) -> Result<Json<ArtifactResponse>, ApiError> {
    let acl =
        AccessEntry::acl_of(entries).map_err(|e| ApiError::bad_request("invalid_access", e))?;
    let ctx = user.security_context();
    let artifact = state.manager.controller(&ctx, artifact_id).await?;
    let versions = if options.versions { VersionAccess::Handed } else { VersionAccess::Kept };
    artifact.set_access(&ctx, acl, versions).await?;
    Ok(Json(owned(&state, &user, artifact_id).await?))
}

/// `artifacts` as listed: each as the user sees it, without where its versions were published.
async fn listed(artifacts: Vec<ArtifactView>) -> Vec<ArtifactResponse> {
    let mut listed = Vec::with_capacity(artifacts.len());
    for artifact in artifacts {
        listed.push(ArtifactResponse::from(artifact.snapshot().await));
    }
    listed
}

/// Artifact `id`, as the user sees it, with where its versions were
/// published.
async fn owned(
    state: &Artifacts,
    user: &AuthenticatedUser,
    id: ArtifactId,
) -> Result<ArtifactResponse, ApiError> {
    let artifact = views(&state.app, user).entity::<ArtifactView>(id).await?;
    Ok(ArtifactResponse::from(artifact.snapshot_with_publications().await))
}
