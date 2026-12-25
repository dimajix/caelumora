//! Artifacts on the agent side: the `artifacts` component, which publishes through the
//! `ArtifactPublisher` the platform binds, and the plugin that registers it with its texts.

pub mod component;
pub mod plugin;

/// The namespace of the texts of artifacts in the prompt catalogue.
pub(crate) const NAMESPACE: &str = "artifacts";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin.
pub(crate) const PROMPTS: &str = include_str!("prompts.yaml");
