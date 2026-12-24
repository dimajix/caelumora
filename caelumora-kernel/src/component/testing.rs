//! What tests share to build components (`built`): for the tests of a kind that a library or a
//! plugin registers, a component of it built through a kernel.
//!
//! For the tests of the module, the builder without a kernel and the context it builds in, beside
//! the factory's facets, kinds and descriptors (`caelumora_factory::component::testing`), which it
//! offers too.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: what fails here fails the test that runs it"
)]

pub use caelumora_factory::component::testing::*;

use super::BuildContext;
use super::{ComponentBuilder, ComponentRegistry};
use crate::kernel::Kernel;
use caelumora_api::component::{ComponentResult, Services};
use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
use caelumora_domain::type_map::TypeKey;
use caelumora_secrets::SecretManager;
use caelumora_security::{AccessPolicy, AllowAllPolicy, Policies, SecurityContext};
use caelumora_store::{EntityStore, EntityStores, Persistence};
use std::sync::Arc;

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

pub fn test_context() -> BuildContext {
    let services = Services::empty().with(Arc::new(AllowAllPolicy::new()) as Arc<dyn AccessPolicy>);
    BuildContext::new(SecurityContext::default(), services)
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
