//! Workspaces (issue 253): its owner lists, makes, changes, shares, deletes and restores theirs;
//! whoever its access list lets reads its files, or changes them (issue 23) - by the workspace,
//! never through a channel. A process of its shell is ended through the channel it was started in
//! (issue 294), by whoever may change the files there.
//!
//! Downloads are always served as attachments (`routes::attachment_response`),
//! never inline: a file of a workspace is anybody's content, and HTML or SVG
//! would otherwise run in the web UI's origin (issue 208).

use crate::auth::AuthenticatedUser;
use crate::error::{ApiError, Json, Path, Query};
use crate::routes::{attachment_response, channel_response, open_channel, session_response, views};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use caelumora_api::workspace::files::{
    FileEntry, WorkspaceFiles, WorkspaceFilesReader, WorkspacePath,
};
use caelumora_api::workspace::StorageError;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::session::SessionId;
use caelumora_domain::workspace::{ProcessState, WorkspaceId};
use caelumora_kernel::controller::WorkspaceController;
use caelumora_kernel::procedure::session::{AttachWorkspace, DetachWorkspace};
use caelumora_kernel::view::WorkspaceView;
use caelumora_kernel::workspace::WorkspaceSpec;
use caelumora_rest_api::access::AccessEntry;
use caelumora_rest_api::channel::ChannelResponse;
use caelumora_rest_api::deleted::{DeletedResponse, ListOptions};
use caelumora_rest_api::scope::ItemDescriptionRequest;
use caelumora_rest_api::session::SessionSnapshot;
use caelumora_rest_api::workspace::{
    AttachWorkspaceRequest, CreateWorkspaceRequest, FileResponse, FilesQuery,
    RenameWorkspaceRequest, StorageResponse, UsesWorkspaceRequest, WorkspaceResponse,
};
use futures::TryStreamExt;
use std::io::Error;
use std::sync::Arc;

/// The user's own workspaces - or, with `?deleted=true`, those they
/// deleted.
pub(super) async fn list_workspaces(
    State(state): State<Arc<AppState>>,
    Query(options): Query<ListOptions>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    let views = views(&state, &user);
    if options.deleted {
        let deleted = views.deleted::<WorkspaceView>().await?;
        return Ok(Json(deleted.into_iter().map(DeletedResponse::from).collect::<Vec<_>>())
            .into_response());
    }
    let workspaces = views.entities::<WorkspaceView>().await?;
    let mut listed = Vec::with_capacity(workspaces.len());
    for workspace in workspaces {
        listed.push(WorkspaceResponse::from(workspace.snapshot().await));
    }
    Ok(Json(listed).into_response())
}

/// The storages a workspace can be made in, by name.
pub(super) async fn list_storages(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
) -> Json<Vec<StorageResponse>> {
    Json(
        state
            .kernel
            .workspace_manager()
            .storages()
            .map(|(name, has_shell)| StorageResponse { name: name.to_string(), has_shell })
            .collect(),
    )
}

/// Makes a workspace of the user's, in their scope or the global one.
pub(super) async fn create_workspace(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Json(request): Json<CreateWorkspaceRequest>,
) -> Result<(StatusCode, Json<WorkspaceResponse>), ApiError> {
    let scope = request.scope.of_user(user.id).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_scope",
            "A workspace of a session's scope is made with the session",
        )
    })?;
    let mut spec = WorkspaceSpec {
        description: request.description,
        ..WorkspaceSpec::new(request.name, scope, request.storage)
    };
    if let Some(classification) = request.classification {
        spec.classification = classification;
    }
    let made = state.kernel.workspace_manager().create(&user.security_context(), spec).await?;
    Ok((StatusCode::CREATED, Json(owned(&state, &user, made.id).await?)))
}

/// The user's workspace `id` as they see it.
pub(super) async fn get_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
) -> Result<Json<WorkspaceResponse>, ApiError> {
    Ok(Json(owned(&state, &user, workspace_id).await?))
}

pub(super) async fn rename_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
    Json(request): Json<RenameWorkspaceRequest>,
) -> Result<Json<WorkspaceResponse>, ApiError> {
    controller(&state, &user, workspace_id)
        .await?
        .update_name(&user.security_context(), &request.name)
        .await?;
    Ok(Json(owned(&state, &user, workspace_id).await?))
}

