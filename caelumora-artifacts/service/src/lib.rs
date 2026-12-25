//! Artifacts: results an agent published, kept as fixed versions beyond the workspace they were
//! copied from, as the service of the platform that keeps them.
//!
//! The one owner of artifacts and their content (`manager`), kept in the storages of content of
//! the service `content`, the writer of each (`controller`), how a viewer and an agent's work reach
//! them (`view`), and the plugin of the platform that joins all of it to the program (`plugin`).
//! What every trust names of artifacts is `caelumora-artifacts-domain`'s.

pub mod controller;
pub mod manager;
pub mod plugin;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod view;
