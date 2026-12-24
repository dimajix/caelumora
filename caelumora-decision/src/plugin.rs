//! How choosing by a decision model is joined to a program: as a plugin of the microkernel that
//! brings the component kind `decision_policy` and its texts.

use crate::policy;
use crate::{NAMESPACE, PROMPTS};
use caelumora_api::component::LibraryComponents;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_kernel::component::ComponentFactories;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Decision models, as a plugin.
#[derive(Debug, Default)]
pub struct DecisionPlugin;

impl Plugin for DecisionPlugin {
    fn name(&self) -> &'static str {
        "decision"
    }

    /// Registers the service `decision`, which brings the kind and the texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(DecisionPlugin), Reach::SERVICES)
                .offers::<NamespaceTexts>(texts, Reach::SERVICES),
        )
    }
}

impl ComponentFactories for DecisionPlugin {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        policy::register(kinds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::DECISION_POLICY_KIND;
    use caelumora_domain::prompt_catalogue::context;
    use caelumora_kernel::testing::TestKernel;

    /// The kind and the texts the plugin brings reach the kernel, which collects them.
    #[test]
    fn its_kind_and_its_texts_reach_the_kernel() {
        let platform = Box::new(|_: &mut _| vec![Arc::new(DecisionPlugin) as _]);
        let kernel = TestKernel { platform, ..Default::default() }.build();
        let registry = kernel.component_registry();
        assert!(registry.kind(DECISION_POLICY_KIND).is_some(), "the kind is registered");
        let text = context! { name => "Sassy", introduction => "" };
        let candidate = kernel.prompts().render("decision.candidate", text);
        assert_eq!(candidate.expect("a text of the plugin"), "Sassy", "the texts are added");
    }
}
