//! Operations that need no host (issue 645): the component kinds (`calculator`, `echo`) whose
//! functions an agent's model calls as tools and a person gives as commands, the texts they are
//! described by (`texts_of`), and the plugin of the agent side that joins them to the kernel
//! (`plugin`). A crate of its own, so that what needs neither an agent nor the kernel depends on
//! neither.

pub mod calculator;
pub mod echo;
pub mod plugin;
#[cfg(test)]
mod testing;

use caelumora_api::component::{ComponentContext, ComponentResult};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptTexts};
use std::sync::Arc;

/// The namespace of the texts of the functions in the prompt catalogue (issue 57).
pub(crate) const NAMESPACE: &str = "functions";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin of the agent side.
pub(crate) const PROMPTS: &str = include_str!("prompts.yaml");

/// The texts a function is described with as its component is built: the catalogue's default
/// variant, not a model's - a person gives the function as a command as well, where no model is.
///
/// # Errors
/// `ComponentError::NoService` if the kind does not declare it uses the catalogue.
fn texts_of(context: &ComponentContext) -> ComponentResult<PromptTexts> {
    Ok(PromptTexts::new(Arc::clone(context.service::<PromptCatalogue>()?), None))
}
