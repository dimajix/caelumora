//! The plan of a configuration's components (`ComponentPlan`): its entries resolved and checked
//! against the kinds of a registry, before anything is built.
//!
//! A `ref` stands for the components of the bundle it names, which the plan is given by whoever
//! keeps the bundles (`Bundles`).

use super::{
    ComponentConfig, ComponentDescriptor, ComponentError, ComponentKind, ComponentRegistry,
    ComponentResult, BUNDLE_REF_KIND, COMPONENT_DEFAULT_KIND,
};
use crate::type_map::TypeKey;
use async_trait::async_trait;
use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Where the component bundles that `ref`s name come from.
#[async_trait]
pub trait Bundles: Send + Sync {
    /// The components of the bundle the `ref` `reference` names, in their order.
    ///
    /// # Errors
    /// Why the bundle cannot be had.
    async fn bundle_for(&self, reference: &ComponentDescriptor)
        -> ComponentResult<ComponentConfig>;
}

/// A component of a plan: its descriptor, `ref`s resolved, the facets its kind provides, and the
/// `ref` that brought it, if one did.
#[derive(Debug)]
pub struct Planned {
    pub descriptor: ComponentDescriptor,
    pub provides: Vec<TypeKey>,
    brought_by: Option<ComponentDescriptor>,
}

impl Planned {
    /// `cause`, as what went wrong with the component, wrapped with it and with the `ref` that
    /// brought it, if one did, so that the entry of the configuration it came from is named.
    pub fn wrapped(&self, cause: ComponentError) -> ComponentError {
        let failed = ComponentError::of_component(&self.descriptor, cause);
        match &self.brought_by {
            Some(reference) => ComponentError::of_component(reference, failed),
            None => failed,
        }
    }
}

/// A configuration planned against the kinds of a registry and checked; nothing is built yet.
#[derive(Debug)]
pub struct ComponentPlan {
    /// The registry it is planned against, whose kinds build it.
    registry: Arc<ComponentRegistry>,
    planned: Vec<Planned>,
    /// The defaults of singles for this plan alone, after the configuration's.
    own_defaults: HashMap<TypeId, ComponentDescriptor>,
    /// The facets its owner asks for.
    asked: Vec<TypeKey>,
}

impl ComponentPlan {
    /// The plan of `config` against the kinds of `registry`, for an owner that asks for the facets
    /// `asked` and no other, with the components of `defaults` as the defaults of the singles they
    /// provide, after the configuration's.
    ///
    /// An entry stands for itself. One of kind `default` stands for the default it builds on
    /// (`ComponentRegistry::on_default`), one of kind `ref` for the components of the bundle it
    /// names (`Bundles::bundle_for`), in their order, each built on its default as the entry would
    /// be. The params of every component planned are those its kind takes, and every one provides
    /// a facet of the closure of `asked`.
    ///
    /// # Errors
    /// In this order:
    ///
    /// - as `ComponentRegistry::set_defaults` for `defaults`;
    /// - `ComponentError::DuplicateId` if two entries of `config` share an id, or two of the
    ///   components they stand for do, wrapped with the `ref` that brings the second;
    /// - what `bundles` reports, and `ComponentError::InvalidConfig` for a bundle that includes a
    ///   `ref`, wrapped with the `ref` that names the bundle;
    /// - `ComponentError::UnsupportedKind` for a kind that is not registered, wrapped with its
    ///   entry;
    /// - `ComponentError::InvalidConfig` if two components provide a facet of which there is one;
    /// - `ComponentError::InvalidConfig` for params a kind does not take or finds wrong, and for a
    ///   component that provides no facet of the closure of `asked`, each wrapped with the
    ///   component and the `ref` that brings it (`Planned::wrapped`).
    pub async fn new(
        registry: &Arc<ComponentRegistry>,
        config: &ComponentConfig,
        defaults: &ComponentConfig,
        asked: &[TypeKey],
        bundles: &dyn Bundles,
    ) -> ComponentResult<Self> {
        let own_defaults = registry.defaults_of(defaults)?;
        let planned = planned(registry, config, &own_defaults, bundles).await?;
        let registry = Arc::clone(registry);
        let plan = Self { registry, planned, own_defaults, asked: asked.to_vec() };
        // Refused before anything is built: params a kind does not take or finds wrong, and what
        // nobody asks for, which would read its owner's secrets for nothing.
        plan.require_params()?;
        plan.require_asked()?;
        Ok(plan)
    }

