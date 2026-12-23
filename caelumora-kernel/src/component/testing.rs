//! What tests share to build components: for the tests of the module, facets, kinds of components
//! that provide them, descriptors and the context they are built with; for the tests of a kind
//! that a library or a plugin registers, a component of it built through a kernel (`built`).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

use super::BuildContext;
use super::{ComponentBuilder, ComponentRegistry, COMPONENT_DEFAULT_KIND};
use crate::kernel::Kernel;
use caelumora_api::component::Services;
use caelumora_api::component::{ComponentError, ComponentResult, Params};
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_domain::component::{
    ComponentBundle, ComponentConfig, ComponentDescriptor, ComponentFailPolicy,
};
use caelumora_domain::type_map::TypeKey;
use caelumora_secrets::SecretManager;
use caelumora_security::{AccessPolicy, AllowAllPolicy, Policies, SecurityContext};
use caelumora_store::{EntityStore, EntityStores, Persistence};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fmt::Debug;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

pub trait Marker: Debug + Send + Sync {}

/// The secrets of a builder a test builds components with: none, every one unknown, as a
/// component that reaches no remote side needs.
pub fn no_secrets() -> Arc<SecretManager> {
    Arc::new(SecretManager::without_vaults(Arc::new(AllowAllPolicy::new())))
}

/// The builder a test builds the components of `registry` with, without a kernel: no bundle
/// stored, no secret known.
pub fn builder_of(registry: ComponentRegistry) -> Arc<ComponentBuilder> {
    let bundles = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
        .unwrap()
        .component_bundles;
    builder_with(registry, bundles)
}

/// The builder of `registry` resolving the bundles a `ref` names in `bundles`, no secret known.
pub(crate) fn builder_with(
    registry: ComponentRegistry,
    bundles: Arc<dyn EntityStore<ComponentBundle>>,
) -> Arc<ComponentBuilder> {
    Arc::new(ComponentBuilder::new(Arc::new(registry), bundles, no_secrets()))
}

/// What the tests' containers are asked for, as the owner of one asks.
pub const ASKED: &[TypeKey] =
    &[TypeKey::of::<dyn Marker>(), TypeKey::of::<dyn Named>(), TypeKey::of::<dyn Choice>()];

pub fn test_context() -> BuildContext {
    let services = Services::empty().with(Arc::new(AllowAllPolicy::new()) as Arc<dyn AccessPolicy>);
    BuildContext::new(SecurityContext::default(), services)
}

pub fn descriptor(id: &str, kind: &str, params: Value) -> ComponentDescriptor {
    ComponentDescriptor {
        id: id.to_string(),
        kind: kind.to_string(),
        params,
        fail_policy: ComponentFailPolicy::FailOpen,
    }
}

/// The facet `T` of `component` (`descriptor`), built alone by the registry of `kernel` in
/// nobody's name, as the owner of a container that asks for `T` builds it - for a test of a kind
/// that a library or a plugin registers.
///
/// # Errors
/// What building it reports.
///
/// # Panics
/// If the component's kind does not provide `T`.
pub async fn built<T: ?Sized + Send + Sync + 'static>(
    kernel: &Kernel,
    component: ComponentDescriptor,
) -> ComponentResult<Arc<T>> {
    built_from(kernel, &ComponentConfig { component_nodes: vec![component] }).await
}

/// The first facet `T` of the components of `config`, built by the registry of `kernel` in
/// nobody's name, as the owner of a container that asks for `T` builds it: `built`, beside the
/// components a component of `T` needs.
///
/// # Errors
/// What building them reports.
///
/// # Panics
/// If none of them provides `T`.
pub async fn built_from<T: ?Sized + Send + Sync + 'static>(
    kernel: &Kernel,
    config: &ComponentConfig,
) -> ComponentResult<Arc<T>> {
    let context = BuildContext::new(SecurityContext::default(), kernel.services().clone());
    let container =
        kernel.component_builder().build(config, &[TypeKey::of::<T>()], &context).await?;
    let built = container.get_all::<T>()?.into_iter().next();
    Ok(built.expect("a component provides what it is asked for").facet)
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
