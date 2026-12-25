//! What tests share to build components (`built`): for the tests of a kind that a plugin of the
//! agent side or of the platform registers, a component of it built through a kernel.
//!
//! It offers the factory's facets, kinds and descriptors (`caelumora_factory::component::testing`)
//! beside, and the builders of the service `components` (`caelumora_components::testing`).
#![expect(clippy::expect_used, reason = "test code: what fails here fails the test that runs it")]

pub use caelumora_components::testing::*;
pub use caelumora_factory::component::testing::*;

use crate::kernel::{Acting, Kernel};
use caelumora_api::component::ComponentResult;
use caelumora_domain::component::{ComponentConfig, ComponentDescriptor};
use caelumora_domain::type_map::TypeKey;
use caelumora_security::SecurityContext;
use std::sync::Arc;

/// The facet `T` of `component` (`descriptor`), built alone by the registry of `kernel` in nobody's
/// name, as the owner of a container that asks for `T` builds it - for a test of a kind that a
/// plugin of the agent side or of the platform registers.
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
    let context =
        Acting::given(SecurityContext::default()).build_context(kernel.services().clone());
    let container =
        kernel.component_builder().build(config, &[TypeKey::of::<T>()], &context).await?;
    let built = container.get_all::<T>()?.into_iter().next();
    Ok(built.expect("a component provides what it is asked for").facet)
}
