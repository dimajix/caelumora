//! What every agent is given, as a library (`AgentBodyLibrary`): the facet of its context, the
//! kinds of the prompt parts any agent may have, and their texts.

use crate::{prompt, NAMESPACE, PROMPTS};
use anyhow::Result;
use caelumora_api::library::{Library, LibraryBuilder};

/// What every agent is given, as a library.
#[derive(Debug, Default)]
pub struct AgentBodyLibrary;

impl Library for AgentBodyLibrary {
    fn name(&self) -> &'static str {
        "agent_body"
    }

    fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
        prompt::register_all(&mut library.components())?;
        library.add_prompts(NAMESPACE, PROMPTS)?;
        Ok(())
    }
}
