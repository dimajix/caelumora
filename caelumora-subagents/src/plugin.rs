//! How sub-agents are joined to the kernel (issues 558, 690): their texts, and the session's
//! component `subagents`, whose commands start, ask and end them within the limits of the plugin's
//! section of the configuration (`SubAgentsConfig`, issue 597). It keeps nothing of its own: a
//! sub-agent is an agent, its thread and its delegation the channel's.

use crate::giver::SubAgentsConfig;
use crate::{command, NAMESPACE, PROMPTS, SUBAGENTS};
use anyhow::Result;
use caelumora_kernel::kernel::KernelBuilder;
use caelumora_kernel::plugin::Plugin;

/// Sub-agents, as a plugin.
#[derive(Debug, Default)]
pub struct SubAgentsPlugin;

impl Plugin for SubAgentsPlugin {
    fn name(&self) -> &'static str {
        SUBAGENTS
    }

    fn register(&self, kernel: &mut KernelBuilder) -> Result<()> {
        let limits: SubAgentsConfig = kernel.config(SUBAGENTS)?;
        kernel.prompts().add(NAMESPACE, PROMPTS)?;
        command::register(kernel.components(), limits)?;
        Ok(())
    }
}
