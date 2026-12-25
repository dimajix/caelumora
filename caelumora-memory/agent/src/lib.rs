//! An agent's memory on the agent side: the `agent_memory` component, and the plugin that registers
//! it with its texts.
//!
//! The component reaches the memory through the `MemoryReader` and the `MemoryWriter` the platform
//! binds.

pub mod component;
pub mod plugin;

/// The namespace of the texts of the memory in the prompt catalogue.
pub(crate) const NAMESPACE: &str = "memory";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin.
pub(crate) const PROMPTS: &str = include_str!("prompts.yaml");
