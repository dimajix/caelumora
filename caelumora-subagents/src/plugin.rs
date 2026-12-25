//! How sub-agents are joined to a program: as a plugin of the microkernel that brings their texts
//! and the session's component `subagents`.
//!
//! The commands of the component start, ask and end sub-agents within the limits of the plugin's
//! section of the configuration (`SubAgentsConfig`). It keeps nothing of its own: a sub-agent is
//! an agent, its thread and its delegation the channel's.

use crate::giver::SubAgentsConfig;
use crate::{command, NAMESPACE, PROMPTS, SUBAGENTS};
use caelumora_api::component::ComponentRegistration;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_kernel::component::ComponentFactories;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Sub-agents, as a plugin, within the limits of its section of the configuration
/// (`plugins.subagents`), which it claims; left out, within the default limits.
#[derive(Debug, Default)]
pub struct SubAgentsPlugin;

impl Plugin for SubAgentsPlugin {
    fn name(&self) -> &'static str {
        SUBAGENTS
    }

    /// Registers the service `subagents`, which brings the kind, within the limits its section
    /// says, and the texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kinds = Kinds { limits: builder.section()? };
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(kinds), Reach::SERVICES)
                .offers::<NamespaceTexts>(texts, Reach::SERVICES),
        )
    }
}

/// The kind `subagents`, within the limits of the plugin's section.
struct Kinds {
    limits: SubAgentsConfig,
}

impl ComponentFactories for Kinds {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        command::register(kinds, self.limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::SUBAGENTS_KIND;
    use caelumora_domain::config::AppConfig;
    use caelumora_kernel::testing::{kernel_of, TestKernel};
    use serde_json::json;

    /// The kind and the texts the plugin brings reach the kernel, which collects them.
    #[test]
    fn its_kind_and_its_texts_reach_the_kernel() {
        let platform = vec![Arc::new(SubAgentsPlugin) as _];
        let kernel = TestKernel { platform, ..Default::default() }.build();
        let registry = kernel.component_registry();
        assert!(registry.kind(SUBAGENTS_KIND).is_some(), "the kind is registered");
        let started = kernel.prompts().render("subagents.tools.subagents.started", json!({}));
        assert!(
            started.expect("a text of the plugin").contains("sub-agent"),
            "the texts are added"
        );
    }

    /// The plugin claims its section of the configuration: a kernel with it is built, one with a
    /// section nobody claims and one whose section holds no limits are refused, naming the
    /// section.
    #[tokio::test]
    async fn its_section_is_claimed_and_read() {
        let configured = |name: &str, section| {
            let mut config = AppConfig::default();
            config.plugins.insert(name.to_string(), section);
            config
        };
        let platform = || vec![Arc::new(SubAgentsPlugin) as _];
        let limits = json!({ "max_open": 2, "max_depth": 3 });
        let claimed = kernel_of(configured(SUBAGENTS, limits.clone()), platform()).await;
        assert!(claimed.is_ok(), "the plugin claims its section: {:?}", claimed.err());
        let unknown = kernel_of(configured("subagentz", limits), platform()).await;
        let message = format!("{:#}", unknown.map(drop).expect_err("a section nobody claims"));
        assert!(message.contains("'plugins.subagentz' that nobody claims"), "{message}");
        let wrong = kernel_of(configured(SUBAGENTS, json!("many")), platform()).await;
        let message = format!("{:#}", wrong.map(drop).expect_err("no limits"));
        assert!(message.contains("section 'plugins.subagents'"), "{message}");
    }
}
