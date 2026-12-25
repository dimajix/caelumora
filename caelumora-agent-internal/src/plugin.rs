//! The kind of agent whose model runs here, as a plugin of the agent side (`InternalAgentPlugin`):
//! its actor, the kinds of its components and its texts.

use crate::actor::agent::AgentActor;
use crate::prompt::{request_reason, tool_sets, turn_context};
use crate::{components, tool, NAMESPACE, PROMPTS};
use caelumora_api::actor::{agent_factory, Actor, AgentKind, Threads};
use caelumora_api::component::{ComponentFactories, ComponentRegistration};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::agent::PersonalityKind;
use caelumora_domain::prompt_catalogue::NamespaceTexts;
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// Registers with `kinds` the kinds of components of an agent whose model runs here: its context
/// (`turn_context`) and the prompt parts only it is given, its tools (`tool`) and what offers
/// several facets (`components`); its model is the kind `language_model` of the plugin
/// `caelumora-model`, or one a plugin of the agent side brings.
///
/// # Errors
/// `RegisteredTwice` if one of them is registered already.
pub fn register_components(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    components::register_all(kinds)?;
    tool::register_all(kinds)?;
    request_reason::register(kinds)?;
    tool_sets::register(kinds)?;
    turn_context::register(kinds)
}

/// The kind of agent whose model runs here, as a plugin of the agent side.
#[derive(Debug, Default)]
pub struct InternalAgentPlugin;

impl Plugin for InternalAgentPlugin {
    fn name(&self) -> &'static str {
        "agent_internal"
    }

    /// Registers the service `agent_internal`, which brings the kind of agent, the kinds of its
    /// components and its texts.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let kind = AgentKind {
            kind: PersonalityKind::Internal,
            facets: AgentActor::COMPONENT_FACETS,
            defaults: AgentActor::component_defaults(),
            threads: Threads::Several,
            factory: agent_factory(|runtime, components| async move {
                Ok(Box::new(AgentActor::new(runtime, components).await?) as Box<dyn Actor>)
            }),
        };
        let texts = Arc::new(NamespaceTexts::new(NAMESPACE, PROMPTS));
        builder.service(
            ServiceDecl::given(self.name())
                .offers::<dyn ComponentFactories>(Arc::new(InternalAgentPlugin), Reach::AGENT_SIDE)
                .offers::<NamespaceTexts>(texts, Reach::AGENT_SIDE)
                .offers(Arc::new(kind), Reach::AGENT_SIDE),
        )
    }
}

impl ComponentFactories for InternalAgentPlugin {
    fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
        register_components(kinds)
    }
}

#[cfg(test)]
mod tests {
    use crate::actor::agent::AgentActor;
    use crate::prompt::turn_context::TURN_CONTEXT_KIND;
    use crate::testing::{self, test_registry, InternalAgents};
    use crate::tool::sleep::SLEEP_KIND;
    use caelumora_agent_body::prompt::ContextProvider;
    use caelumora_api::component::Services;
    use caelumora_domain::agent::PersonalityKind;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_kernel::component::testing::builder_of;
    use caelumora_kernel::kernel::Acting;
    use caelumora_kernel::session::channel::ChannelLoop;
    use caelumora_kernel::session::moderator::policy_moderator::POLICY_MODERATOR_KIND;
    use caelumora_kernel::session::moderator::round_robin_policy::ROUND_ROBIN_POLICY_KIND;
    use caelumora_kernel::testing::TestKernel;
    use caelumora_security::SecurityContext;
    use serde_json::Value;
    use std::sync::Arc;

    /// The names of `facets`, to compare them by.
    fn names(facets: Option<&[TypeKey]>) -> Option<Vec<String>> {
        facets.map(|facets| facets.iter().map(TypeKey::name).collect())
    }

