//! Artifacts: results an agent published, kept as fixed versions beyond the workspace they were
//! copied from, a service of the platform and a plugin of the agent side.
//!
//! The crate is cut into layers by features. Without features it is the entity (`artifact`) and the
//! wire types (`wire`), which a client reads. `api` adds what an agent's work publishes through and
//! what that fails with (`extension`), which the platform serves and the agent side calls. `kernel`
//! adds the one owner of artifacts and their content (`manager`), kept in the storages of content
//! of the service `content`, the writer of each (`controller`), how a viewer and an agent's work
//! reach them (`view`), and the plugin of the platform that joins all of it to the program
//! (`plugin`). `library` adds the `artifacts` component and the plugin of the agent side that
//! registers it (`agent_plugin`). `server` adds the routes.

pub mod artifact;
pub mod wire;

/// The name of both its plugins, and the section of the configuration.
pub const ARTIFACTS: &str = "artifacts";

/// The namespace of the texts of artifacts in the prompt catalogue.
#[cfg(feature = "library")]
pub const NAMESPACE: &str = "artifacts";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin of the agent side.
#[cfg(feature = "library")]
pub const PROMPTS: &str = include_str!("prompts.yaml");

#[cfg(feature = "library")]
pub mod agent_plugin;
#[cfg(feature = "library")]
pub mod component;
#[cfg(feature = "kernel")]
pub mod controller;
#[cfg(feature = "api")]
pub mod extension;
#[cfg(feature = "kernel")]
pub mod manager;
#[cfg(feature = "kernel")]
pub mod plugin;
#[cfg(feature = "kernel")]
pub mod view;

#[cfg(feature = "server")]
pub mod routes;
