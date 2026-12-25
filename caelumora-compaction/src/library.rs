//! How compaction is joined to the kernel (issue 464): its texts, the `compaction` component and
//! the strategies, and the strategy as a facet of which an agent has exactly one.

use crate::component;
use crate::summary_compaction::{self, SUMMARY_COMPACTION_KIND};
use crate::{CompactionStrategy, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Compaction, as a library.
#[derive(Debug, Default)]
pub struct CompactionLibrary;

impl Plugin for CompactionLibrary {
    fn name(&self) -> &'static str {
        NAMESPACE
    }

    /// Registers the service `compaction`, which brings the kind `compaction`, the strategies and
    /// their texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(CompactionLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for CompactionLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        kinds.single::<dyn CompactionStrategy>(Some(SUMMARY_COMPACTION_KIND))?;
        component::register(kinds)?;
        summary_compaction::register(kinds)
    }
}
