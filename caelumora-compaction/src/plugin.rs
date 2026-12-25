//! How compaction is joined to the kernel (issue 464): its texts, the `compaction` component and
//! the strategies, and the strategy as a facet of which an agent has exactly one.

use crate::component;
use crate::summary_compaction::{self, SUMMARY_COMPACTION_KIND};
use crate::{CompactionStrategy, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Compaction, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct CompactionPlugin;

impl Plugin for CompactionPlugin {
    fn name(&self) -> &'static str {
        NAMESPACE
    }

    /// Registers the service `compaction`, which brings the kind `compaction`, the strategies and
    /// their texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(CompactionPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for CompactionPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        kinds.single::<dyn CompactionStrategy>(Some(SUMMARY_COMPACTION_KIND))?;
        component::register(kinds)?;
        summary_compaction::register(kinds)
    }
}
