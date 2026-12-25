//! A plugin's routes (issue 323).

use crate::state::AppState;
use axum::Router;
use std::sync::Arc;

/// The routes a plugin serves in the API, of its own. They are built with the state every handler
/// shares, from which they take what their handlers need - the plugin's manager among the kernel's
/// services - into a state of their own, and served behind the same authentication as the kernel's
/// routes (`routes::api`).
pub trait PluginRoutes: Send + Sync {
    /// Its routes, their state applied, below the path the API is served
    /// at.
    fn routes(&self, state: Arc<AppState>) -> Router;
}