    /// The plugin brings its kind of agent alone, its components asked for what its actor asks for.
    #[test]
    fn the_plugin_brings_its_kind_of_agent() {
        let kernel =
            TestKernel { agent_side: vec![Arc::new(InternalAgents)], ..Default::default() }.build();
        let kinds = kernel.agent_kinds();
        assert_eq!(
            names(kinds.facets(PersonalityKind::Internal)),
            names(Some(AgentActor::COMPONENT_FACETS)),
            "what its actor asks for"
        );
        assert_eq!(kinds.facets(PersonalityKind::External), None, "not the other kind");
    }

    /// The owners' own declarations: a channel takes no tool, an agent no
    /// moderator; each takes what it asks for and what that needs.
    #[tokio::test]
    async fn a_channel_takes_no_tool_and_an_agent_no_moderator() {
        let builder = builder_of(test_registry());
        // The texts its tools are made with.
        let context = Acting::given(SecurityContext::default())
            .build_context(Services::empty().with(testing::catalogue()));

        let channel = make_components(&[
            ("moderator", POLICY_MODERATOR_KIND),
            ("policy", ROUND_ROBIN_POLICY_KIND),
        ]);
        builder
            .build(&channel, ChannelLoop::COMPONENT_FACETS, &context)
            .await
            .expect("its moderator and what it needs");
        let with_tool =
            make_components(&[("policy", ROUND_ROBIN_POLICY_KIND), ("sleep", SLEEP_KIND)]);
        let error = builder
            .build(&with_tool, ChannelLoop::COMPONENT_FACETS, &context)
            .await
            .expect_err("a channel calls no tool");
        assert!(
            error.to_string().contains("'sleep'") && error.to_string().contains("ToolProvider"),
            "{error}"
        );

        builder
            .build(
                &make_components(&[("sleep", SLEEP_KIND)]),
                AgentActor::COMPONENT_FACETS,
                &context,
            )
            .await
            .expect("an agent's tool");
        let with_moderator =
            make_components(&[("sleep", SLEEP_KIND), ("moderator", POLICY_MODERATOR_KIND)]);
        let error = builder
            .build(&with_moderator, AgentActor::COMPONENT_FACETS, &context)
            .await
            .expect_err("an agent moderates nothing");
        assert!(
            error.to_string().contains("'moderator'") && error.to_string().contains("Moderator"),
            "{error}"
        );
    }

    /// An agent's `ContextProvider` is its kind's default unless the configuration names one,
    /// which comes first: the operator writes it.
    #[tokio::test]
    async fn the_configuration_s_context_provider_comes_before_the_kind_s() {
        let context_of = |configured: ComponentConfig| async move {
            let kernel = TestKernel {
                config: AppConfig { component_defaults: configured, ..Default::default() },
                agent_side: vec![Arc::new(InternalAgents)],
                ..Default::default()
            }
            .build();
            let context =
                Acting::given(SecurityContext::system()).build_context(kernel.services().clone());
            let none = make_components(&[]);
            let built =
                kernel.agent_builder().build_components(PersonalityKind::Internal, &none, &context);
            let components = built.await.expect("registered").expect("built");
            components.one::<dyn ContextProvider>().await.expect("its context").id
        };
        assert_eq!(
            context_of(ComponentConfig::default()).await,
            TURN_CONTEXT_KIND,
            "the kind's own"
        );
        let configured = make_components(&[("context", TURN_CONTEXT_KIND)]);
        assert_eq!(context_of(configured).await, "context", "the configuration's");
    }

    #[test]
    fn the_configuration_may_replace_the_context_provider_but_only_with_one() {
        let manager = |defaults: Value| {
            let defaults: ComponentConfig = serde_json::from_value(defaults).unwrap();
            TestKernel {
                config: AppConfig { component_defaults: defaults, ..Default::default() },
                agent_side: vec![Arc::new(InternalAgents)],
                ..Default::default()
            }
            .try_build()
        };
        assert!(manager(serde_json::json!([{"id": "context", "kind": "turn_context"}])).is_ok());
        let refused = manager(serde_json::json!([{"id": "context", "kind": "sleep"}]))
            .expect_err("provides no context");
        assert!(
            refused.to_string().contains("provides no facet of which there is one"),
            "{refused}"
        );
    }
}
