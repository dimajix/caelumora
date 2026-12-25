//! An agent's memory: what an agent remembers across its channels and sessions, a service of the
//! platform and a plugin of the agent side.
//!
//! The crate is cut into layers by features, as `caelumora-skills` is. Without features it is the
//! memory, its changes and the document that keeps an agent's (`memory`). `api` adds what an
//! agent's work reaches it by (`extension`), which the platform serves and the agent side calls.
//! `kernel` adds its one keeper (`manager`), the writer of each memory (`controller`), how an
//! agent's work reaches it and what may be recalled where (`view`), and the plugin of the platform
//! that joins all of it to the program (`plugin`); an entry is reclassified by the kernel's verb
//! (`RECLASSIFY`). `library` adds the `agent_memory` component and the plugin of the agent side
//! that registers it (`agent_plugin`).

pub mod memory;

/// The name of both its plugins.
pub const MEMORY: &str = "memory";

/// The namespace of the texts of the memory in the prompt catalogue.
#[cfg(feature = "library")]
pub const NAMESPACE: &str = "memory";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin of the agent side.
#[cfg(feature = "library")]
pub const PROMPTS: &str = include_str!("prompts.yaml");

#[cfg(feature = "library")]
pub mod agent_plugin;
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
#[cfg(feature = "kernel")]
mod view;
