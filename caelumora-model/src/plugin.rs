//! How the models are joined to a program: as the service `model` of the microkernel, which builds
//! the clients of the models its section names and brings the kinds of components that offer them.
//!
//! The section `plugins.model` names the models by their kind and their names, each a backend the
//! plugins of the platform bring. The kinds are `language_model` with the language model's facets,
//! `image_model` with an image model's and `decision_model` with a decision model's; the
//! `ModelManager` is offered to them.

use crate::manager::ModelManager;
use crate::{
    decision_model, image_model, language_model, DecisionModelBackend, ImageModelBackend,
    LanguageModelBackend,
};
use caelumora_api::component::LibraryComponents;
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::config::sections::{SectionError, Sections};
use caelumora_domain::config::{AppConfig, BackendConfig};
use caelumora_factory::component::Services;
use caelumora_factory::type_map::TypeMap;
use caelumora_factory::{BackendFactories, Backends, NamedBackends, Origin};
use caelumora_kernel::component::ComponentFactories;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Trust, Wiring, WiringError,
};
use caelumora_secrets::SecretManager;
use caelumora_security::Policies;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The name of the plugin, of its service and of its section of the configuration: the models by
/// their kind - `LANGUAGE`, `IMAGE`, `DECISION` - and their names, each a backend.
pub const MODEL: &str = "model";

/// The key of the language models in the section.
pub const LANGUAGE: &str = "language";

/// The key of the image models in the section (issue 525).
pub const IMAGE: &str = "image";

/// The key of the decision models in the section (issue 551).
pub const DECISION: &str = "decision";

/// The section `plugins.model`: the models the platform offers, by their kind and their names.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ModelConfig {
    /// The language models; left out, none.
    language: BTreeMap<String, BackendConfig>,
    /// The image models; left out, none.
    image: BTreeMap<String, BackendConfig>,
    /// The decision models; left out, none.
    decision: BTreeMap<String, BackendConfig>,
}

/// The service `model`: the models its section of the configuration names, by their kind and
/// names, over the backends the plugins bring, and the kinds of components that offer them.
///
/// | Service | Uses | Provides |
/// |---|---|---|
/// | `model` | `Policies`, `SecretManager` | `dyn ComponentFactories`, `Services` |
///
/// It provides its kinds and, as `Services`, their `ModelManager`, which the kernel offers every
/// kind that is not a library's, the views and the routes.
///
/// A backend of a model may ask for the policies and the secrets.
#[derive(Debug)]
pub struct ModelPlugin {
    config: ModelConfig,
}

impl ModelPlugin {
    /// The plugin with the models of its section of `sections` (`plugins.model`), which it claims;
    /// left out, with none.
    ///
    /// # Errors
    /// As `Sections::claim`: if the section was claimed before, or does not hold the models by
    /// their kind.
    pub fn configured(sections: &mut Sections) -> Result<Self, SectionError> {
        let config = sections.claim(MODEL, MODEL)?;
        Ok(Self { config })
    }
}

impl Plugin for ModelPlugin {
    fn name(&self) -> &'static str {
        MODEL
    }

    /// Registers the service `model`, which collects the backends of the models the plugins of the
    /// platform bring, and offers the kernel its kinds and its manager.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let config = self.config.clone();
        builder.service(
            ServiceDecl::new(MODEL, move |wiring| {
                let models = Arc::new(manager(wiring, &config)?);
                let offered = Services::empty().with(models);
                Ok(Provided::new().with(Arc::new(offered)))
            })
            .uses::<Policies>()
            .uses::<SecretManager>()
            .collects::<dyn BackendFactories<dyn LanguageModelBackend>>(&[Trust::Platform])
            .collects::<dyn BackendFactories<dyn ImageModelBackend>>(&[Trust::Platform])
            .collects::<dyn BackendFactories<dyn DecisionModelBackend>>(&[Trust::Platform])
            .provides::<Services>(Reach::SERVICES)
            .offers::<dyn ComponentFactories>(Arc::new(ModelKinds), Reach::SERVICES),
        )
    }
}

/// The manager of the models `config` names, over the backends the plugins of `wiring` bring,
/// each backend given the policies and the secrets the wiring hands.
///
/// # Errors
/// As `Wiring::get` and `Wiring::collected`; if a type of backend is brought twice, or a model
/// cannot be made.
fn manager(wiring: &Wiring<'_>, config: &ModelConfig) -> Result<ModelManager, WiringError> {
    let policies = wiring.get::<Policies>()?;
    let services = TypeMap::empty()
        .with(Arc::clone(policies.access_policy()))
        .with(Arc::clone(policies.confidentiality()))
        .with(wiring.get::<SecretManager>()?);
    Ok(ModelManager::new(
        named::<dyn LanguageModelBackend>(wiring, "language model", &config.language, &services)?,
        named::<dyn ImageModelBackend>(wiring, "image model", &config.image, &services)?,
        named::<dyn DecisionModelBackend>(wiring, "decision model", &config.decision, &services)?,
        Arc::clone(policies.confidentiality()),
    ))
}

