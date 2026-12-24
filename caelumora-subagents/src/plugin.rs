//! How sub-agents are joined to a program: as a plugin of the microkernel that brings their texts
//! and the session's component `subagents`.
//!
//! The commands of the component start, ask and end sub-agents within the limits of the plugin's
//! section of the configuration (`SubAgentsConfig`). It keeps nothing of its own: a sub-agent is
//! an agent, its thread and its delegation the channel's.

use crate::giver::SubAgentsConfig;
use crate::{command, NAMESPACE, PROMPTS, SUBAGENTS};
use caelumora_api::component::LibraryComponents;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::config::sections::{SectionError, Sections};
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_kernel::component::ComponentFactories;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Sub-agents, as a plugin, within the limits of its section of the configuration.
#[derive(Debug, Clone, Copy)]
pub struct SubAgentsPlugin {
    limits: SubAgentsConfig,
}

impl SubAgentsPlugin {
    /// The plugin within the limits of its section of `sections` (`plugins.subagents`), which it
    /// claims; left out, within the default limits.
    ///
    /// # Errors
    /// As `Sections::claim`: if the section was claimed before, or holds no limits.
    pub fn configured(sections: &mut Sections) -> Result<Self, SectionError> {
        let limits = sections.claim(SUBAGENTS, SUBAGENTS)?;
        Ok(Self { limits })
    }
}

impl Plugin for SubAgentsPlugin {
    fn name(&self) -> &'static str {
        SUBAGENTS
    }

    /// Registers the service `subagents`, which brings the kind and the texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(*self), Reach::SERVICES)
                .offers::<NamespaceTexts>(texts, Reach::SERVICES),
        )
    }
}

impl ComponentFactories for SubAgentsPlugin {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        command::register(kinds, self.limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::SUBAGENTS_KIND;
    use caelumora_domain::config::AppConfig;
    use caelumora_kernel::kernel::KernelBuilder;
    use caelumora_kernel::plugin;
    use caelumora_kernel::testing::{kernel_of, TestKernel};
    use serde_json::{json, Value};

    /// The kind and the texts the plugin brings reach the kernel, which collects them.
    #[test]
    fn its_kind_and_its_texts_reach_the_kernel() {
        let platform = Box::new(|sections: &mut Sections| {
            let plugin =
                SubAgentsPlugin::configured(sections).expect("no section is a default one");
            vec![Arc::new(plugin) as _]
        });
        let kernel = TestKernel { platform, ..Default::default() }.build();
        let registry = kernel.component_registry();
        assert!(registry.kind(SUBAGENTS_KIND).is_some(), "the kind is registered");
        let started = kernel.prompts().render("subagents.tools.subagents.started", json!({}));
        assert!(
            started.expect("a text of the plugin").contains("sub-agent"),
            "the texts are added"
        );
    }

    /// The plugin claims its section of the configuration and reads its limits from it.
    #[test]
    fn its_section_is_claimed_and_read() {
        let mut config = AppConfig::default();
        let limits = json!({ "max_open": 2, "max_depth": 3 });
        config.plugins.insert(SUBAGENTS.to_string(), limits);
        let mut sections = Sections::of_plugins(&config);
        let plugin = SubAgentsPlugin::configured(&mut sections).expect("the section holds limits");
        assert_eq!((plugin.limits.max_open, plugin.limits.max_depth), (2, 3), "the limits read");
        sections.require_all_claimed().expect("the plugin claimed its section");
        let again = SubAgentsPlugin::configured(&mut sections).map(drop);
        assert!(again.is_err(), "a section is claimed once");
    }

    /// A plugin of the kernel that claims the section `subagents` as its own.
    struct ClaimingSubAgents;

    impl plugin::Plugin for ClaimingSubAgents {
        fn name(&self) -> &'static str {
            "claiming"
        }

        fn register(&self, kernel: &mut KernelBuilder) -> anyhow::Result<()> {
            kernel.config::<Value>(SUBAGENTS).map(drop)
        }
    }

    /// The sections of the plugins are checked once, over the plugins of the microkernel and those
    /// of the kernel: the plugin's section is claimed, one nobody claims is refused, and one the
    /// plugin claimed cannot be claimed again by a plugin of the kernel.
    #[tokio::test]
    async fn the_sections_are_checked_over_the_plugins_of_both() {
        let configured = |name: &str| {
            let mut config = AppConfig::default();
            config.plugins.insert(name.to_string(), json!({ "max_open": 2 }));
            config
        };
        let platform = |sections: &mut Sections| {
            let plugin = SubAgentsPlugin::configured(sections).expect("the section holds limits");
            vec![Arc::new(plugin) as _]
        };
        let claimed = kernel_of(configured(SUBAGENTS), Vec::new(), platform).await;
        assert!(claimed.is_ok(), "the plugin claims its section: {:?}", claimed.err());
        let unknown = kernel_of(configured("subagentz"), Vec::new(), platform).await;
        let message = format!("{:#}", unknown.map(drop).expect_err("a section nobody claims"));
        assert!(message.contains("'plugins.subagentz' that no plugin claims"), "{message}");
        let claiming: Vec<Arc<dyn plugin::Plugin>> = vec![Arc::new(ClaimingSubAgents)];
        let twice = kernel_of(configured(SUBAGENTS), claiming, platform).await;
        let message = format!("{:#}", twice.map(drop).expect_err("a section claimed twice"));
        assert!(message.contains("'plugins.subagents'"), "{message}");
        assert!(message.contains("claiming"), "the second claimant is named: {message}");
    }
}
