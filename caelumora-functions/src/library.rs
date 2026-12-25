//! How the functions are joined to the kernel (issue 645): their texts and the component kinds
//! `calculator` and `echo`.

use crate::{calculator, echo, NAMESPACE, PROMPTS};
use caelumora_api::component::{ComponentFactories, LibraryComponents};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The functions, as a library.
#[derive(Debug, Default)]
pub struct FunctionsLibrary;

impl Plugin for FunctionsLibrary {
    fn name(&self) -> &'static str {
        "functions"
    }

    /// Registers the service `functions`, which brings the kinds `calculator` and `echo` and their
    /// texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(FunctionsLibrary), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for FunctionsLibrary {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        calculator::register(kinds)?;
        echo::register(kinds)
    }
}
