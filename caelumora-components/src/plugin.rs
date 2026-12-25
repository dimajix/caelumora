//! How the components are joined to a program: as the service `components` of the microkernel,
//! which makes their builder (`ComponentsPlugin`).

use crate::ComponentBuilder;
use caelumora_domain::component::ComponentBundle;
use caelumora_entity::lifecycle::Lifecycle;
use caelumora_factory::component::ComponentRegistry;
use caelumora_microkernel::{
    Plugin, PluginBuilder, Provided, Reach, ServiceDecl, Wiring, WiringError,
};
use caelumora_secrets::SecretManager;
use caelumora_security::Policies;
use caelumora_store::Persistence;
use std::sync::Arc;

/// The name of the service of the components.
const COMPONENTS: &str = "components";

/// The service `components`: the builder of the components of a configuration, over the kinds it
/// binds, with the lifecycle of the component bundles it resolves a `ref` in. The lifecycle
/// announces nothing and guards no holder, since only the seed makes bundles.
///
/// | Service | Uses | Binds | Provides |
/// |---|---|---|---|
/// | `components` | `Persistence`, `Policies`, `SecretManager` | `ComponentRegistry` | `ComponentBuilder`, `Lifecycle<ComponentBundle>` |
#[derive(Debug)]
pub struct ComponentsPlugin;

impl Plugin for ComponentsPlugin {
    fn name(&self) -> &'static str {
        "components"
    }

    /// Registers the service `components`.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        builder.service(
            ServiceDecl::new(COMPONENTS, made)
                .uses::<Persistence>()
                .uses::<Policies>()
                .uses::<SecretManager>()
                .binds::<ComponentRegistry>()
                .provides::<ComponentBuilder>(Reach::SERVICES)
                .provides::<Lifecycle<ComponentBundle>>(Reach::SERVICES),
        )
    }
}

/// The builder of components over the bundles kept in the store the wiring hands, asking its
/// secrets; and the lifecycle of those bundles, asking its policies.
///
/// # Errors
/// As `Wiring::get` and `Wiring::binding`; if the store of bundles cannot be opened.
fn made(wiring: &Wiring<'_>) -> Result<Provided, WiringError> {
    let persistence = wiring.get::<Persistence>()?;
    let bundles = persistence.entity_store::<ComponentBundle>().map_err(|e| wiring.failed(e))?;
    let policies = wiring.get::<Policies>()?;
    let lifecycle = Lifecycle::new(&bundles, Arc::new(()), Arc::clone(policies.access_policy()));
    let kinds = wiring.binding::<ComponentRegistry>()?;
    let builder = ComponentBuilder::new(kinds, bundles, wiring.get::<SecretManager>()?);
    Ok(Provided::new().with(Arc::new(builder)).with(Arc::new(lifecycle)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component_unavailable;
    use crate::testing::test_context;
    use caelumora_domain::component::testing::{make_bundle, make_components};
    use caelumora_domain::component::ComponentConfig;
    use caelumora_domain::config::AppConfig;
    use caelumora_domain::scope::Scope;
    use caelumora_events::plugin::EventsPlugin;
    use caelumora_factory::component::testing::{named, reference, Named, ASKED};
    use caelumora_factory::component::ComponentKind;
    use caelumora_groups::plugin::GroupsPlugin;
    use caelumora_microkernel::{MicrokernelBuilder, Sections};
    use caelumora_secrets::plugin::SecretsPlugin;
    use caelumora_security::plugin::PoliciesPlugin;
    use caelumora_security::SecurityContext;
    use caelumora_store::plugin::StorePlugin;
    use caelumora_store::EntityStores;
    use caelumora_users::plugin::UsersPlugin;
    use std::sync::OnceLock;

    /// What a service is handed of the components, beside the stores.
    type Handed = (Arc<ComponentBuilder>, Arc<Lifecycle<ComponentBundle>>, Arc<Persistence>);

    /// A service that provides the kinds of components, the kind `named` alone, uses the builder
    /// and the lifecycle of bundles, and keeps them with the stores it was handed.
    #[derive(Default)]
    struct Probe {
        handed: Arc<OnceLock<Handed>>,
    }

    impl Plugin for Probe {
        fn name(&self) -> &'static str {
            "probe"
        }

        fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
            let handed = Arc::clone(&self.handed);
            let service = ServiceDecl::new("probe", move |wiring| {
                let _ = handed.set((wiring.get()?, wiring.get()?, wiring.get()?));
                let mut kinds = ComponentRegistry::default();
                let kind = ComponentKind::new("named").provides::<dyn Named>();
                kinds
                    .register(kind, |node, _| Ok(named(&node.id)))
                    .map_err(|e| wiring.failed(e))?;
                Ok(Provided::new().with(Arc::new(kinds)))
            });
            let service = service.uses::<ComponentBuilder>().uses::<Lifecycle<ComponentBundle>>();
            let service = service.uses::<Persistence>();
            builder.service(service.provides::<ComponentRegistry>(Reach::SERVICES))
        }
    }

    /// The builder the service provides plans with the kinds it binds and resolves a `ref` in the
    /// store the others are handed; the lifecycle it provides purges a bundle of that store, which
    /// no `ref` finds then.
    #[tokio::test]
    async fn the_builder_resolves_the_bundles_the_lifecycle_keeps() {
        let config = AppConfig::default();
        let probe = Probe::default();
        let handed = Arc::clone(&probe.handed);
        let platform: Vec<Arc<dyn Plugin>> = vec![
            Arc::new(EventsPlugin),
            Arc::new(PoliciesPlugin::new(&config)),
            Arc::new(SecretsPlugin::new(config.secrets.clone())),
            Arc::new(UsersPlugin::new(config.users.clone())),
            Arc::new(StorePlugin::new(config.persistence.clone())),
            Arc::new(GroupsPlugin),
            Arc::new(ComponentsPlugin),
            Arc::new(probe),
        ];
        let wired = MicrokernelBuilder::new(Sections::default()).with_platform(platform).build();
        let _microkernel = wired.expect("the services are made").open().await.unwrap();
        let (builder, lifecycle, persistence) = handed.get().expect("what the probe was handed");
        let stores = EntityStores::open(persistence).unwrap();
        let mut bundle = ComponentBundle {
            components: make_components(&[("stop", "named")]),
            ..make_bundle("basics", &Scope::GlobalScope)
        };
        stores.component_bundles.create(&SecurityContext::system(), &mut bundle).await.unwrap();
        let config = ComponentConfig { component_nodes: vec![reference("ref", "basics")] };

        let container = builder.build(&config, ASKED, &test_context()).await.unwrap();
        let names: Vec<_> =
            container.get_all::<dyn Named>().unwrap().iter().map(|c| c.name()).collect();
        assert_eq!(names, ["stop"], "the bundle's components, of the kind bound");

        assert!(lifecycle.purge_for_good(bundle.id).await.unwrap(), "purged");
        let error = builder.build(&config, ASKED, &test_context()).await.map(drop).unwrap_err();
        assert!(component_unavailable(&error), "gone from the store: {error}");
    }
}
