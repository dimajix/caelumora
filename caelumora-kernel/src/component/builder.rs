//! The builder of the components of a configuration (`ComponentBuilder`): it plans them with the
//! bundles of its store and checks their credentials before it builds them as a graph.
//!
//! The plan (`Plan`) resolves the entries and checks them against the registered kinds; the
//! builder gives it the bundles a `ref` names (`StoredBundles`), found in someone's name, and asks
//! the secrets whether the credentials of the components planned may be used there.

use super::BuildContext;
use async_trait::async_trait;
use caelumora_api::component::{ComponentContainer, ComponentError, ComponentResult};
use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
use caelumora_domain::remote::RemoteEndpoint;
use caelumora_domain::scope::Scope;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_factory::component::{Bundles, ComponentRegistry, Graph, Plan, Planned};
use caelumora_secrets::SecretManager;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use serde::Deserialize;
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
        let plan = self.plan(config, defaults, asked, &context.acting.context()).await?;
        // Credentials its owner may not use, or not send where they go, are refused before
        // anything reads them (issue 310).
        self.require_usable(plan.planned(), &context.acting.context()).await?;
        Graph::build(&context.services, plan).await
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
        let plan = self.plan(config, &ComponentConfig::default(), asked, context).await?;
        self.require_usable(plan.planned(), context).await
    }

    /// The plan of `config` against the registry, for an owner that asks for the facets `asked`,
    /// with the defaults `defaults` after the configuration's, its `ref`s resolved in the name
    /// `context`.
    ///
    /// # Errors
    /// As `Plan::new`, and as `StoredBundles::bundle_for`.
    async fn plan(
        &self,
        config: &ComponentConfig,
        defaults: &ComponentConfig,
        asked: &[TypeKey],
        context: &SecurityContext,
    ) -> ComponentResult<Plan> {
        let bundles = StoredBundles { store: self.bundles.as_ref(), context };
        Plan::new(&self.registry, config, defaults, asked, &bundles).await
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
            // A kind that is not registered, and params it does not take, were refused as it was
            // planned (`Plan::new`).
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
}

/// The bundles kept in the store, found in the name `context`.
struct StoredBundles<'a> {
    store: &'a dyn EntityStore<ComponentBundle>,
    context: &'a SecurityContext,
}

#[async_trait]
impl Bundles for StoredBundles<'_> {
    /// The components of the bundle the `ref` `reference` names, by its name in exactly its scope
    /// (`BundleRef`), found fresh on every call in the name `context` of whichever graph is
    /// referencing it. This ensures things like secret resolution run under the actual caller's
    /// name rather than a synthetic one, at the cost of not sharing a single instance across
    /// references (e.g. an `mcp_server` of a bundle re-runs discovery for every personality that
    /// references it).
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if the params of `reference` are no `BundleRef`;
    /// `ComponentError::Bundle` if the bundle cannot be read in the name `context`: it is gone, not
    /// its to read, or its store failed.
    async fn bundle_for(
        &self,
        reference: &ComponentDescriptor,
    ) -> ComponentResult<ComponentConfig> {
        let target: BundleRef = serde_json::from_value(reference.params.clone())
            .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
        let name = ScopedName { name: target.name, scope: target.scope };
        let bundle = self.store.find_by_name(self.context, &name).await;
        let bundle = bundle.map_err(|cause| ComponentError::Bundle {
            name: name.to_string(),
            cause: Box::new(cause),
        })?;
        Ok(bundle.components)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use crate::component::BUNDLE_REF_KIND;
    use async_trait::async_trait;
    use caelumora_api::component::{
        ComponentFacets, ComponentKind, FactoryError, FactoryResult, Params, Services,
    };
    use caelumora_api::error::component_unavailable;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::component::testing::{make_bundle, make_components};
    use caelumora_domain::component::ComponentBundleId;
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

    /// A kind's own defaults reach the plan: the container builds its own default of a single in
    /// place of the kind the single was declared with.
    #[tokio::test]
    async fn a_container_is_built_with_the_defaults_it_is_given() {
        let (registry, built_declared) = choices();
        let builder = builder_of(registry);
        let its_own = make_components(&[("its_own", "other")]);

        let container = builder
            .build_with_defaults(&make_components(&[]), &its_own, ASKED, &test_context())
            .await
            .expect("built with its own default");

        let chosen = container.one::<dyn Choice>().await.expect("the default of Choice");
        assert_eq!(chosen.id, "its_own", "its own default, not the kind declared");
        assert_eq!(built_declared.load(Ordering::SeqCst), 0, "the kind declared is not built");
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
