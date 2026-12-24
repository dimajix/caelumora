//! The builder of the components of a configuration (`ComponentBuilder`): it plans them against the
//! registered kinds before anything is built - their `ref`s resolved to the component bundles they
//! name (issue 455), their defaults those of the singles (issue 445), their params, what asks for
//! them and their credentials checked -, then builds them as a graph (`Graph`).

use super::BuildContext;
use caelumora_api::component::{
    ComponentContainer, ComponentError, ComponentKind, ComponentResult,
};
use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
use caelumora_domain::remote::RemoteEndpoint;
use caelumora_domain::scope::Scope;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_factory::component::{
    ComponentRegistry, Graph, Planned, BUNDLE_REF_KIND, COMPONENT_DEFAULT_KIND,
};
use caelumora_secrets::SecretManager;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use serde::Deserialize;
use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fmt::Debug;
use std::sync::Arc;

/// The bundle a `ref` names: its name, in exactly its scope.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleRef {
    name: Name,
    #[serde(default)]
    scope: Scope,
}

/// Builds the component container of a configuration against the registered kinds: its `ref`s
/// resolved, its params, what asks for its components and their credentials checked before anything
/// is built.
pub struct ComponentBuilder {
    registry: Arc<ComponentRegistry>,
    bundles: Arc<dyn EntityStore<ComponentBundle>>,
    /// What the credentials of the components that reach a remote side are asked of (issue 310).
    secrets: Arc<SecretManager>,
}

impl Debug for ComponentBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentBuilder").field("registry", &self.registry).finish()
    }
}

impl ComponentBuilder {
    /// A builder with the kinds of `registry`, resolving the bundles a `ref` names in `bundles`,
    /// and asking `secrets` whether the credentials of the components that reach a remote side
    /// may be used.
    pub(crate) fn new(
        registry: Arc<ComponentRegistry>,
        bundles: Arc<dyn EntityStore<ComponentBundle>>,
        secrets: Arc<SecretManager>,
    ) -> Self {
        Self { registry, bundles, secrets }
    }

    /// The registry it plans with.
    pub fn registry(&self) -> &Arc<ComponentRegistry> {
        &self.registry
    }

    /// Builds the components of `config` with the factories of the registry,
    /// each in `context` - a component asked for by another first, the
    /// rest in the order of the configuration -, for an owner that asks it
    /// for the facets `asked` and no other (issue 337).
    ///
    /// A `ref` stands for the components of the bundle it names, in their
    /// order, where it is written (issue 270).
    ///
    /// What it accepts is the closure of `asked`: the components that
    /// provide one of those facets, and those that provide a facet one of
    /// them needs (`ComponentKind::needs`), in turn. A component that
    /// provides none would be built for nothing - reading its owner's
    /// secrets, connecting - and is refused before anything is built.
    ///
    /// # Errors
    /// `ComponentError::DuplicateId` if two entries of `config` share an id, or two of the
    /// components they stand for do - wrapped with the `ref` that brings the second -;
    /// `ComponentError::InvalidConfig` if two provide a facet of which there is one, or - wrapped
    /// with its entry - one provides no facet of the closure or has params its kind does not take
    /// or finds wrong, refused before anything is built; `ComponentError::Failed` of a
    /// `SecretError`, wrapped so, for one whose credential its owner may not use or not send to its
    /// endpoint, or whose vault is not configured, refused before anything is built; whatever
    /// resolving a `ref` or building a component reports, wrapped with its id and kind.
    pub async fn build(
        &self,
        config: &ComponentConfig,
        asked: &[TypeKey],
        context: &BuildContext,
    ) -> ComponentResult<ComponentContainer> {
        self.build_with_defaults(config, &ComponentConfig::default(), asked, context).await
    }

    /// Builds the components of `config` as `build` does, with the components of `defaults` as
    /// the defaults of the singles they provide, for this container alone: after the
    /// configuration's, in place of the kinds the singles were declared with. A kind of agent gives
    /// its own (`LibraryBuilder::register_agent_kind`).
    ///
    /// # Errors
    /// As `build`; and as `ComponentRegistry::set_defaults` for
    /// `defaults`.
    pub async fn build_with_defaults(
        &self,
        config: &ComponentConfig,
        defaults: &ComponentConfig,
        asked: &[TypeKey],
        context: &BuildContext,
    ) -> ComponentResult<ComponentContainer> {
        let own_defaults = self.registry.defaults_of(defaults)?;
        let planned = self.plan(config, &own_defaults, &context.acting.context()).await?;
        // Refused before anything is built: params a kind does not take or
        // finds wrong (issue 515), and what nobody asks for, which would read
        // its owner's secrets for nothing (issue 337).
        self.require_buildable(&planned, &own_defaults, asked)?;
        // Credentials its owner may not use, or not send where they go, are refused before
        // anything reads them (issue 310).
        self.require_usable(&planned, &context.acting.context()).await?;
        Graph::build(Arc::clone(&self.registry), &context.services, asked, planned, own_defaults)
            .await
    }

    /// Whether a container built for an owner that asks for the facets
    /// `asked` would accept `config`, its `ref`s resolved in the name
    /// `context`: for whoever writes a configuration in a request, before
    /// the verb (issue 337), and builds it in someone else's name - the
    /// components of a channel, built in its owner's (issue 321) -, so that
    /// they name only what they may read themselves, and only credentials
    /// they may use (issue 310). Nothing is built.
    ///
    /// # Errors
    /// As `build` before it builds anything: `ComponentError::Bundle`, wrapped with the `ref`, for
    /// one `context` may not read or whose store fails; `ComponentError::DuplicateId`,
    /// `ComponentError::UnsupportedKind`, `ComponentError::InvalidConfig` for two components of a
    /// single, one nobody asks for, or one whose params its kind does not take or finds wrong -
    /// wrapped with it, and with the `ref` that brings it -; `ComponentError::Failed` of a
    /// `SecretError`, wrapped so, for one whose credential `context` may not use or not send to its
    /// endpoint, or whose vault is not configured.
    pub async fn require_acceptable(
        &self,
        config: &ComponentConfig,
        asked: &[TypeKey],
        context: &SecurityContext,
    ) -> ComponentResult<()> {
        let planned = self.plan(config, &HashMap::new(), context).await?;
        self.require_buildable(&planned, &HashMap::new(), asked)?;
        self.require_usable(&planned, context).await
    }

