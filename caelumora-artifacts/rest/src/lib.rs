//! Artifacts in the API, the routes of the REST server: their owner describes, shares, deletes and
//! restores theirs.
//!
//! Whoever the artifact's list lets read it reads the versions whose own list lets them as well,
//! by the artifact, never through a channel: a channel lists what was published in it, a project
//! what lies in it. A version is downloaded as an attachment (`routes::attachment_response`), named
//! as its artifact. Served behind the kernel's login (`ArtifactsRoutes`, a `PluginRoutes`), each
//! handler with the `ArtifactManager` in its state.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::Router;
use caelumora_artifacts::manager::ArtifactManager;
use caelumora_artifacts::view::{ArtifactChannelViews, ArtifactProjectViews, ArtifactView};
use caelumora_artifacts_domain::artifact::{ArtifactId, VersionAccess};
use caelumora_artifacts_domain::extension::ArtifactError;
use caelumora_artifacts_domain::wire::{ArtifactResponse, ShareOptions};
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

/// The routes of the artifacts, which the program serves among those of its plugins.
#[derive(Debug, Default)]
pub struct ArtifactsRoutes;

impl PluginRoutes for ArtifactsRoutes {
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
fn api_error(error: ArtifactError) -> ApiError {
    let detail = error.to_string();
    match error {
        ArtifactError::NotFound(_) => ApiError::not_found("artifact_not_found", detail),
        ArtifactError::VersionNotFound { .. } => ApiError::not_found("version_not_found", detail),
        ArtifactError::NotConfigured => ApiError::bad_request("artifacts_not_configured", detail),
        ArtifactError::StorageNotCleared(_) => ApiError::bad_request("storage_not_cleared", detail),
        ArtifactError::ClassifiedOtherwise(_) => ApiError::conflict("classified_otherwise", detail),
        ArtifactError::Invalid(e) => e.into(),
        ArtifactError::Content(e) => e.into(),
        ArtifactError::StorageGone(e) => e.into(),
        ArtifactError::Store(e) => e.into(),
        // A name not in a project's scope (which the publisher vouches for, and which a stored
        // document has), a kernel without artifacts: not the client's request.
        ArtifactError::InvalidScope | ArtifactError::NotJoined => {
            ApiError::internal("internal_error", "the request", &error.into())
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
    let (size, content) = artifact.content(number).await.map_err(api_error)?;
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
    let artifact = state.manager.controller(&ctx, artifact_id).await.map_err(api_error)?;
    artifact.set_description(&ctx, request.description.as_deref()).await.map_err(api_error)?;
    Ok(Json(owned(&state, &user, artifact_id).await?))
}

/// Deletes the artifact: kept, with its content, until it is purged.
async fn delete_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let deleted =
        state.manager.delete(&user.security_context(), artifact_id).await.map_err(api_error)?;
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
    state.manager.restore(&user.security_context(), artifact_id).await.map_err(api_error)?;
    Ok(Json(owned(&state, &user, artifact_id).await?))
}

/// Removes the deleted artifact for good, its content first - as the
/// policy allows, by default the system's alone.
async fn purge_artifact(
    State(state): State<Artifacts>,
    Path(artifact_id): Path<ArtifactId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let purged =
        state.manager.purge(&user.security_context(), artifact_id).await.map_err(api_error)?;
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
    let artifact = state.manager.controller(&ctx, artifact_id).await.map_err(api_error)?;
    let versions = if options.versions { VersionAccess::Handed } else { VersionAccess::Kept };
    artifact.set_access(&ctx, acl, versions).await.map_err(api_error)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use caelumora_api::error::{ContentError, StorageGone};
    use caelumora_domain::security::Refused;
    use caelumora_domain::store::StoreError;
    use serde_json::Value;

    /// What the API answers for what went wrong with an artifact: its status and its code.
    #[tokio::test]
    async fn an_artifacts_errors_answer_with_status_and_code() {
        async fn answer(error: ArtifactError) -> (u16, String) {
            let response = api_error(error).into_response();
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
        assert_eq!(
            answer(ArtifactError::NotJoined).await.0,
            500,
            "nor a kernel without the plugin"
        );
    }
}
