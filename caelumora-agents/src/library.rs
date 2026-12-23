//! The agents as a library (issues 370, 516): what makes the kernel more than a chat between
//! users - its kinds of agent, whose actors run a model here (`AgentActor`) or reach an agent that
//! runs elsewhere (`ExternalAgentActor`), and the kinds of their components. An essential library:
//! a program without it runs no agent.

use crate::actor::agent::AgentActor;
use crate::actor::external_agent::ExternalAgentActor;
use crate::{components, external, prompt, tool};
use anyhow::Result;
use caelumora_api::actor::{agent_factory, Actor, Threads};
use caelumora_api::component::LibraryComponents;
use caelumora_api::error::RegisteredTwice;
use caelumora_api::library::{Library, LibraryBuilder};
use caelumora_domain::agent::PersonalityKind;

/// Registers the kinds of an agent's components with `registry` (issue 370): its context
/// (`prompt`), its tools (`tool`), what offers several facets (`components`) and the facet an agent
/// that runs elsewhere is reached through (`external`) - its model is the kind `language_model` of
/// the plugin `caelumora-model`, or one a library brings (issue 520). What `AgentsLibrary`
/// registers, and a test that builds components without a kernel.
///
/// # Errors
/// `RegisteredTwice` if one of them is registered already.
pub fn register_components(registry: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
    components::register_all(registry)?;
    prompt::register_all(registry)?;
    tool::register_all(registry)?;
    external::register_all(registry)
}

/// The agents, as a library.
#[derive(Debug, Default)]
pub struct AgentsLibrary;

impl Library for AgentsLibrary {
    fn name(&self) -> &'static str {
        "agents"
    }

    fn register(&self, library: &mut dyn LibraryBuilder) -> Result<()> {
        register_components(&mut library.components())?;
        library.add_prompts(prompt::NAMESPACE, prompt::PROMPTS)?;
        library.register_agent_kind(
            PersonalityKind::Internal,
            AgentActor::COMPONENT_FACETS,
            AgentActor::component_defaults(),
            Threads::Several,
            agent_factory(|runtime, components| async move {
                Ok(Box::new(AgentActor::new(runtime, components).await?) as Box<dyn Actor>)
            }),
        )?;
        library.register_agent_kind(
            PersonalityKind::External,
            ExternalAgentActor::COMPONENT_FACETS,
            ExternalAgentActor::component_defaults(),
            // It keeps one remote state in its channel (issue 602).
            Threads::One,
            agent_factory(|runtime, components| async move {
                Ok(Box::new(ExternalAgentActor::new(runtime, components).await?) as Box<dyn Actor>)
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::AgentsLibrary;
    use crate::actor::agent::AgentActor;
    use crate::actor::external_agent::ExternalAgentActor;
    use crate::prompt::external_context::EXTERNAL_CONTEXT_KIND;
    use crate::prompt::turn_context::TURN_CONTEXT_KIND;
    use crate::prompt::ContextProvider;
    use crate::testing::{self, test_registry};
    use crate::tool::sleep::SLEEP_KIND;
    use caelumora_api::component::Services;
    use caelumora_domain::agent::PersonalityKind;
    use caelumora_domain::component::testing::make_components;
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::type_map::TypeKey;
    use caelumora_kernel::component::testing::builder_of;
    use caelumora_kernel::component::BuildContext;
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

    /// The library brings both kinds of agent, their components asked for
    /// what their actors ask for.
    #[test]
    fn the_library_brings_both_kinds_of_agent() {
        let kernel =
            TestKernel { libraries: vec![Arc::new(AgentsLibrary)], ..Default::default() }.build();
        let kinds = kernel.agent_kinds();
        assert_eq!(
            names(kinds.facets(PersonalityKind::Internal)),
            names(Some(AgentActor::COMPONENT_FACETS))
        );
        assert_eq!(
            names(kinds.facets(PersonalityKind::External)),
            names(Some(ExternalAgentActor::COMPONENT_FACETS))
        );
    }

    /// The owners' own declarations: a channel takes no tool, an agent no
    /// moderator; each takes what it asks for and what that needs.
    #[tokio::test]
    async fn a_channel_takes_no_tool_and_an_agent_no_moderator() {
        let builder = builder_of(test_registry());
        // The texts its tools are made with.
        let context = BuildContext::new(
            SecurityContext::default(),
            Services::empty().with(testing::catalogue()),
        );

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
    /// which comes first for either kind: the operator writes it.
    #[tokio::test]
    async fn the_configuration_s_context_provider_comes_before_the_kind_s() {
        let context_of = |configured: ComponentConfig, kind| async move {
            let kernel = TestKernel {
                config: AppConfig { component_defaults: configured, ..Default::default() },
                libraries: vec![Arc::new(AgentsLibrary)],
                ..Default::default()
            }
            .build();
            let context = BuildContext::new(SecurityContext::system(), kernel.services().clone());
            let none = make_components(&[]);
            let built = kernel.agent_builder().build_components(kind, &none, &context);
            let components = built.await.expect("registered").expect("built");
            components.one::<dyn ContextProvider>().await.expect("its context").id
        };
        let configured = || make_components(&[("context", TURN_CONTEXT_KIND)]);
        for (kind, own) in [
            (PersonalityKind::Internal, TURN_CONTEXT_KIND),
            (PersonalityKind::External, EXTERNAL_CONTEXT_KIND),
        ] {
            assert_eq!(context_of(ComponentConfig::default(), kind).await, own, "{kind:?}");
            assert_eq!(context_of(configured(), kind).await, "context", "{kind:?}");
        }
    }

    #[test]
    fn the_configuration_may_replace_the_context_provider_but_only_with_one() {
        let manager = |defaults: Value| {
            let defaults: ComponentConfig = serde_json::from_value(defaults).unwrap();
            TestKernel {
                config: AppConfig { component_defaults: defaults, ..Default::default() },
                libraries: vec![Arc::new(AgentsLibrary)],
                ..Default::default()
            }
            .try_build()
        };
        // Every agent's, of either kind.
        assert!(manager(serde_json::json!([{"id": "context", "kind": "turn_context"}])).is_ok());
        let refused = manager(serde_json::json!([{"id": "context", "kind": "sleep"}]))
            .expect_err("provides no context");
        assert!(
            refused.to_string().contains("provides no facet of which there is one"),
            "{refused}"
        );
    }
}
