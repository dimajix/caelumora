use crate::auth::AuthenticatedUser;
use crate::error::{ApiError, Json};
use crate::routes::views;
use crate::state::AppState;
use axum::extract::State;
use caelumora_kernel::session::view::{EntityView, TemplateView};
use caelumora_rest_api::template::TemplateResponse;
use std::sync::Arc;

/// The session templates the user may start a session from - what a client
/// offers, not the templates themselves (issue 106).
pub(super) async fn list_templates(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
) -> Result<Json<Vec<TemplateResponse>>, ApiError> {
    let templates = views(&state, &user).entities::<TemplateView>().await.map_err(|e| {
        ApiError::internal("templates_unavailable", "listing the session templates", &e.into())
    })?;
    let mut templates: Vec<TemplateResponse> =
        templates.iter().map(|template| TemplateResponse::from(template.entity())).collect();
    // Sorted by name: the store lists in no particular order (the JSON store
    // in its directory's), and clients should see the same order every time.
    templates.sort_by(|l, r| l.name.cmp(&r.name));
    Ok(Json(templates))
}
