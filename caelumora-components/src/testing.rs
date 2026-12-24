//! What tests share to build components without a program (`builder_of`): a builder over kinds
//! bound by hand, no bundle stored and no secret known, and the context it builds in.
#![expect(clippy::unwrap_used, reason = "test code: what fails here fails the test that runs it")]

use crate::{BuildContext, ComponentBuilder};
use caelumora_domain::component::ComponentBundle;
use caelumora_factory::component::{ComponentRegistry, Services};
use caelumora_microkernel::Binding;
use caelumora_secrets::SecretManager;
use caelumora_security::{AccessPolicy, AllowAllPolicy, Policies, SecurityContext};
use caelumora_store::{EntityStore, EntityStores, Persistence};
use std::sync::Arc;

/// The secrets of a builder a test builds components with: none, every one unknown, as a
/// component that reaches no remote side needs.
pub fn no_secrets() -> Arc<SecretManager> {
    Arc::new(SecretManager::without_vaults(Arc::new(AllowAllPolicy::new())))
}

/// The builder a test builds the components of `registry` with: no bundle stored, no secret known.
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
    let kinds = Binding::default();
    kinds.bind(Arc::new(registry));
    Arc::new(ComponentBuilder::new(kinds, bundles, no_secrets()))
}

/// The context a test builds in: nobody's name, with a policy that allows all as its one service.
pub fn test_context() -> BuildContext {
    let services = Services::empty().with(Arc::new(AllowAllPolicy::new()) as Arc<dyn AccessPolicy>);
    BuildContext::new(SecurityContext::default(), services)
}
