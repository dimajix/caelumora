//! What tests share to build components (`Named`): facets, kinds of components that provide them,
//! descriptors, configurations and bundles, and the graph of a configuration.
#![expect(clippy::expect_used, reason = "test code: what fails here fails the test that runs it")]

use super::{
    Bundles, ComponentConfig, ComponentContainer, ComponentDescriptor, ComponentError,
    ComponentFacets, ComponentFailPolicy, ComponentKind, ComponentPlan, ComponentRegistry,
    ComponentResult, Graph, Services, BUNDLE_REF_KIND, COMPONENT_DEFAULT_KIND,
};
use crate::params::Params;
use crate::type_map::TypeKey;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt::Debug;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

pub trait Marker: Debug + Send + Sync {}

/// What the tests' containers are asked for, as the owner of one asks.
pub const ASKED: &[TypeKey] =
    &[TypeKey::of::<dyn Marker>(), TypeKey::of::<dyn Named>(), TypeKey::of::<dyn Choice>()];

pub fn descriptor(id: &str, kind: &str, params: Value) -> ComponentDescriptor {
    ComponentDescriptor {
        id: id.to_string(),
        kind: kind.to_string(),
        params,
        fail_policy: ComponentFailPolicy::FailOpen,
    }
}

/// The components `nodes`, each an id and its kind, in their order.
pub fn make_components(nodes: &[(&str, &str)]) -> ComponentConfig {
    let nodes = nodes.iter().map(|(id, kind)| ComponentDescriptor::new(id, kind));
    ComponentConfig { component_nodes: nodes.collect() }
}

/// The bundles a test keeps, by their names: a `ref` names one by the field `name` of its params.
#[derive(Debug, Default)]
pub struct BundlesByName(pub HashMap<String, ComponentConfig>);

#[async_trait]
impl Bundles for BundlesByName {
    async fn bundle_for(
        &self,
        reference: &ComponentDescriptor,
    ) -> ComponentResult<ComponentConfig> {
        let name = reference.params.get("name").and_then(Value::as_str).unwrap_or_default();
        self.0.get(name).cloned().ok_or_else(|| ComponentError::Bundle {
            name: name.to_string(),
            cause: "no such bundle is kept".into(),
        })
    }
}

/// The entry `id` that stands for the bundle `target` (`BundlesByName`).
pub fn reference(id: &str, target: &str) -> ComponentDescriptor {
    descriptor(id, BUNDLE_REF_KIND, json!({ "name": target }))
}

/// The graph of `config`, planned against `registry` with the bundles `bundles` and the defaults
/// `defaults` after the configuration's, for an owner that asks for `asked`, with no service.
///
/// # Errors
/// What planning it (`ComponentPlan::new`) and building it report.
pub async fn graph_with(
    registry: &Arc<ComponentRegistry>,
    config: &ComponentConfig,
    defaults: &ComponentConfig,
    asked: &[TypeKey],
    bundles: &dyn Bundles,
) -> ComponentResult<ComponentContainer> {
    let plan = ComponentPlan::new(registry, config, defaults, asked, bundles).await?;
    Graph::build(&Services::empty(), plan).await
}

/// The graph of `config` as `graph_with` builds it, of the kinds of `registry`, without bundles.
///
/// # Errors
/// As `graph_with`.
pub async fn graph_of(
    registry: ComponentRegistry,
    config: &ComponentConfig,
    defaults: &ComponentConfig,
    asked: &[TypeKey],
) -> ComponentResult<ComponentContainer> {
    let bundles = BundlesByName::default();
    graph_with(&Arc::new(registry), config, defaults, asked, &bundles).await
}

/// A facet that says which component it came from.
pub trait Named: Debug + Send + Sync {
    fn name(&self) -> String;
}

#[derive(Debug)]
pub struct Name(pub String);
impl Named for Name {
    fn name(&self) -> String {
        self.0.clone()
    }
}

/// A second facet, for components that need each other.
pub trait Other: Debug + Send + Sync {}
impl Other for Name {}

/// A facet of which there is one.
pub trait Choice: Debug + Send + Sync {}
impl Choice for Name {}

pub fn named(id: &str) -> ComponentFacets {
    let mut facets = ComponentFacets::empty();
    facets.insert::<dyn Named>(Arc::new(Name(id.to_string())));
    facets
}

/// An entry that builds on the default `target` with `params` over its own.
pub fn on_default(id: &str, target: &str, params: Value) -> ComponentDescriptor {
    descriptor(id, COMPONENT_DEFAULT_KIND, json!({ "id": target, "params": params }))
}

/// The component errors from the outermost to the innermost.
pub fn causes(error: &ComponentError) -> Vec<&ComponentError> {
    let mut chain = vec![error];
    while let ComponentError::Build { cause, .. } = chain[chain.len() - 1] {
        chain.push(cause);
    }
    chain
}

pub const NAMED: &[TypeKey] = &[TypeKey::of::<dyn Named>()];

/// What `other` is configured with, as a model is: for what builds on a default with params of its
/// own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(dead_code, reason = "read only to be checked")]
pub struct ModelParams {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    endpoint: Option<Value>,
    #[serde(default)]
    prompt_texts: Option<String>,
}

impl Params for ModelParams {}

/// A registry with the single `Choice`, the kinds `declared` and `other` that provide it - `other`
/// configured with `ModelParams` -, and how often `declared` was built.
pub fn choices() -> (ComponentRegistry, Arc<AtomicUsize>) {
    let mut registry = ComponentRegistry::default();
    let built = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&built);
    let choice = |id: &str| {
        let mut facets = ComponentFacets::empty();
        facets.insert::<dyn Choice>(Arc::new(Name(id.to_string())));
        facets
    };
    registry
        .register(ComponentKind::new("declared").provides::<dyn Choice>(), move |descriptor, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(choice(&descriptor.id))
        })
        .expect("registered once");
    registry
        .register(
            ComponentKind::new("other").params::<ModelParams>().provides::<dyn Choice>(),
            move |descriptor, _| Ok(choice(&descriptor.id)),
        )
        .expect("registered once");
    registry
        .register(ComponentKind::new("part").provides::<dyn Named>(), |descriptor, _| {
            Ok(named(&descriptor.id))
        })
        .expect("registered once");
    registry.single::<dyn Choice>(Some("declared")).expect("registered once");
    (registry, built)
}