/// Says what the workspace holds; `null` or empty takes it away.
pub(super) async fn describe_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
    Json(request): Json<ItemDescriptionRequest>,
) -> Result<Json<WorkspaceResponse>, ApiError> {
    controller(&state, &user, workspace_id)
        .await?
        .update_description(&user.security_context(), request.description.as_deref())
        .await?;
    Ok(Json(owned(&state, &user, workspace_id).await?))
}

/// Reclassifies the workspace as a whole: lowering releases every file.
pub(super) async fn reclassify_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
    Json(classification): Json<Classification>,
) -> Result<Json<WorkspaceResponse>, ApiError> {
    controller(&state, &user, workspace_id)
        .await?
        .update_classification(&user.security_context(), classification)
        .await?;
    Ok(Json(owned(&state, &user, workspace_id).await?))
}

/// Deletes the workspace: kept, with its files, until it is purged.
pub(super) async fn delete_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let deleted =
        state.kernel.workspace_manager().delete(&user.security_context(), workspace_id).await?;
    match deleted {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "workspace_not_found",
            format!("There is no workspace {workspace_id}"),
        )),
    }
}

/// Restores the deleted workspace; `409` if another took its name meanwhile.
pub(super) async fn restore_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
) -> Result<Json<WorkspaceResponse>, ApiError> {
    state.kernel.workspace_manager().restore(&user.security_context(), workspace_id).await?;
    Ok(Json(owned(&state, &user, workspace_id).await?))
}

/// Removes the deleted workspace for good, its files first - as the policy
/// allows, by default the system's alone.
pub(super) async fn purge_workspace(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    let purged =
        state.kernel.workspace_manager().purge(&user.security_context(), workspace_id).await?;
    match purged {
        true => Ok(StatusCode::NO_CONTENT),
        false => Err(ApiError::not_found(
            "workspace_not_found",
            format!("There is no deleted workspace {workspace_id}"),
        )),
    }
}

