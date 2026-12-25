//! What the tests of the tools share: the texts they are given.

use crate::{NAMESPACE, PROMPTS};
use caelumora_agent_internal::testing::prompts_with;
use caelumora_domain::prompt_catalogue::PromptTexts;

/// The texts of the kernel, of the agents and of these tools, as the kernel and the plugins of the
/// agent side add them, for what a test makes itself.
pub(super) fn prompts() -> PromptTexts {
    prompts_with(NAMESPACE, PROMPTS)
}
