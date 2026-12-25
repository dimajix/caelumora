//! An agent's notes in a channel: what it publishes there and what it keeps there for itself, a
//! service of the platform and a plugin of the agent side.
//!
//! The crate is cut into layers by features, as `caelumora-memory` is. Without features it is the
//! notes, their changes, the document that keeps an agent's in a channel (`note`) and their wire
//! (`wire`). `api` adds what an agent's work reaches them by (`extension`), which the platform
//! serves and the agent side calls. `kernel` adds their one keeper (`manager`), the writer of the
//! notes of an agent in a channel (`controller`), how an agent's work and the frontends reach them
//! (`view`), the command `/channel notes` (`command`) and the plugin of the platform that joins all
//! of it to the program (`plugin`). `server` adds the routes (`routes`). `library` adds the
//! components `notes` and `private_notes` and the plugin of the agent side that registers them
//! (`agent_plugin`).

pub mod note;
pub mod wire;

/// The name of both its plugins.
pub const NOTES: &str = "notes";

/// The channel's announcement that the notes of one of its agents changed, without what changed:
/// whoever shows its board reads it again.
pub const NOTES_CHANGED: &str = "notes_changed";

/// The namespace of the texts of the notes in the prompt catalogue.
#[cfg(feature = "library")]
pub const NAMESPACE: &str = "notes";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin of the agent side.
#[cfg(feature = "library")]
pub const PROMPTS: &str = include_str!("prompts.yaml");

#[cfg(feature = "library")]
pub mod agent_plugin;
#[cfg(feature = "kernel")]
pub mod command;
#[cfg(feature = "library")]
pub mod component;
#[cfg(feature = "kernel")]
mod controller;
#[cfg(feature = "api")]
pub mod extension;
#[cfg(feature = "kernel")]
mod manager;
#[cfg(feature = "kernel")]
pub mod plugin;
#[cfg(feature = "server")]
mod routes;
#[cfg(feature = "kernel")]
pub mod view;