/// Lists a directory of workspace `id`: whoever may read it (issue 23).
pub(super) async fn files(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    Query(query): Query<FilesQuery>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<FileResponse>>, ApiError> {
    list(reader(&state, &user, workspace_id).await?.as_ref(), &query.path).await
}

pub(super) async fn download_file(
    State(state): State<Arc<AppState>>,
    Path((workspace_id, path)): Path<(WorkspaceId, String)>,
    user: AuthenticatedUser,
) -> Result<Response, ApiError> {
    download(reader(&state, &user, workspace_id).await?.as_ref(), &path).await
}

/// Writes a file of workspace `id`: whoever may change its files.
pub(super) async fn upload_file(
    State(state): State<Arc<AppState>>,
    Path((workspace_id, path)): Path<(WorkspaceId, String)>,
    user: AuthenticatedUser,
    body: Body,
) -> Result<StatusCode, ApiError> {
    upload(files_to_change(&state, &user, workspace_id).await?.as_ref(), &path, body).await
}

pub(super) async fn delete_file(
    State(state): State<Arc<AppState>>,
    Path((workspace_id, path)): Path<(WorkspaceId, String)>,
    user: AuthenticatedUser,
) -> Result<StatusCode, ApiError> {
    remove(files_to_change(&state, &user, workspace_id).await?.as_ref(), &path).await
}

/// Gives the workspace the access list in the body (issue 23), replacing
/// the one it had: its owner's act.
pub(super) async fn set_access(
    State(state): State<Arc<AppState>>,
    Path(workspace_id): Path<WorkspaceId>,
    user: AuthenticatedUser,
    Json(entries): Json<Vec<AccessEntry>>,
) -> Result<Json<WorkspaceResponse>, ApiError> {
    let acl =
        AccessEntry::acl_of(entries).map_err(|e| ApiError::bad_request("invalid_access", e))?;
    controller(&state, &user, workspace_id)
        .await?
        .update_access(&user.security_context(), acl)
        .await?;
    Ok(Json(owned(&state, &user, workspace_id).await?))
}

/// Attaches the user's workspace to the session: its owner's act, into a
/// session they may change.
pub(super) async fn attach_workspace(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
    Json(request): Json<AttachWorkspaceRequest>,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let context = user.security_context();
    let attaching = AttachWorkspace::new(&context, session_id, request.workspace_id, request.share);
    state.kernel.procedures().run(attaching).await?;
    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Takes the attached workspace away from the session; it shares nothing.
pub(super) async fn detach_workspace(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<SessionId>,
    user: AuthenticatedUser,
) -> Result<Json<SessionSnapshot>, ApiError> {
    let detaching = DetachWorkspace::new(&user.security_context(), session_id);
    state.kernel.procedures().run(detaching).await?;
    Ok(Json(session_response(&state, &user, session_id).await?))
}

/// Sets whether the channel uses the session's workspace: whoever may
/// change the channel.
pub(super) async fn set_uses_workspace(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id)): Path<(SessionId, ChannelId)>,
    user: AuthenticatedUser,
    Json(request): Json<UsesWorkspaceRequest>,
) -> Result<Json<ChannelResponse>, ApiError> {
    let (_, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let context = user.security_context();
    let changing = channel.controller().update_uses_workspace(&context, request.uses);
    changing.await?;
    Ok(Json(channel_response(&state, &user, session_id, channel_id).await?))
}

/// Ends process `process_id` of the workspace's shell, started in the channel (issue 294): whoever
/// may change the workspace's files there. Answers how the process stands, with what it printed.
pub(super) async fn kill_process(
    State(state): State<Arc<AppState>>,
    Path((session_id, channel_id, process_id)): Path<(SessionId, ChannelId, String)>,
    user: AuthenticatedUser,
) -> Result<Json<ProcessState>, ApiError> {
    let (session, channel) = open_channel(&state, &user, session_id, channel_id).await?;
    let (_, shell) = session
        .workspace()?
        .shell_in(&user.security_context(), &session.session(), &channel.channel())
        .await?;
    // Where its storage gives no shell, no process is known there.
    let shell = shell.ok_or_else(|| StorageError::UnknownProcess(process_id.clone()))?;
    Ok(Json(shell.kill(&process_id, 0).await?))
}

/// The controller of workspace `id`, through which what it is changes and its files are reached
/// directly (issue 344), if the user may read the workspace (issue 659); whoever changes it is
/// asked as they do.
async fn controller(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: WorkspaceId,
) -> Result<Arc<WorkspaceController>, ApiError> {
    let context = user.security_context();
    Ok(state.kernel.controller_manager().workspace_controller(&context, id).await?)
}

/// The user's workspace `id`, as they see it.
async fn owned(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: WorkspaceId,
) -> Result<WorkspaceResponse, ApiError> {
    let workspace = views(state, user).entity::<WorkspaceView>(id).await?;
    Ok(workspace.snapshot().await.into())
}

/// The files of workspace `id` to read, through a reader that changes nothing (issues 23, 516).
async fn reader(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: WorkspaceId,
) -> Result<Arc<dyn WorkspaceFilesReader>, ApiError> {
    Ok(controller(state, user, id).await?.reader(&user.security_context()).await?)
}

/// The files of workspace `id`, to change them (issue 23).
async fn files_to_change(
    state: &Arc<AppState>,
    user: &AuthenticatedUser,
    id: WorkspaceId,
) -> Result<Arc<dyn WorkspaceFiles>, ApiError> {
    Ok(controller(state, user, id).await?.files(&user.security_context()).await?)
}

/// `text` as a path inside the workspace.
fn path(text: &str) -> Result<WorkspacePath, ApiError> {
    Ok(WorkspacePath::parse(text)?)
}

async fn list(
    files: &dyn WorkspaceFilesReader,
    dir: &str,
) -> Result<Json<Vec<FileResponse>>, ApiError> {
    let entries = files.list(&path(dir)?).await?;
    Ok(Json(entries.into_iter().map(file_response).collect()))
}

/// The file, streamed, as an attachment under its name.
async fn download(files: &dyn WorkspaceFilesReader, file: &str) -> Result<Response, ApiError> {
    let file = path(file)?;
    let (size, content) = files.read(&file).await?;
    Ok(attachment_response(size, content, file.file_name().unwrap_or("file")))
}

/// The request's body as the file, replacing what was there; `201`.
async fn upload(
    files: &dyn WorkspaceFiles,
    file: &str,
    body: Body,
) -> Result<StatusCode, ApiError> {
    let content = Box::pin(body.into_data_stream().map_err(Error::other));
    files.write(&path(file)?, content).await?;
    Ok(StatusCode::CREATED)
}

async fn remove(files: &dyn WorkspaceFiles, file: &str) -> Result<StatusCode, ApiError> {
    files.delete(&path(file)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `entry` of a directory as the API shows it.
fn file_response(entry: FileEntry) -> FileResponse {
    FileResponse {
        name: entry.name,
        is_dir: entry.is_dir,
        size: entry.size,
        modified: entry.modified,
    }
}
