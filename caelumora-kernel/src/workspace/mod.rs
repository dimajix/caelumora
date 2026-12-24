//! How the kernel's sessions use workspaces: an agent's work reaches its channel's workspace
//! through the kernel's extension (`UsableWorkspace`), and the processes nobody may run any longer
//! are ended (`ProcessReaper`).
//!
//! The extension is a reader and a writer (`extension`); the reaper ends the processes run in
//! workspaces (`reaper`). The workspaces themselves, their manager, controllers and storages, are
//! those of `caelumora_workspaces`.

mod extension;
pub(crate) mod reaper;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub(crate) use extension::{UsableWorkspace, WorkspaceUse};