    /// The components of `config`, its `ref`s resolved in the name `context` and those that build
    /// on a default resolved among `own_defaults` and the registry's, with the facets their kinds
    /// provide - checked, but not built.
    ///
    /// # Errors
    /// `ComponentError::DuplicateId` if two entries of `config` share an id, or two of the
    /// components they stand for do - wrapped with the `ref` that brings the second -;
    /// `ComponentError::UnsupportedKind` for a kind that is not registered,
    /// `ComponentError::InvalidConfig` if two provide a facet of which there is one; whatever
    /// resolving an entry reports, wrapped with it.
    async fn plan(
        &self,
        config: &ComponentConfig,
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
        context: &SecurityContext,
    ) -> ComponentResult<Vec<Planned>> {
        let mut entries = HashSet::new();
        // The entry of `config` each component's id came from.
        let mut ids: HashMap<String, &ComponentDescriptor> = HashMap::new();
        let mut planned = Vec::with_capacity(config.component_nodes.len());
        for node in &config.component_nodes {
            if !entries.insert(node.id.as_str()) {
                return Err(ComponentError::DuplicateId(node.id.clone()));
            }
            let brought_by = (node.kind == BUNDLE_REF_KIND).then(|| node.clone());
            for descriptor in self
                .resolve(node, own_defaults, context)
                .await
                .map_err(|cause| ComponentError::of_component(node, cause))?
            {
                if let Some(earlier) = ids.insert(descriptor.id.clone(), node) {
                    // Two plain entries of one id are caught above: at least
                    // one of the two is a ref, and it is named.
                    let entry = if node.kind == BUNDLE_REF_KIND { node } else { earlier };
                    return Err(ComponentError::of_component(
                        entry,
                        ComponentError::DuplicateId(descriptor.id),
                    ));
                }
                let provides = self
                    .registry
                    .kind(&descriptor.kind)
                    .ok_or_else(|| {
                        ComponentError::of_component(
                            node,
                            ComponentError::UnsupportedKind(descriptor.kind.clone()),
                        )
                    })?
                    .provided()
                    .to_vec();
                planned.push(Planned { descriptor, provides, brought_by: brought_by.clone() });
            }
        }
        for single in self.registry.singles() {
            let providers: Vec<&str> = planned
                .iter()
                .filter(|p| p.provides.iter().any(|f| f.id == single.id))
                .map(|p| p.descriptor.id.as_str())
                .collect();
            if let [first, second, ..] = providers.as_slice() {
                return Err(ComponentError::InvalidConfig(format!(
                    "components '{first}' and '{second}' both provide {}, of which there is one",
                    single.name()
                )));
            }
        }
        Ok(planned)
    }

    /// Whether a container may build `planned` - the components of a configuration, planned
    /// (`plan`) - for an owner that asks for the facets `asked`, with the defaults `own_defaults`:
    /// the params of every one are those its kind takes (`require_params`), and every one provides
    /// a facet of the closure of `asked` (`require_asked`), in that order. Nothing is built.
    ///
    /// # Errors
    /// As `require_params` and `require_asked`.
    fn require_buildable(
        &self,
        planned: &[Planned],
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
        asked: &[TypeKey],
    ) -> ComponentResult<()> {
        self.require_params(planned)?;
        self.require_asked(planned, own_defaults, asked)
    }

    /// Whether the params of every component of `planned` are those its kind takes
    /// (`ComponentKind::params`), with values it finds right (`Params::check`): one it does not
    /// take, or a value it finds wrong, is refused before anything is built.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` for the first whose params are not, and
    /// `ComponentError::UnsupportedKind` for one whose kind is not registered - wrapped with the
    /// component and the `ref` that brings it (`Planned::wrapped`).
    fn require_params(&self, planned: &[Planned]) -> ComponentResult<()> {
        for component in planned {
            let descriptor = &component.descriptor;
            let checked = match self.registry.kind(&descriptor.kind) {
                Some(kind) => kind.check_params(&descriptor.params),
                None => Err(ComponentError::UnsupportedKind(descriptor.kind.clone())),
            };
            checked.map_err(|cause| component.wrapped(cause))?;
        }
        Ok(())
    }

    /// Whether the credential of every remote side extracted of the params of a component of
    /// `planned` (`ComponentKind::extracted`) may be used in the name `context` and sent there: for
    /// whoever writes a configuration, before the verb, and for its owner as it is built. The
    /// default of a single, built as it is first asked for and not planned, is asked only as its
    /// credential is read: the operator configures one, or the code of a kind of owner.
    ///
    /// # Errors
    /// `ComponentError::Failed` of a `SecretError` for the first whose credential may not, or whose
    /// vault is not configured - wrapped with the component and the `ref` that brings it
    /// (`Planned::wrapped`).
    async fn require_usable(
        &self,
        planned: &[Planned],
        context: &SecurityContext,
    ) -> ComponentResult<()> {
        let secrets = self.secrets.for_context(context.clone());
        for component in planned {
            let descriptor = &component.descriptor;
            // A kind that is not registered, and params it does not take, were refused before
            // (`require_params`).
            let Some(kind) = self.registry.kind(&descriptor.kind) else { continue };
            let checked = async {
                for endpoint in kind.extracted::<RemoteEndpoint>(&descriptor.params)? {
                    endpoint.require_usable(&secrets).await?;
                }
                Ok(())
            };
            checked.await.map_err(|cause: ComponentError| component.wrapped(cause))?;
        }
        Ok(())
    }

