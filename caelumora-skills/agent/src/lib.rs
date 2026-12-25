//! Skills on the agent side: the `skills` component, which reaches skills through the `SkillReader`
//! and the `SkillWriter` the platform binds, and the plugin that registers it with its texts.

pub mod component;
pub mod plugin;

/// The namespace of the texts of skills in the prompt catalogue.
pub(crate) const NAMESPACE: &str = "skills";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin.
pub(crate) const PROMPTS: &str = include_str!("prompts.yaml");