    /// The registry it is planned against, whose kinds build it.
    pub fn registry(&self) -> &ComponentRegistry {
        &self.registry
    }

    /// The components planned, in the order of the configuration.
    pub fn planned(&self) -> &[Planned] {
        &self.planned
    }

    /// The default of the single `facet` for this plan: the configuration's, or else its own, or
    /// else the kind the single was declared with (`ComponentRegistry::default_for`).
    pub fn default_for(&self, facet: TypeId) -> Option<ComponentDescriptor> {
        self.registry.default_for(facet, &self.own_defaults)
    }

    /// The facets its owner asks for.
    pub fn asked(&self) -> &[TypeKey] {
        &self.asked
    }

    /// Whether the params of every component planned are those its kind takes
    /// (`ComponentKind::params`), with values it finds right (`Params::check`).
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` for the first whose params are not, and
    /// `ComponentError::UnsupportedKind` for one whose kind is not registered, each wrapped with
    /// the component and the `ref` that brings it (`Planned::wrapped`).
    fn require_params(&self) -> ComponentResult<()> {
        for component in &self.planned {
            let descriptor = &component.descriptor;
            let checked = match self.registry.kind(&descriptor.kind) {
                Some(kind) => kind.check_params(&descriptor.params),
                None => Err(ComponentError::UnsupportedKind(descriptor.kind.clone())),
            };
            checked.map_err(|cause| component.wrapped(cause))?;
        }
        Ok(())
    }

    /// Whether every component planned provides a facet of the closure of the facets asked for
    /// (`closure`): one that provides none would be built for nothing, reading its owner's secrets.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig`, wrapped with the component and the `ref` that brings it
    /// (`Planned::wrapped`), for the first that provides none.
    fn require_asked(&self) -> ComponentResult<()> {
        let closure = self.closure();
        match self
            .planned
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

    /// The facets the components planned may be asked for: those asked for, and whatever the
    /// components that provide one of them need in turn, until nothing is added. Of a single no
    /// component planned provides, its default is the one that provides it.
    fn closure(&self) -> Vec<TypeKey> {
        let mut closure = self.asked.clone();
        let mut next = 0;
        while let Some(facet) = closure.get(next).copied() {
            next += 1;
            let mut kinds: Vec<String> = self
                .planned
                .iter()
                .filter(|p| p.provides.iter().any(|f| f.id == facet.id))
                .map(|p| p.descriptor.kind.clone())
                .collect();
            if kinds.is_empty() {
                kinds.extend(self.default_for(facet.id).map(|descriptor| descriptor.kind));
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
}

/// The components of `config`, each entry resolved (`resolved`), with the facets their kinds
/// provide. Their ids, their kinds and the singles are checked; nothing is built.
///
/// # Errors
/// As `ComponentPlan::new` before the params.
async fn planned(
    registry: &ComponentRegistry,
    config: &ComponentConfig,
    own_defaults: &HashMap<TypeId, ComponentDescriptor>,
    bundles: &dyn Bundles,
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
        for descriptor in resolved(registry, node, own_defaults, bundles)
            .await
            .map_err(|cause| ComponentError::of_component(node, cause))?
        {
            if let Some(earlier) = ids.insert(descriptor.id.clone(), node) {
                // Two plain entries of one id are caught above: at least one of the two is a ref,
                // and it is named.
                let entry = if node.kind == BUNDLE_REF_KIND { node } else { earlier };
                return Err(ComponentError::of_component(
                    entry,
                    ComponentError::DuplicateId(descriptor.id),
                ));
            }
            let provides = registry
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
    for single in registry.singles() {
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

/// What the entry `node` stands for: itself, or the default it builds on if it is of kind
/// `default` (`ComponentRegistry::on_default`). An entry of kind `ref` stands for the components
/// of the bundle it names (`Bundles::bundle_for`), in their order, each built on its default as
/// `node` would be. A bundle includes no `ref`, so that what a `ref` stands for is one list, not
/// a tree.
///
/// # Errors
/// As `ComponentRegistry::on_default`, and as `Bundles::bundle_for`;
/// `ComponentError::InvalidConfig` if the bundle includes a `ref`; what building a component of
/// the bundle on its default reports, wrapped with it.
async fn resolved(
    registry: &ComponentRegistry,
    node: &ComponentDescriptor,
    own_defaults: &HashMap<TypeId, ComponentDescriptor>,
    bundles: &dyn Bundles,
) -> ComponentResult<Vec<ComponentDescriptor>> {
    if node.kind == COMPONENT_DEFAULT_KIND {
        return Ok(vec![registry.on_default(node, own_defaults)?]);
    }
    if node.kind != BUNDLE_REF_KIND {
        return Ok(vec![node.clone()]);
    }
    let bundle = bundles.bundle_for(node).await?;
    if let Some(inner) = bundle.component_nodes.iter().find(|inner| inner.kind == BUNDLE_REF_KIND) {
        return Err(ComponentError::InvalidConfig(format!(
            "a component bundle cannot include a ref ('{}')",
            inner.id
        )));
    }
    bundle
        .component_nodes
        .into_iter()
        .map(|inner| match inner.kind.as_str() {
            COMPONENT_DEFAULT_KIND => registry
                .on_default(&inner, own_defaults)
                .map_err(|cause| ComponentError::of_component(&inner, cause)),
            _ => Ok(inner),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use crate::component::{ComponentContainer, ComponentFacets, ComponentFailPolicy};
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// The graph of `config` of the kinds of `registry`, planned with the bundles `bundles`, for an
    /// owner that asks for `asked`, with no defaults of its own.
    async fn built(
        registry: &Arc<ComponentRegistry>,
        config: &ComponentConfig,
        asked: &[TypeKey],
        bundles: &BundlesByName,
    ) -> ComponentResult<ComponentContainer> {
        graph_with(registry, config, &ComponentConfig::default(), asked, bundles).await
    }

    /// The bundles `bundles`, each a name and its components, an id and its kind.
    fn kept(bundles: &[(&str, &[(&str, &str)])]) -> BundlesByName {
        let kept = bundles.iter().map(|(name, nodes)| (name.to_string(), make_components(nodes)));
        BundlesByName(kept.collect())
    }

    /// A registry of the kind `named`, whose components are named by their id.
    fn of_named() -> Arc<ComponentRegistry> {
        let mut registry = ComponentRegistry::default();
        registry
            .register(ComponentKind::new("named").provides::<dyn Named>(), |node, _| {
                Ok(named(&node.id))
            })
            .expect("registered once");
        Arc::new(registry)
    }

    /// A bundle that includes a `ref` is refused, naming the `ref` that names the bundle and the
    /// one within it, whatever keeps the bundles.
    #[tokio::test]
    async fn a_bundle_cannot_include_a_ref() {
        let within = [descriptor("plain", "named", json!(null)), reference("inner", "b")];
        let nested = ComponentConfig { component_nodes: within.to_vec() };
        let bundles = BundlesByName(HashMap::from([("a".to_string(), nested)]));
        let config = ComponentConfig { component_nodes: vec![reference("ref-a", "a")] };

        let error = built(&of_named(), &config, ASKED, &bundles).await.unwrap_err();

        assert!(
            matches!(
                causes(&error)[..],
                [ComponentError::Build { .. }, ComponentError::InvalidConfig(_)]
            ),
            "{error}"
        );
        let message = error.to_string();
        assert!(message.contains("'ref-a'"), "names the ref of the bundle: {message}");
        assert!(message.contains("'inner'"), "names the ref within: {message}");
    }

    #[tokio::test]
    async fn a_component_brought_twice_through_a_ref_is_refused_with_the_ref_named() {
        let bundles = kept(&[
            ("basics", &[("stop", "named"), ("notes", "named")]),
            ("more", &[("notes", "named")]),
        ]);
        let registry = of_named();
        let notes = || descriptor("notes", "named", json!(null));

        for (nodes, named) in [
            (vec![reference("basics", "basics"), notes()], "basics"),
            (vec![notes(), reference("basics", "basics")], "basics"),
            (vec![reference("basics", "basics"), reference("more", "more")], "more"),
            (vec![reference("basics", "basics"), reference("again", "basics")], "again"),
        ] {
            let config = ComponentConfig { component_nodes: nodes };
            let error = built(&registry, &config, ASKED, &bundles).await.unwrap_err();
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

    /// Two components of a configuration that provide a single are refused, naming both.
    #[tokio::test]
    async fn two_components_that_provide_a_single_are_refused() {
        let (registry, _) = choices();
        let two = make_components(&[("mine", "other"), ("yours", "other")]);

        let message = built(&Arc::new(registry), &two, ASKED, &BundlesByName::default())
            .await
            .expect_err("there is one")
            .to_string();

        assert!(message.contains("'mine' and 'yours' both provide Choice"), "{message}");
    }

    /// A registry of `part`, providing `Named` and counting how often it is built; `stray`,
    /// providing `Other`; `picky`, providing `Named` and needing `Choice`; and the single `Choice`,
    /// whose default kind `choosing` needs `Other`, and `other`, which needs nothing.
    fn needing() -> (Arc<ComponentRegistry>, Arc<AtomicUsize>) {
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
        (Arc::new(registry), built)
    }

    /// A component that provides nothing its owner asks for, nor anything a component it asks for
    /// needs, is refused before anything is built - named by the entry that brings it, a `ref` too.
    #[tokio::test]
    async fn a_component_nobody_asks_for_is_refused_before_anything_is_built() {
        let (registry, built_parts) = needing();
        let none = BundlesByName::default();
        let error = built(
            &registry,
            &make_components(&[("a", "part"), ("tracker", "stray")]),
            NAMED,
            &none,
        )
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
        assert_eq!(built_parts.load(Ordering::SeqCst), 0, "nothing is built");

        let bundles = kept(&[("shared", &[("tracker", "stray")])]);
        let mut through_ref = ComponentRegistry::default();
        through_ref
            .register(ComponentKind::new("stray").provides::<dyn Other>(), |_, _| {
                unreachable!("refused before it is built")
            })
            .expect("registered once");
        let config = ComponentConfig { component_nodes: vec![reference("tools", "shared")] };
        let error = built(&Arc::new(through_ref), &config, NAMED, &bundles)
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

    /// What a component needs is accepted in turn - from the configuration, or as the default of a
    /// single none provides, with what that needs.
    #[tokio::test]
    async fn what_an_accepted_component_needs_is_accepted_in_turn() {
        let (registry, _) = needing();
        let none = BundlesByName::default();
        let refused = built(&registry, &make_components(&[("mine", "other")]), NAMED, &none).await;
        assert!(refused.is_err(), "nobody asks for Choice");

        let picky_mine = make_components(&[("picky", "picky"), ("mine", "other")]);
        let container =
            built(&registry, &picky_mine, NAMED, &none).await.expect("picky needs Choice");
        assert_eq!(container.get_all::<dyn Named>().unwrap().len(), 1);

        let picky_stray = make_components(&[("picky", "picky"), ("stray", "stray")]);
        built(&registry, &picky_stray, NAMED, &none)
            .await
            .expect("the default of Choice needs Other");
        let all = make_components(&[("picky", "picky"), ("mine", "other"), ("stray", "stray")]);
        let error = built(&registry, &all, NAMED, &none)
            .await
            .expect_err("the configured Choice needs no Other");
        assert!(
            matches!(&error, ComponentError::Build { component, .. } if component == "stray"),
            "{error}"
        );
    }

    /// A component that builds on a default is the default's kind, with the default's params and
    /// its own over them - each of its own replacing the default's of its name whole - and its own
    /// id and fail policy.
    #[tokio::test]
    async fn a_component_built_on_a_default_is_the_default_with_its_own_params_over_the_defaults() {
        let (mut registry, built_declared) = choices();
        registry
            .set_defaults(&ComponentConfig {
                component_nodes: vec![descriptor(
                    "model",
                    "other",
                    json!({ "model": "big", "endpoint": { "url": "http://gpu", "auth": "token" } }),
                )],
            })
            .unwrap();
        let registry = Arc::new(registry);
        let mine = ComponentDescriptor {
            fail_policy: ComponentFailPolicy::FailClosed,
            ..on_default(
                "mine",
                "model",
                json!({ "endpoint": { "url": "http://elsewhere" }, "prompt_texts": "gemma4" }),
            )
        };
        let config = ComponentConfig { component_nodes: vec![mine] };
        let container = built(&registry, &config, ASKED, &BundlesByName::default()).await.unwrap();

        assert_eq!(
            container.one::<dyn Choice>().await.unwrap().id,
            "mine",
            "in place of the default"
        );
        assert_eq!(built_declared.load(Ordering::SeqCst), 0, "the declared default is not built");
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
            registry.kind_of::<dyn Choice>(&container.components()).as_deref(),
            Some("other")
        );
        assert_eq!(
            registry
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
        let configured = || {
            let (mut registry, _) = choices();
            registry.set_defaults(&make_components(&[("model", "other")])).unwrap();
            Arc::new(registry)
        };
        let registry = configured();
        let none = BundlesByName::default();
        for (params, expected) in [
            (json!({ "id": "missing" }), "there is no component default 'missing'"),
            (json!({ "id": "model", "parms": {} }), "unknown field `parms`"),
            (json!({ "id": "model", "params": { "modell": "big" } }), "invalid parameter 'modell'"),
        ] {
            let config = ComponentConfig {
                component_nodes: vec![descriptor("mine", COMPONENT_DEFAULT_KIND, params)],
            };
            let error = built(&registry, &config, ASKED, &none).await.expect_err(expected);
            assert!(
                matches!(&error, ComponentError::Build { component, .. } if component == "mine"),
                "{error}"
            );
            assert!(error.to_string().contains(expected), "{error}");
        }
        let config =
            ComponentConfig { component_nodes: vec![on_default("mine", "model", json!("big"))] };
        let error =
            built(&configured(), &config, ASKED, &none).await.expect_err("params no object");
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
        let shared =
            ComponentConfig { component_nodes: vec![on_default("listed", "model", json!(null))] };
        let bundles = BundlesByName([("shared".to_string(), shared)].into());
        let (mut registry, _) = choices();
        registry.set_defaults(&make_components(&[("model", "other")])).unwrap();
        let registry = Arc::new(registry);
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
        let declared = |id: &str| make_components(&[(id, "declared")]);
        let configured =
            graph_with(&registry, &on("model"), &declared("model"), ASKED, &bundles).await.unwrap();
        assert_eq!(
            kinds(&configured),
            [("mine".to_string(), "other".to_string())],
            "the configuration's first"
        );
        let own = graph_with(&registry, &on("its_own"), &declared("its_own"), ASKED, &bundles)
            .await
            .unwrap();
        assert_eq!(
            kinds(&own),
            [("mine".to_string(), "declared".to_string())],
            "the container's own"
        );
        let config = ComponentConfig { component_nodes: vec![reference("ref", "shared")] };
        let listed = built(&registry, &config, ASKED, &bundles).await.unwrap();
        assert_eq!(
            kinds(&listed),
            [("listed".to_string(), "other".to_string())],
            "the configuration's"
        );
    }
}
