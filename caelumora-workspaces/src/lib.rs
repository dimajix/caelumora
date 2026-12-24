//! Workspaces, the places where files lie and processes run, as entities; and the service
//! `workspaces` that makes their manager (`plugin`).
//!
//! The `WorkspaceManager` makes, deletes, restores and purges workspaces, as their `WorkspaceSpec`
//! asks, each with its place in its storage, and hands out their `WorkspaceController`, the one
//! writer of each in this instance: of its name, description, classification and access list.
//!
//! A workspace is used in one of two ways, each asked by its controller before anything else:
//!
//! - *directly*, wherever the caller acts (`WorkspaceController::files`): `GetWorkspace`, and the
//!   caller cleared for its classification;
//! - *in a channel* of the session it is attached to (`WorkspaceController::files_in`): by a
//!   current participant of the channel, if the channel uses the workspace and the workspace and
//!   the channel flow both ways, since what a process prints reaches the channel, and what was seen
//!   there may go into a command.
//!
//! A workspace lies in a scope as an agent does: what lies in a session's scope is used within that
//! session only (`Scope::admits`), and is deleted, restored and purged with it, its place removed
//! before it is purged. Where a workspace's place lies, and how its files and its shell are
//! reached, is its storage's (`storage`).

mod controller;
mod manager;
pub mod plugin;
mod spec;
pub mod storage;

pub use controller::{channel_of, scope_of, WorkspaceController};
pub use manager::WorkspaceManager;
pub use spec::WorkspaceSpec;

use caelumora_api::workspace::{WorkspaceError, WorkspaceResult};
use caelumora_domain::confidentiality::Classification;
use caelumora_security::confidentiality::{ConfidentialityPolicy, ConfidentialityQuestions};
use caelumora_security::SecurityContext;
use storage::WorkspaceStorage;

/// Whether `classification` may be given at all, whether `storage`, configured as `storage_name`,
/// may hold what is so classified, and whether whoever `ctx` acts for is cleared for it, as they
/// would have to be to read a channel so classified. What is so classified flows into the
/// storage's destination, asked as putting it there; the flow is the `ConfidentialityPolicy`'s.
///
/// # Errors
/// `ClassificationRefused`, `StorageNotCleared` or `NotCleared`.
pub(crate) fn require_classification(
    policy: &dyn ConfidentialityPolicy,
    ctx: &SecurityContext,
    storage_name: &str,
    storage: &dyn WorkspaceStorage,
    classification: &Classification,
) -> WorkspaceResult<()> {
    policy.require_classifiable(classification, || WorkspaceError::ClassificationRefused)?;
    policy.require_storable(ctx, classification, storage.destination(), || {
        WorkspaceError::StorageNotCleared(storage_name.to_string())
    })?;
    policy.require_cleared_for(ctx, classification, || WorkspaceError::NotCleared)
}
