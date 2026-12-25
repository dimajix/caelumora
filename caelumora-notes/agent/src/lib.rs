//! An agent's notes on the agent side: the components `notes` and `private_notes`, and the plugin
//! that registers them with their texts.
//!
//! The components reach the notes through the `NotesReader` and the `NotesWriter` the platform
//! binds.

pub mod component;
pub mod plugin;

/// The namespace of the texts of the notes in the prompt catalogue.
pub(crate) const NAMESPACE: &str = "notes";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin.
pub(crate) const PROMPTS: &str = include_str!("prompts.yaml");
