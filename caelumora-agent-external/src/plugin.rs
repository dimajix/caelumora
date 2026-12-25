//! The kind of agent that runs elsewhere, as a plugin of the agent side (`ExternalAgentPlugin`):
//! its actor (`ExternalAgentActor`), the facet it reaches its agent through and its context.

use crate::actor::external_agent::ExternalAgentActor;
use crate::external;
use crate::prompt::external_context;
use caelumora_api::actor::{agent_factory, Actor, AgentKind, Threads};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::agent::PersonalityKind;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// The kind of agent that runs elsewhere, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct ExternalAgentPlugin;

impl Plugin for ExternalAgentPlugin {
    fn name(&self) -> &'static str {
        "agent_external"
    }

    /// Registers the service `agent_external`, which brings the kind of agent and the kinds of its
    /// components.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kind = AgentKind {
            kind: PersonalityKind::External,
            facets: ExternalAgentActor::COMPONENT_FACETS,
            defaults: ExternalAgentActor::component_defaults(),
            // It keeps one remote state in its channel.
            threads: Threads::One,
            factory: agent_factory(|runtime, components| async move {
                Ok(Box::new(ExternalAgentActor::new(runtime, components).await?) as Box<dyn Actor>)
            }),
        };
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(ExternalAgentPlugin), Reach::AGENT_SIDE)
                .offers(Arc::new(kind), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for ExternalAgentPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        // The facet it reaches its agent through, and its context.
        external::register_all(kinds)?;
        external_context::register(kinds)
    }
}

#[cfg(test)]
mod tests {
    use super::ExternalAgentPlugin;
    use crate::actor::external_agent::ExternalAgentActor;
    use crate::prompt::external_context::EXTERNAL_CONTEXT_KIND;
    use caelumora_agent_body::plugin::AgentBodyPlugin;
    use caelumora_agent_body::prompt::ContextProvider;
    use caelumora_domain::agent::PersonalityKind;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_kernel::kernel::Acting;
    use caelumora_kernel::testing::TestKernel;
    use caelumora_microkernel::Plugin;
    use caelumora_security::SecurityContext;
    use std::sync::Arc;

    /// What every agent is given and this kind of agent.
    fn agent_side() -> Vec<Arc<dyn Plugin>> {
        vec![Arc::new(AgentBodyPlugin), Arc::new(ExternalAgentPlugin)]
    }

    /// The plugin brings its kind of agent alone, its components asked for what its actor asks for.
    #[test]
    fn the_plugin_brings_its_kind_of_agent() {
        let kernel = TestKernel { agent_side: agent_side(), ..Default::default() }.build();
        let kinds = kernel.agent_kinds();
        let names = |facets: &[TypeKey]| facets.iter().map(TypeKey::name).collect::<Vec<_>>();
        assert_eq!(
            kinds.facets(PersonalityKind::External).map(names),
            Some(names(ExternalAgentActor::COMPONENT_FACETS)),
            "what its actor asks for"
        );
        assert_eq!(kinds.facets(PersonalityKind::Internal), None, "not the other kind");
    }

    /// An agent's `ContextProvider` is its kind's default unless the configuration names one,
    /// which comes first: the operator writes it.
    #[tokio::test]
    async fn the_configuration_s_context_provider_comes_before_the_kind_s() {
        let context_of = |configured: ComponentConfig| async move {
            let kernel = TestKernel {
                config: AppConfig { component_defaults: configured, ..Default::default() },
                agent_side: agent_side(),
                ..Default::default()
            }
            .build();
            let context =
                Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
            let none = make_components(&[]);
            let built =
                kernel.agent_builder().build_components(PersonalityKind::External, &none, &context);
            let components = built.await.expect("registered").expect("built");
            components.one::<dyn ContextProvider>().await.expect("its context").id
        };
        assert_eq!(
            context_of(ComponentConfig::default()).await,
            EXTERNAL_CONTEXT_KIND,
            "the kind's own"
        );
        let configured = make_components(&[("context", EXTERNAL_CONTEXT_KIND)]);
        assert_eq!(context_of(configured).await, "context", "the configuration's");
    }
}