/// The models of `configs`, named `what` in messages, made of the backends of `T` the plugins of
/// `wiring` bring, each given `services`.
///
/// # Errors
/// As `Wiring::collected`; if a type of backend is brought twice, or a model cannot be made.
fn named<T: ?Sized + 'static>(
    wiring: &Wiring<'_>,
    what: &str,
    configs: &BTreeMap<String, BackendConfig>,
    services: &TypeMap,
) -> Result<NamedBackends<T>, WiringError> {
    let plugins = wiring.collected::<dyn BackendFactories<T>>()?;
    let plugins = plugins.into_iter().map(|each| (Origin::Plugin(each.plugin), each.value));
    let plugins: Vec<_> = plugins.collect();
    let mut backends = Backends::new();
    backends.collect(&plugins).map_err(|e| wiring.failed(e))?;
    backends.make_named(what, configs, services).map_err(|e| wiring.failed(e))
}

/// The kinds of the models: `language_model`, `image_model` and `decision_model`.
struct ModelKinds;

impl ComponentFactories for ModelKinds {
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice> {
        language_model::register_all(kinds)?;
        image_model::register_all(kinds)?;
        decision_model::register_all(kinds)
    }
}

/// `config`, with `model` as the language model of the name `name` where its section names none -
/// the section or its `LANGUAGE` left out, empty or null -, for a program that offers a model of
/// its own (issues 329, 520). A section that is anything else is left as it is, for `ModelPlugin`
/// to read or refuse.
pub fn with_default_language_model(
    mut config: AppConfig,
    name: &str,
    model: BackendConfig,
) -> AppConfig {
    let section = config.plugins.entry(MODEL.to_string()).or_insert(Value::Null);
    if section.is_null() {
        *section = Value::Object(Map::new());
    }
    let Value::Object(kinds) = section else { return config };
    let language = kinds.entry(LANGUAGE).or_insert(Value::Null);
    let configures_none = match language {
        Value::Null => true,
        Value::Object(models) => models.is_empty(),
        _ => false,
    };
    if configures_none {
        let models = BTreeMap::from([(name.to_string(), model)]);
        // Never fails: names to configurations of backends.
        *language = serde_json::to_value(models).unwrap_or(Value::Null);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{configuring, kernel_of, ANSWERING};
    use caelumora_commons::error::describe_chain;
    use serde_json::json;

    /// Issue 520: a program's model is configured where the section names no language model, and
    /// only there.
    #[test]
    fn a_default_language_model_fills_a_section_that_names_none() {
        let local = || BackendConfig::new("local", Value::Null);
        let filled = with_default_language_model(AppConfig::default(), "local", local());
        assert_eq!(filled.plugins[MODEL], json!({ "language": { "local": { "type": "local" } } }));
        let other = BackendConfig::new("other", Value::Null);
        let kept = with_default_language_model(filled.clone(), "other", other);
        assert_eq!(kept.plugins, filled.plugins, "one configured is kept");
        for none in [json!(null), json!({}), json!({ "language": null }), json!({ "language": {} })]
        {
            let config = with_default_language_model(configuring(none.clone()), "local", local());
            assert_eq!(config.plugins, filled.plugins, "{none}");
        }
        for wrong in [json!("gemma"), json!({ "language": "gemma" })] {
            let left = with_default_language_model(configuring(wrong.clone()), "local", local());
            assert_eq!(left.plugins, configuring(wrong).plugins, "for the plugin to refuse");
        }
    }

    /// The section holds the models by their kind: one that names a model where a kind belongs
    /// keeps the plugin from being made.
    #[test]
    fn a_section_holds_the_models_by_their_kind() {
        let section = json!({ "gemma": { "type": ANSWERING, "answer": "ok" } });
        let mut sections = Sections::of_plugins(&configuring(section));
        let refused = describe_chain(&ModelPlugin::configured(&mut sections).unwrap_err());
        assert!(refused.contains("unknown field `gemma`"), "{refused}");
    }

    /// A model of a type no plugin of the platform brings fails the service `model`, naming it.
    #[test]
    fn a_model_of_a_type_nobody_brings_fails_the_service() {
        let section = json!({ LANGUAGE: { "gemma": { "type": "unknown" } } });
        let refused = kernel_of(configuring(section)).map(drop).expect_err("no such type");
        let message = format!("{refused:#}");
        assert!(message.contains("the service model failed"), "{message}");
    }

    /// The plugin offers the kernel its manager and its kinds: the kernel offers the manager and
    /// knows the kinds.
    #[test]
    fn its_manager_and_its_kinds_reach_the_kernel() {
        let kernel = kernel_of(configuring(json!({}))).expect("the kernel with the models");
        assert!(kernel.services().get::<ModelManager>().is_some(), "the manager is offered");
        let registry = kernel.component_registry();
        for kind in ["language_model", "image_model", "decision_model"] {
            assert!(registry.kind(kind).is_some(), "{kind} is registered");
        }
    }
}
