//! What the tests of the functions share: their texts, and a function found by its name.

use crate::{NAMESPACE, PROMPTS};
use caelumora_api::function::{Function, FunctionProvider};
use caelumora_domain::prompt_catalogue::{PromptCatalogue, PromptTexts};
use std::sync::Arc;

/// The functions' texts, as the default variant gives them.
pub(crate) fn prompts() -> PromptTexts {
    let mut catalogue = PromptCatalogue::new();
    catalogue.add(NAMESPACE, PROMPTS).expect("the functions' texts can be read");
    PromptTexts::new(Arc::new(catalogue), None)
}

/// The function of `provider` a model calls `name`.
pub(crate) fn function_named(provider: &dyn FunctionProvider, name: &str) -> Arc<dyn Function> {
    let mut functions = provider.functions().into_iter();
    functions.find(|function| function.description().tool_name() == name).unwrap()
}
