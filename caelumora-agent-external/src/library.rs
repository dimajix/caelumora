//! The kind of agent that runs elsewhere, as a library (`ExternalAgentLibrary`): its actor
//! (`ExternalAgentActor`), the facet it reaches its agent through and its context.

use crate::actor::external_agent::ExternalAgentActor;
use crate::external;
use crate::prompt::external_context;
use anyhow::Result;
use caelumora_api::actor::{agent_factory, Actor, Threads};
use caelumora_api::library::{Library, LibraryBuilder};
use caelumora_domain::agent::PersonalityKind;

/// The kind of agent that runs elsewhere, as a library.
#[derive(Debug, Default)]
pub struct ExternalAgentLibrary;

impl Library for ExternalAgentLibrary {
    fn name(&self) -> &'static str {
        "agent_external"
    }

    fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
        // The facet it reaches its agent through, and its context.
        external::register_all(&mut library.components())?;
        external_context::register(&mut library.components())?;
        library.register_agent_kind(
            PersonalityKind::External,
            ExternalAgentActor::COMPONENT_FACETS,
            ExternalAgentActor::component_defaults(),
            // It keeps one remote state in its channel.
            Threads::One,
            agent_factory(|runtime, components| async move {
                Ok(Box::new(ExternalAgentActor::new(runtime, components).await?) as Box<dyn Actor>)
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::ExternalAgentLibrary;
    use crate::actor::external_agent::ExternalAgentActor;
    use crate::prompt::external_context::EXTERNAL_CONTEXT_KIND;
    use caelumora_agent_body::library::AgentBodyLibrary;
    use caelumora_agent_body::prompt::ContextProvider;
    use caelumora_api::library::Library;
    use caelumora_domain::agent::PersonalityKind;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_kernel::kernel::Acting;
    use caelumora_kernel::testing::TestKernel;
    use caelumora_security::SecurityContext;
    use std::sync::Arc;

    /// What every agent is given and this kind of agent.
    fn libraries() -> Vec<Arc<dyn Library>> {
        vec![Arc::new(AgentBodyLibrary), Arc::new(ExternalAgentLibrary)]
    }

    /// The library brings its kind of agent alone, its components asked for what its actor asks
    /// for.
    #[test]
    fn the_library_brings_its_kind_of_agent() {
        let kernel = TestKernel { libraries: libraries(), ..Default::default() }.build();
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
                libraries: libraries(),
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
