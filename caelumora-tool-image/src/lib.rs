//! The tool that generates images (issues 512, 525): the component kind `image_generation`
//! (`component`), whose tool generates an image with one of the image models its agent is given,
//! and the plugin of the agent side that joins it to the kernel (`plugin`). The image models are
//! the platform's, of the plugin `caelumora-model`: the tool names no backend of them.

mod component;
pub mod plugin;
#[cfg(test)]
mod testing;

/// The namespace of the texts of the tool in the prompt catalogue (issue 57).
pub(crate) const NAMESPACE: &str = "tool_image";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin of the agent side.
pub(crate) const PROMPTS: &str = include_str!("prompts.yaml");