    /// Whether every component of `planned` provides a facet of the closure
    /// of `asked` (`closure`): one that provides none would be built for
    /// nothing, reading its owner's secrets (issue 337).
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig`, wrapped with the component and the `ref` that brings it
    /// (`Planned::wrapped`), for the first that provides none.
    fn require_asked(
        &self,
        planned: &[Planned],
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
        asked: &[TypeKey],
    ) -> ComponentResult<()> {
        let closure = self.closure(planned, own_defaults, asked);
        match planned
            .iter()
            .find(|p| !p.provides.iter().any(|f| closure.iter().any(|c| c.id == f.id)))
        {
            None => Ok(()),
            Some(stray) => {
                let provided =
                    stray.provides.iter().map(TypeKey::name).collect::<Vec<_>>().join(", ");
                Err(stray.wrapped(ComponentError::InvalidConfig(format!(
                    "it provides {provided}, which nothing asks for where it is configured"
                ))))
            }
        }
    }

    /// The facets the components of `planned` may be asked for: `asked`,
    /// and whatever the components that provide one of them - planned, or
    /// the default of a single none provides - need in turn, until nothing
    /// is added (issue 337).
    fn closure(
        &self,
        planned: &[Planned],
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
        asked: &[TypeKey],
    ) -> Vec<TypeKey> {
        let mut closure = asked.to_vec();
        let mut next = 0;
        while let Some(facet) = closure.get(next).copied() {
            next += 1;
            let mut kinds: Vec<String> = planned
                .iter()
                .filter(|p| p.provides.iter().any(|f| f.id == facet.id))
                .map(|p| p.descriptor.kind.clone())
                .collect();
            if kinds.is_empty() {
                kinds.extend(
                    self.registry
                        .default_for(facet.id, own_defaults)
                        .map(|descriptor| descriptor.kind),
                );
            }
            let needs = kinds.iter().filter_map(|kind| self.registry.kind(kind));
            for need in needs.flat_map(ComponentKind::needed) {
                if !closure.iter().any(|f| f.id == need.id) {
                    closure.push(*need);
                }
            }
        }
        closure
    }

    /// `node` itself; for `kind: "default"` the default it builds on
    /// (`on_default`); or - for `kind: "ref"` - the components of the bundle
    /// it names, in their order (issues 270, 455), each built on its default
    /// as `node` would be, found by its name fresh on every call, in the
    /// name `context` of whichever component graph is referencing it.
    /// This ensures things like secret resolution run under the actual
    /// caller's name rather than a synthetic one, at the cost of not sharing
    /// a single instance across references (e.g. an `mcp_server` of a bundle
    /// re-runs discovery for every personality that references it).
    async fn resolve(
        &self,
        node: &ComponentDescriptor,
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
        context: &SecurityContext,
    ) -> ComponentResult<Vec<ComponentDescriptor>> {
        if node.kind == COMPONENT_DEFAULT_KIND {
            return Ok(vec![self.registry.on_default(node, own_defaults)?]);
        }
        if node.kind != BUNDLE_REF_KIND {
            return Ok(vec![node.clone()]);
        }
        let target: BundleRef = serde_json::from_value(node.params.clone())
            .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
        let name = ScopedName { name: target.name, scope: target.scope };
        let components = self
            .bundles
            .find_by_name(context, &name)
            .await
            .map_err(|cause| ComponentError::Bundle {
                name: name.to_string(),
                cause: Box::new(cause),
            })?
            .components;
        if let Some(inner) =
            components.component_nodes.iter().find(|inner| inner.kind == BUNDLE_REF_KIND)
        {
            return Err(ComponentError::InvalidConfig(format!(
                "component bundle '{name}' cannot include a ref ('{}')",
                inner.id
            )));
        }
        components
            .component_nodes
            .into_iter()
            .map(|inner| match inner.kind.as_str() {
                COMPONENT_DEFAULT_KIND => self
                    .registry
                    .on_default(&inner, own_defaults)
                    .map_err(|cause| ComponentError::of_component(&inner, cause)),
                _ => Ok(inner),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use async_trait::async_trait;
    use caelumora_api::component::{
        ComponentFacets, ComponentKind, FactoryError, FactoryResult, Params, Services,
    };
    use caelumora_api::error::component_unavailable;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::component::testing::{make_bundle, make_components};
    use caelumora_domain::component::{ComponentBundleId, ComponentFailPolicy};
    use caelumora_domain::query::{Page, Query};
    use caelumora_domain::remote::RemoteEndpoint;
    use caelumora_domain::removal::{Removal, RemovalId};
    use caelumora_domain::scope::ScopeField;
    use caelumora_domain::secret::SecretError;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::store::{StoreError, StoreResult};
    use caelumora_domain::user::UserId;
    use caelumora_security::{OwnershipPolicy, Policies};
    use caelumora_store::{Deleted, EntityStores, Persistence};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Debug)]
    struct MarkerImpl;
    impl Marker for MarkerImpl {}

    /// A store holding the global bundles `name`, each the list `nodes`.
    async fn store_with(
        bundles: &[(&str, &[(&str, &str)])],
    ) -> Arc<dyn EntityStore<ComponentBundle>> {
        let store = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
            .unwrap()
            .component_bundles;
        for (name, nodes) in bundles {
            store
                .create(&SecurityContext::default(), &mut bundle(name, make_components(nodes)))
                .await
                .unwrap();
        }
        store
    }

    /// The global bundle `name` of `components`.
    fn bundle(name: &str, components: ComponentConfig) -> ComponentBundle {
        ComponentBundle { components, ..make_bundle(name, &Scope::GlobalScope) }
    }

    fn reference(id: &str, target: &str) -> ComponentDescriptor {
        descriptor(id, BUNDLE_REF_KIND, json!({ "name": target }))
    }

    /// Each container a `ref` is built into builds its components anew, in the name of its own
    /// owner, which the graph keeps, not the component (issue 516).
    #[tokio::test]
    async fn ref_kind_builds_fresh_each_time() {
        let build_count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&build_count);

        let store = store_with(&[("shared-marker", &[("marker", "counter")])]).await;
        let mut registry = ComponentRegistry::default();
        registry
            .register(
                ComponentKind::new("counter").provides::<dyn Marker>(),
                move |_node, _context| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn Marker>(Arc::new(MarkerImpl));
                    Ok(facets)
                },
            )
            .expect("registered once");
        let builder = builder_with(registry, store);
        let config = ComponentConfig { component_nodes: vec![reference("ref", "shared-marker")] };

        let container_a = builder.build(&config, ASKED, &test_context()).await.unwrap();
        let container_b = builder.build(&config, ASKED, &test_context()).await.unwrap();

        assert_eq!(
            build_count.load(Ordering::SeqCst),
            2,
            "each ref must build fresh, not reuse a cached instance"
        );
        assert!(!Arc::ptr_eq(
            &container_a.get_all::<dyn Marker>().unwrap()[0].facet,
            &container_b.get_all::<dyn Marker>().unwrap()[0].facet
        ));
    }

    /// A builder of the kind `named`, whose components are named by their
    /// id, resolving references in `store`.
    fn named_builder(store: Arc<dyn EntityStore<ComponentBundle>>) -> Arc<ComponentBuilder> {
        let mut registry = ComponentRegistry::default();
        registry
            .register(ComponentKind::new("named").provides::<dyn Named>(), |node, _| {
                Ok(named(&node.id))
            })
            .expect("registered once");
        builder_with(registry, store)
    }

    fn names(container: &ComponentContainer) -> Vec<String> {
        container.get_all::<dyn Named>().unwrap().iter().map(|c| c.name()).collect()
    }

    #[tokio::test]
    async fn a_ref_stands_for_its_components_in_their_order_where_it_is_written() {
        let store = store_with(&[("basics", &[("stop", "named"), ("notes", "named")])]).await;
        let builder = named_builder(store);
        let config = ComponentConfig {
            component_nodes: vec![
                descriptor("prompt", "named", json!(null)),
                reference("basics", "basics"),
                descriptor("memory", "named", json!(null)),
            ],
        };

        let container = builder.build(&config, ASKED, &test_context()).await.unwrap();
        assert_eq!(names(&container), ["prompt", "stop", "notes", "memory"]);
        let built_from: Vec<String> =
            container.components().component_nodes.into_iter().map(|node| node.id).collect();
        assert_eq!(
            built_from,
            ["prompt", "stop", "notes", "memory"],
            "what it was built from, resolved"
        );
    }

    #[tokio::test]
    async fn a_component_brought_twice_through_a_ref_is_refused_with_the_ref_named() {
        let store = store_with(&[
            ("basics", &[("stop", "named"), ("notes", "named")]),
            ("more", &[("notes", "named")]),
        ])
        .await;
        let builder = named_builder(store);
        let notes = || descriptor("notes", "named", json!(null));

        for (nodes, named) in [
            (vec![reference("basics", "basics"), notes()], "basics"),
            (vec![notes(), reference("basics", "basics")], "basics"),
            (vec![reference("basics", "basics"), reference("more", "more")], "more"),
            (vec![reference("basics", "basics"), reference("again", "basics")], "again"),
        ] {
            let error = builder
                .build(&ComponentConfig { component_nodes: nodes }, ASKED, &test_context())
                .await
                .unwrap_err();
            assert!(
                matches!(
                    &error,
                    ComponentError::Build { component, cause, .. }
                        if component == named
                            && matches!(cause.as_ref(), ComponentError::DuplicateId(_))
                ),
                "{error}"
            );
        }
    }

    #[tokio::test]
    async fn a_ref_to_nothing_stored_is_refused_as_unavailable() {
        let builder = named_builder(
            EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
                .unwrap()
                .component_bundles,
        );
        let config =
            ComponentConfig { component_nodes: vec![reference("ref-a", "does-not-exist")] };
        let error = builder.build(&config, ASKED, &test_context()).await.unwrap_err();
        assert!(
            matches!(
                causes(&error)[..],
                [ComponentError::Build { .. }, ComponentError::Bundle { .. }]
            ),
            "{error}"
        );
        assert!(component_unavailable(&error), "through the component it was building");
        assert!(
            error.to_string().contains("'does-not-exist'"),
            "names what it could not read: {error}"
        );
    }

    /// A store of bundles that fails whatever it is asked.
    #[derive(Debug)]
    struct Failing;

    impl Failing {
        fn failed<T>() -> StoreResult<T> {
            Err(StoreError::Backend("unreachable".to_string()))
        }
    }

    #[async_trait]
    impl EntityStore<ComponentBundle> for Failing {
        async fn create(&self, _: &SecurityContext, _: &mut ComponentBundle) -> StoreResult<()> {
            Self::failed()
        }
        fn owner_of_new(&self, _: &SecurityContext) -> StoreResult<ActorId> {
            Self::failed()
        }
        async fn get(
            &self,
            _: &SecurityContext,
            _: ComponentBundleId,
        ) -> StoreResult<ComponentBundle> {
            Self::failed()
        }
        async fn update(&self, _: &SecurityContext, _: &mut ComponentBundle) -> StoreResult<()> {
            Self::failed()
        }
        async fn delete(
            &self,
            _: &SecurityContext,
            _: ComponentBundleId,
            _: &Removal,
        ) -> StoreResult<bool> {
            Self::failed()
        }
        async fn list(
            &self,
            _: &SecurityContext,
            _: &Query<ScopeField>,
        ) -> StoreResult<Page<ComponentBundle>> {
            Self::failed()
        }
        async fn restore(
            &self,
            _: &SecurityContext,
            _: ComponentBundleId,
        ) -> StoreResult<ComponentBundle> {
            Self::failed()
        }
        async fn begin_purge(
            &self,
            _: &SecurityContext,
            _: ComponentBundleId,
        ) -> StoreResult<Option<ComponentBundle>> {
            Self::failed()
        }
        async fn purge(&self, _: &SecurityContext, _: ComponentBundleId) -> StoreResult<bool> {
            Self::failed()
        }
        async fn get_deleted(
            &self,
            _: &SecurityContext,
            _: ComponentBundleId,
        ) -> StoreResult<Deleted<ComponentBundle>> {
            Self::failed()
        }
        async fn list_deleted(
            &self,
            _: &SecurityContext,
            _: &Query<ScopeField>,
        ) -> StoreResult<Page<Deleted<ComponentBundle>>> {
            Self::failed()
        }
        async fn list_deleted_with(
            &self,
            _: &SecurityContext,
            _: RemovalId,
            _: &Query<ScopeField>,
        ) -> StoreResult<Page<ComponentBundle>> {
            Self::failed()
        }
        async fn find_by_name(
            &self,
            _: &SecurityContext,
            _: &ScopedName,
        ) -> StoreResult<ComponentBundle> {
            Self::failed()
        }
    }

    /// A store that fails while a `ref`'s bundle is looked for is told as
    /// the store's failure, not as a bundle missing - no reason to leave
    /// anyone out, as a bundle gone is (issue 457).
    #[tokio::test]
    async fn a_ref_whose_store_fails_is_told_as_the_stores_failure() {
        let builder = named_builder(Arc::new(Failing));
        let config = ComponentConfig { component_nodes: vec![reference("ref-a", "tools")] };
        let error = builder.build(&config, ASKED, &test_context()).await.unwrap_err();
        assert!(
            matches!(
                causes(&error)[..],
                [ComponentError::Build { .. }, ComponentError::Bundle { .. }]
            ),
            "{error}"
        );
        let [_, ComponentError::Bundle { cause, .. }] = causes(&error)[..] else { unreachable!() };
        let backend = cause.downcast_ref::<StoreError>();
        assert!(matches!(backend, Some(StoreError::Backend(_))), "its store's: {cause}");
        assert!(!component_unavailable(&error), "the store failed");
    }

    /// A `ref` names a bundle by its name in exactly its scope, the global
    /// one unless it names another (issue 455), and by nothing else.
    #[tokio::test]
    async fn a_ref_names_a_bundle_in_exactly_its_scope() {
        let store = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
            .unwrap()
            .component_bundles;
        let user_id = UserId::new();
        let mut own = ComponentBundle {
            components: make_components(&[("stop", "named")]),
            security_attributes: SecurityAttributes::owned_by(ActorId::User(user_id)),
            ..make_bundle("mine", &Scope::UserScope { user_id })
        };
        store.create(&SecurityContext::default(), &mut own).await.unwrap();
        let builder = named_builder(store);
        let built = |params: Value| {
            let config = ComponentConfig {
                component_nodes: vec![descriptor("ref", BUNDLE_REF_KIND, params)],
            };
            let builder = Arc::clone(&builder);
            async move { builder.build(&config, ASKED, &test_context()).await }
        };

        let found =
            built(json!({ "name": "mine", "scope": { "UserScope": { "user_id": user_id } } }))
                .await
                .unwrap();
        assert_eq!(names(&found), ["stop"], "in the scope it names");
        let global = built(json!({ "name": "mine" })).await.unwrap_err();
        assert!(
            component_unavailable(&global),
            "not looked for elsewhere than the global scope: {global}"
        );
        let by_id = built(json!({ "id": own.id })).await.unwrap_err();
        assert!(
            matches!(
                causes(&by_id)[..],
                [ComponentError::Build { .. }, ComponentError::InvalidConfig(_)]
            ),
            "nor by its id: {by_id}"
        );
    }

    #[tokio::test]
    async fn a_bundle_cannot_include_a_ref() {
        let store = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
            .unwrap()
            .component_bundles;
        let nested = ComponentConfig {
            component_nodes: vec![
                descriptor("plain", "named", json!(null)),
                reference("inner", "b"),
            ],
        };
        store.create(&SecurityContext::default(), &mut bundle("a", nested)).await.unwrap();
        let builder = named_builder(store);
        let config = ComponentConfig { component_nodes: vec![reference("ref-a", "a")] };
        let error = builder.build(&config, ASKED, &test_context()).await.unwrap_err();
        assert!(
            matches!(
                causes(&error)[..],
                [ComponentError::Build { .. }, ComponentError::InvalidConfig(_)]
            ),
            "{error}"
        );
        assert!(error.to_string().contains("'inner'"), "names the ref within: {error}");
    }

    /// Two components of a configuration that provide a single are refused, naming both.
    #[tokio::test]
    async fn two_components_that_provide_a_single_are_refused() {
        let (registry, _) = choices();
        let builder = builder_of(registry);

        let two = make_components(&[("mine", "other"), ("yours", "other")]);
        let message = builder.build(&two, ASKED, &test_context()).await.expect_err("there is one");

        let message = message.to_string();
        assert!(message.contains("'mine' and 'yours' both provide Choice"), "{message}");
    }

    /// Issue 515: a parameter a kind does not take is refused, naming the component and the
    /// parameter, whether the kind takes parameters or not - before anything is built, and before a
    /// configuration that names it is written; also one of a component a `ref` brings.
    #[tokio::test]
    async fn a_parameter_a_kind_does_not_take_is_refused_before_anything_is_built() {
        let store = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
            .unwrap()
            .component_bundles;
        let shared = ComponentConfig {
            component_nodes: vec![descriptor("within", "declared", json!({ "keep": 0.5 }))],
        };
        store.create(&SecurityContext::default(), &mut bundle("shared", shared)).await.unwrap();
        let (choices, built) = choices();
        let builder = builder_with(choices, store);
        for (node, named) in [
            (
                descriptor("mine", "declared", json!({ "keep": 0.5 })),
                ["'mine' (declared)", "invalid parameter", "'keep'"],
            ),
            (
                descriptor("mine", "other", json!({ "modell": "big" })),
                ["'mine' (other)", "invalid parameter", "'modell'"],
            ),
            (reference("ref", "shared"), ["'ref' (ref)", "'within' (declared)", "'keep'"]),
        ] {
            let config = ComponentConfig { component_nodes: vec![node] };
            let built_from =
                builder.build(&config, ASKED, &test_context()).await.expect_err("not taken");
            let written = builder
                .require_acceptable(&config, ASKED, &SecurityContext::default())
                .await
                .expect_err("not written either");
            for error in [built_from, written] {
                let message = error.to_string();
                assert!(named.iter().all(|name| message.contains(name)), "{message}");
            }
        }
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing is built");
    }

    /// What its kind finds wrong of the values it is given (`Params::check`) is refused as a
    /// parameter it does not take is: before anything is built, and before a request writes it.
    #[tokio::test]
    async fn a_value_its_kind_finds_wrong_is_refused_before_anything_is_built() {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct BoundedParams {
            #[serde(default)]
            limit: u32,
        }
        impl Params for BoundedParams {
            fn check(&self) -> FactoryResult<()> {
                if self.limit == 0 {
                    return Err(FactoryError::InvalidParams(
                        "parameter 'limit' must be at least 1".to_string(),
                    ));
                }
                Ok(())
            }
        }
        let (mut registry, built) = choices();
        let counted = Arc::clone(&built);
        registry
            .register(
                ComponentKind::new("bounded").params::<BoundedParams>().provides::<dyn Choice>(),
                move |descriptor, _| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn Choice>(Arc::new(Name(descriptor.id.clone())));
                    Ok(facets)
                },
            )
            .expect("registered once");
        let builder = builder_of(registry);
        let config = ComponentConfig {
            component_nodes: vec![descriptor("mine", "bounded", json!({ "limit": 0 }))],
        };
        for refused in [
            builder
                .build(&config, ASKED, &test_context())
                .await
                .map(|_| ())
                .expect_err("not built"),
            builder
                .require_acceptable(&config, ASKED, &SecurityContext::default())
                .await
                .expect_err("not written"),
        ] {
            let message = refused.to_string();
            assert!(
                message.contains("'mine' (bounded)") && message.contains("'limit' must be"),
                "{message}"
            );
        }
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing is built");
    }

    /// A builder of `part`, providing `Named` and counting how often it is
    /// built; `stray`, providing `Other`; `picky`, providing `Named` and
    /// needing `Choice`; and the single `Choice`, whose default kind
    /// `choosing` needs `Other`, and `other`, which needs nothing.
    fn needing() -> (Arc<ComponentBuilder>, Arc<AtomicUsize>) {
        let mut registry = ComponentRegistry::default();
        let built = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&built);
        let choice = |id: &str| {
            ComponentFacets::empty().with(Arc::new(Name(id.to_string())) as Arc<dyn Choice>)
        };
        registry
            .register(ComponentKind::new("part").provides::<dyn Named>(), move |descriptor, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(named(&descriptor.id))
            })
            .expect("registered once");
        registry
            .register(ComponentKind::new("stray").provides::<dyn Other>(), |descriptor, _| {
                Ok(ComponentFacets::empty()
                    .with(Arc::new(Name(descriptor.id.clone())) as Arc<dyn Other>))
            })
            .expect("registered once");
        registry
            .register_async(
                ComponentKind::new("picky").provides::<dyn Named>().needs::<dyn Choice>(),
                |descriptor, context| async move {
                    context.one::<dyn Choice>().await?;
                    Ok(named(&descriptor.id))
                },
            )
            .expect("registered once");
        registry
            .register_async(
                ComponentKind::new("choosing").provides::<dyn Choice>().needs::<dyn Other>(),
                move |descriptor, context| async move {
                    context.all::<dyn Other>().await?;
                    Ok(choice(&descriptor.id))
                },
            )
            .expect("registered once");
        registry
            .register(ComponentKind::new("other").provides::<dyn Choice>(), move |descriptor, _| {
                Ok(choice(&descriptor.id))
            })
            .expect("registered once");
        registry.single::<dyn Choice>(Some("choosing")).expect("registered once");
        (builder_of(registry), built)
    }

    /// A component that provides nothing its owner asks for, nor anything
    /// a component it asks for needs, is refused before anything is built
    /// (issue 337) - named by the entry that brings it, a `ref` too.
    #[tokio::test]
    async fn a_component_nobody_asks_for_is_refused_before_anything_is_built() {
        let (builder, built) = needing();
        let error = builder
            .build(&make_components(&[("a", "part"), ("tracker", "stray")]), NAMED, &test_context())
            .await
            .expect_err("nobody asks for Other");
        assert!(
            matches!(&error, ComponentError::Build { component, .. } if component == "tracker"),
            "{error}"
        );
        assert!(
            error
                .to_string()
                .contains("it provides Other, which nothing asks for where it is configured"),
            "{error}"
        );
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing is built");

        let store = store_with(&[("shared", &[("tracker", "stray")])]).await;
        let mut through_ref = ComponentRegistry::default();
        through_ref
            .register(ComponentKind::new("stray").provides::<dyn Other>(), |_, _| {
                unreachable!("refused before it is built")
            })
            .expect("registered once");
        let error = builder_with(through_ref, store)
            .build(
                &ComponentConfig { component_nodes: vec![reference("tools", "shared")] },
                NAMED,
                &test_context(),
            )
            .await
            .expect_err("nobody asks for Other");
        assert!(
            matches!(&error, ComponentError::Build { component, .. } if component == "tools"),
            "the ref: {error}"
        );
        assert!(
            error.to_string().contains("component 'tracker' (stray) cannot be built")
                && error.to_string().contains("it provides Other"),
            "{error}"
        );
    }

    /// What a component needs is accepted in turn - from the configuration,
    /// or as the default of a single none provides, with what that needs.
    #[tokio::test]
    async fn what_an_accepted_component_needs_is_accepted_in_turn() {
        let (builder, _) = needing();
        let refused =
            builder.build(&make_components(&[("mine", "other")]), NAMED, &test_context()).await;
        assert!(refused.is_err(), "nobody asks for Choice");

        let container = builder
            .build(
                &make_components(&[("picky", "picky"), ("mine", "other")]),
                NAMED,
                &test_context(),
            )
            .await
            .expect("picky needs Choice");
        assert_eq!(container.get_all::<dyn Named>().unwrap().len(), 1);

        builder
            .build(
                &make_components(&[("picky", "picky"), ("stray", "stray")]),
                NAMED,
                &test_context(),
            )
            .await
            .expect("the default of Choice needs Other");
        let error = builder
            .build(
                &make_components(&[("picky", "picky"), ("mine", "other"), ("stray", "stray")]),
                NAMED,
                &test_context(),
            )
            .await
            .expect_err("the configured Choice needs no Other");
        assert!(
            matches!(&error, ComponentError::Build { component, .. } if component == "stray"),
            "{error}"
        );
    }

    /// A component that builds on a default (issue 445) is the default's kind, with the default's
    /// params and its own over them - each of its own replacing the default's of its name whole -
    /// and its own id and fail policy.
    #[tokio::test]
    async fn a_component_built_on_a_default_is_the_default_with_its_own_params_over_the_defaults() {
        let (mut registry, built) = choices();
        registry
            .set_defaults(&ComponentConfig {
                component_nodes: vec![descriptor(
                    "model",
                    "other",
                    json!({ "model": "big", "endpoint": { "url": "http://gpu", "auth": "token" } }),
                )],
            })
            .unwrap();
        let builder = builder_of(registry);
        let mine = ComponentDescriptor {
            fail_policy: ComponentFailPolicy::FailClosed,
            ..on_default(
                "mine",
                "model",
                json!({ "endpoint": { "url": "http://elsewhere" }, "prompt_texts": "gemma4" }),
            )
        };
        let container = builder
            .build(&ComponentConfig { component_nodes: vec![mine] }, ASKED, &test_context())
            .await
            .unwrap();

        assert_eq!(
            container.one::<dyn Choice>().await.unwrap().id,
            "mine",
            "in place of the default"
        );
        assert_eq!(built.load(Ordering::SeqCst), 0, "the declared default is not built");
        let [resolved] = container.components().component_nodes.try_into().unwrap();
        assert_eq!(
            (resolved.id.as_str(), resolved.kind.as_str()),
            ("mine", "other"),
            "built as the default's kind"
        );
        assert_eq!(
            resolved.params,
            json!({
                "model": "big",
                "endpoint": { "url": "http://elsewhere" },
                "prompt_texts": "gemma4",
            }),
            "no auth beside the endpoint given"
        );
        assert_eq!(resolved.fail_policy, ComponentFailPolicy::FailClosed, "its own");
        assert_eq!(
            builder.registry().kind_of::<dyn Choice>(&container.components()).as_deref(),
            Some("other")
        );
        assert_eq!(
            builder
                .registry()
                .kind_of::<dyn Choice>(&ComponentConfig {
                    component_nodes: vec![on_default("mine", "model", json!(null))]
                })
                .as_deref(),
            Some("other"),
            "told without building it"
        );
    }

    #[tokio::test]
    async fn a_component_built_on_a_default_that_cannot_be_had_is_refused_naming_it() {
        let (mut registry, _) = choices();
        registry.set_defaults(&make_components(&[("model", "other")])).unwrap();
        let builder = builder_of(registry);
        for (params, expected) in [
            (json!({ "id": "missing" }), "there is no component default 'missing'"),
            (json!({ "id": "model", "parms": {} }), "unknown field `parms`"),
            (json!({ "id": "model", "params": { "modell": "big" } }), "invalid parameter 'modell'"),
        ] {
            let config = ComponentConfig {
                component_nodes: vec![descriptor("mine", COMPONENT_DEFAULT_KIND, params)],
            };
            let error = builder.build(&config, ASKED, &test_context()).await.expect_err(expected);
            assert!(
                matches!(&error, ComponentError::Build { component, .. } if component == "mine"),
                "{error}"
            );
            assert!(error.to_string().contains(expected), "{error}");
        }
        let (mut registry, _) = choices();
        registry.set_defaults(&make_components(&[("model", "other")])).unwrap();
        let error = builder_of(registry)
            .build(
                &ComponentConfig {
                    component_nodes: vec![on_default("mine", "model", json!("big"))],
                },
                ASKED,
                &test_context(),
            )
            .await
            .expect_err("params no object");
        assert!(
            error
                .to_string()
                .contains("the params given over component default 'model' are no object"),
            "{error}"
        );
    }

    /// The default is found among the configuration's first, then the container's own; within a
    /// bundle as where it is written.
    #[tokio::test]
    async fn a_component_builds_on_the_configuration_s_default_and_within_a_ref_as_well() {
        let store = EntityStores::open(&Persistence::in_memory(Policies::permitting_all()))
            .unwrap()
            .component_bundles;
        let mut shared = bundle(
            "shared",
            ComponentConfig { component_nodes: vec![on_default("listed", "model", json!(null))] },
        );
        store.create(&SecurityContext::default(), &mut shared).await.unwrap();
        let (choices, _) = choices();
        let mut registry = choices;
        registry.set_defaults(&make_components(&[("model", "other")])).unwrap();
        let builder = builder_with(registry, store);
        let kinds = |container: &ComponentContainer| {
            container
                .components()
                .component_nodes
                .into_iter()
                .map(|node| (node.id, node.kind))
                .collect::<Vec<_>>()
        };

        let on = |id: &str| ComponentConfig {
            component_nodes: vec![on_default("mine", id, json!(null))],
        };
        let configured = builder
            .build_with_defaults(
                &on("model"),
                &make_components(&[("model", "declared")]),
                ASKED,
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(
            kinds(&configured),
            [("mine".to_string(), "other".to_string())],
            "the configuration's first"
        );
        let own = builder
            .build_with_defaults(
                &on("its_own"),
                &make_components(&[("its_own", "declared")]),
                ASKED,
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(
            kinds(&own),
            [("mine".to_string(), "declared".to_string())],
            "the container's own"
        );
        let listed = builder
            .build(
                &ComponentConfig { component_nodes: vec![reference("ref", "shared")] },
                ASKED,
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(
            kinds(&listed),
            [("listed".to_string(), "other".to_string())],
            "the configuration's"
        );
    }

    /// What a kind that reaches a remote side is configured with: where it reaches it, under a name
    /// of its own - its kind extracts it (`ComponentKind::extracts`).
    #[derive(Deserialize)]
    struct Reaching {
        server: RemoteEndpoint,
    }

    impl Params for Reaching {}

    /// Issue 310: whoever writes a configuration, and the owner it is built for, may use the
    /// credential of each component that reaches a remote side and send it there - asked before
    /// anything is built, without reading it.
    #[tokio::test]
    async fn a_credential_that_may_not_be_used_or_sent_there_is_refused_before_anything_is_built() {
        let secrets = Arc::new(SecretManager::of_test_vaults(Arc::new(OwnershipPolicy::new())));
        let mut registry = ComponentRegistry::default();
        let built = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&built);
        registry
            .register(
                ComponentKind::new("reaching")
                    .extracts(|params: &Reaching| vec![&params.server])
                    .provides::<dyn Marker>(),
                move |_, _| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn Marker>(Arc::new(MarkerImpl));
                    Ok(facets)
                },
            )
            .expect("registered once");
        let builder =
            Arc::new(ComponentBuilder::new(Arc::new(registry), store_with(&[]).await, secrets));
        let reaching = |url: &str, secret: &str| {
            let auth = json!({ "type": "bearer", "secret": secret });
            let params = json!({ "server": { "url": url, "auth": auth } });
            ComponentConfig { component_nodes: vec![descriptor("remote", "reaching", params)] }
        };
        let alice = SecurityContext::new(ActorId::User(UserId::new()));
        let refused = |result: ComponentResult<()>| match result {
            Ok(()) => None,
            Err(ComponentError::Build { cause, .. }) => match *cause {
                ComponentError::Failed(cause) => match cause.downcast_ref::<SecretError>() {
                    Some(SecretError::PermissionDenied { .. }) => Some("not hers"),
                    Some(SecretError::NotSentTo { .. }) => Some("not sent there"),
                    Some(SecretError::UnknownVault(_)) => Some("no such vault"),
                    _ => panic!("refused otherwise: {cause}"),
                },
                other => panic!("refused otherwise: {other}"),
            },
            Err(other) => panic!("refused otherwise: {other}"),
        };
        let written = |config: ComponentConfig, context: SecurityContext| {
            let builder = Arc::clone(&builder);
            async move { refused(builder.require_acceptable(&config, ASKED, &context).await) }
        };
        let remote = "https://remote.example/a2a";
        assert_eq!(written(reaching(remote, "test/TOKEN"), alice.clone()).await, None);
        assert_eq!(
            written(reaching(remote, "withheld/TOKEN"), alice.clone()).await,
            Some("not hers")
        );
        assert_eq!(
            written(reaching(remote, "bound/TOKEN"), alice.clone()).await,
            Some("not sent there")
        );
        let bound = "https://bound.example/a2a";
        assert_eq!(written(reaching(bound, "bound/TOKEN"), alice.clone()).await, None);
        assert_eq!(
            written(reaching(remote, "nope/TOKEN"), alice.clone()).await,
            Some("no such vault")
        );
        let system = SecurityContext::system();
        assert_eq!(written(reaching(remote, "withheld/TOKEN"), system).await, None, "the system's");

        let context = BuildContext::new(alice, Services::empty());
        let withheld = reaching(remote, "withheld/TOKEN");
        let building = builder.build(&withheld, ASKED, &context).await.map(drop);
        assert_eq!(refused(building), Some("not hers"), "in the owner's name, as it is built");
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing built");
    }
}
