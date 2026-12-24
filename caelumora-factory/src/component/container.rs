//! The graph of a configuration's components (`Graph`): each component built when it is asked
//! for, the rest in the order of the configuration, and the defaults of the singles.

use super::{
    BuiltComponent, ComponentConfig, ComponentContainer, ComponentDescriptor, ComponentError,
    ComponentGraph, ComponentKind, ComponentRegistry, ComponentResult, Services,
};
use crate::type_map::TypeKey;
use async_trait::async_trait;
use futures::future::BoxFuture;
use std::any::TypeId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A component of a graph, as far as it has been built.
#[derive(Debug)]
enum State {
    Pending,
    Building,
    Built(Arc<BuiltComponent>),
}

/// A component of a graph to be built: its descriptor, `ref`s resolved, the
/// facets its kind provides, and the `ref` that brought it, if one did.
#[derive(Debug)]
pub struct Planned {
    pub descriptor: ComponentDescriptor,
    pub provides: Vec<TypeKey>,
    pub brought_by: Option<ComponentDescriptor>,
}

impl Planned {
    /// `cause`, as what went wrong with the component, wrapped with it and with the `ref` that
    /// brought it, if one did - so that the entry of the configuration it came from is named.
    pub fn wrapped(&self, cause: ComponentError) -> ComponentError {
        let failed = ComponentError::of_component(&self.descriptor, cause);
        match &self.brought_by {
            Some(reference) => ComponentError::of_component(reference, failed),
            None => failed,
        }
    }
}

/// A component graph, built on demand: each component when it is asked for,
/// the rest in the order of the configuration.
#[derive(Debug)]
pub struct Graph {
    registry: Arc<ComponentRegistry>,
    /// The services every component is given those of its kind uses of.
    services: Services,
    /// The facets its owner asks it for (`ComponentContainer::one`,
    /// `get_all`).
    asked: Vec<TypeKey>,
    planned: Vec<Planned>,
    states: Mutex<Vec<State>>,
    /// The defaults of singles for this graph alone, after the configuration's
    /// (`ComponentBuilder::build_with_defaults`).
    own_defaults: HashMap<TypeId, ComponentDescriptor>,
    /// The defaults built for singles no component of the graph provides,
    /// by their ids: a default that provides several singles is built once
    /// and serves all of them.
    defaults: Mutex<HashMap<String, State>>,
}

impl Graph {
    /// The container of `planned`, a configuration planned and checked, built with the factories
    /// of `registry`, each given of `services` those its kind uses, for an owner that asks it for
    /// the facets `asked`, with the defaults `own_defaults` after the configuration's: a
    /// component asked for by another first, the rest in the order of the configuration.
    ///
    /// # Errors
    /// Whatever building a component reports, wrapped with its id and kind.
    pub async fn build(
        registry: Arc<ComponentRegistry>,
        services: &Services,
        asked: &[TypeKey],
        planned: Vec<Planned>,
        own_defaults: HashMap<TypeId, ComponentDescriptor>,
    ) -> ComponentResult<ComponentContainer> {
        let graph = Arc::new(Graph {
            registry,
            services: services.clone(),
            asked: asked.to_vec(),
            states: Mutex::new(planned.iter().map(|_| State::Pending).collect()),
            planned,
            own_defaults,
            defaults: Mutex::new(HashMap::new()),
        });
        for index in 0..graph.planned.len() {
            graph.ensure(index, None).await?;
        }
        Ok(ComponentContainer::new(graph))
    }

    /// The planned component `index`, built if it is not yet. `asked` is who
    /// asked for which facet, for the message if it is being built.
    fn ensure(
        self: &Arc<Self>,
        index: usize,
        asked: Option<(&str, TypeKey)>,
    ) -> BoxFuture<'static, ComponentResult<Arc<BuiltComponent>>> {
        let graph = Arc::clone(self);
        let asked = asked.map(|(component, facet)| (component.to_string(), facet));
        Box::pin(async move {
            let planned = &graph.planned[index];
            {
                let mut states =
                    graph.states.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                match &states[index] {
                    State::Built(node) => return Ok(Arc::clone(node)),
                    State::Building => return Err(cycle(asked, &planned.descriptor.id)),
                    State::Pending => states[index] = State::Building,
                }
            }
            let node = graph.construct(&planned.descriptor, &planned.provides).await?;
            graph.states.lock().unwrap_or_else(|poisoned| poisoned.into_inner())[index] =
                State::Built(Arc::clone(&node));
            Ok(node)
        })
    }

    /// Builds `descriptor` with a context through which it reaches the rest
    /// of the graph, and checks that it provides exactly `provides`.
    async fn construct(
        self: &Arc<Self>,
        descriptor: &ComponentDescriptor,
        provides: &[TypeKey],
    ) -> ComponentResult<Arc<BuiltComponent>> {
        let failed = |cause| ComponentError::of_component(descriptor, cause);
        let facets = self
            .registry
            .dispatch(descriptor.clone(), &self.services, Arc::<Graph>::clone(self))
            .map_err(failed)?
            .await
            .map_err(failed)?;

        let mut declared: Vec<String> = provides.iter().map(TypeKey::name).collect();
        declared.sort_unstable();
        if facets.names() != declared {
            return Err(failed(ComponentError::InvalidConfig(format!(
                "provides [{}] instead of the declared [{}]",
                facets.names().join(", "),
                declared.join(", ")
            ))));
        }
        Ok(Arc::new(BuiltComponent {
            id: descriptor.id.clone(),
            fail_policy: descriptor.fail_policy,
            facets,
        }))
    }

    /// Every planned component that provides `facet`, except `asking` itself.
    async fn all(
        self: &Arc<Self>,
        facet: TypeKey,
        asking: Option<&str>,
    ) -> ComponentResult<Vec<Arc<BuiltComponent>>> {
        let mut found = Vec::new();
        for (index, planned) in self.planned.iter().enumerate() {
            if Some(planned.descriptor.id.as_str()) == asking
                || !planned.provides.iter().any(|f| f.id == facet.id)
            {
                continue;
            }
            found.push(self.ensure(index, asking.map(|component| (component, facet))).await?);
        }
        Ok(found)
    }

    /// The one component that provides the single `facet`: the planned one, or
    /// the default.
    async fn one(
        self: &Arc<Self>,
        facet: TypeKey,
        asking: Option<&str>,
    ) -> ComponentResult<Arc<BuiltComponent>> {
        if !self.registry.is_single(facet.id) {
            return Err(ComponentError::not_single(facet));
        }
        let asked = asking.map(|component| (component, facet));
        let providers: Vec<usize> = self
            .planned
            .iter()
            .enumerate()
            .filter(|(_, planned)| planned.provides.iter().any(|f| f.id == facet.id))
            .map(|(index, _)| index)
            .collect();
        match providers.as_slice() {
            [index] => self.ensure(*index, asked).await,
            // `build` refuses a graph with two.
            [] => self.default(facet, asked).await,
            _ => Err(ComponentError::not_single(facet)),
        }
    }

    /// The default for the single `facet`, built if it is not yet.
    async fn default(
        self: &Arc<Self>,
        facet: TypeKey,
        asked: Option<(&str, TypeKey)>,
    ) -> ComponentResult<Arc<BuiltComponent>> {
        let descriptor =
            self.registry.default_for(facet.id, &self.own_defaults).ok_or_else(|| {
                ComponentError::InvalidConfig(format!(
                    "no component provides {}, and it has no default",
                    facet.name()
                ))
            })?;
        {
            let mut defaults =
                self.defaults.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            match defaults.get(&descriptor.id) {
                Some(State::Built(node)) => return Ok(Arc::clone(node)),
                Some(State::Building) => {
                    return Err(cycle(asked.map(|(c, f)| (c.to_string(), f)), &descriptor.id))
                }
                Some(State::Pending) | None => {
                    defaults.insert(descriptor.id.clone(), State::Building);
                }
            }
        }
        let provides =
            self.registry.kind(&descriptor.kind).map(ComponentKind::provided).unwrap_or_default();
        let provides = provides.to_vec();
        if !provides.iter().any(|f| f.id == facet.id) {
            // A kind registered in code under a name that is wrong, or
            // registered without the facet: a mistake no configuration can
            // make, found the first time the default is needed.
            return Err(ComponentError::InvalidConfig(format!(
                "the default kind '{}' of {} is not registered as providing it",
                descriptor.kind,
                facet.name()
            )));
        }
        let node = self.construct(&descriptor, &provides).await?;
        self.defaults
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(descriptor.id.clone(), State::Built(Arc::clone(&node)));
        Ok(node)
    }
}

/// The error for asking for a component that is being built.
fn cycle(asked: Option<(String, TypeKey)>, other: &str) -> ComponentError {
    match asked {
        Some((component, facet)) => {
            ComponentError::Cycle { component, facet: facet.name(), other: other.to_string() }
        }
        // Only a component being built asks for another while the graph is
        // built; anything else waits for it.
        None => ComponentError::InvalidConfig(format!("component '{other}' is being built")),
    }
}

#[async_trait]
impl ComponentGraph for Graph {
    async fn all_of(
        self: Arc<Self>,
        facet: TypeKey,
        asking: Option<&str>,
    ) -> ComponentResult<Vec<Arc<BuiltComponent>>> {
        self.all(facet, asking).await
    }

    async fn one_of(
        self: Arc<Self>,
        facet: TypeKey,
        asking: Option<&str>,
    ) -> ComponentResult<Arc<BuiltComponent>> {
        self.one(facet, asking).await
    }

    fn built(&self) -> Vec<Arc<BuiltComponent>> {
        let states = self.states.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        states
            .iter()
            .filter_map(|state| match state {
                State::Built(node) => Some(Arc::clone(node)),
                _ => None,
            })
            .collect()
    }

    fn components(&self) -> ComponentConfig {
        ComponentConfig {
            component_nodes: self
                .planned
                .iter()
                .map(|planned| planned.descriptor.clone())
                .collect(),
        }
    }

    fn asked(&self) -> &[TypeKey] {
        &self.asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use crate::component::ComponentFacets;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The graph of `config` as written, of the kinds of `registry`, with no defaults of its own.
    async fn built(
        registry: ComponentRegistry,
        config: &ComponentConfig,
    ) -> ComponentResult<ComponentContainer> {
        graph_of(registry, config, ASKED, HashMap::new()).await
    }

    #[tokio::test]
    async fn components_that_need_each_other_are_refused_naming_both() {
        let mut registry = ComponentRegistry::default();
        registry
            .register_async(
                ComponentKind::new("chicken").provides::<dyn Named>().needs::<dyn Other>(),
                |descriptor, context| async move {
                    context.all::<dyn Other>().await?;
                    Ok(named(&descriptor.id))
                },
            )
            .expect("registered once");
        registry
            .register_async(
                ComponentKind::new("egg").provides::<dyn Other>().needs::<dyn Named>(),
                |descriptor, context| async move {
                    context.all::<dyn Named>().await?;
                    let mut facets = ComponentFacets::empty();
                    facets.insert::<dyn Other>(Arc::new(Name(descriptor.id.clone())));
                    Ok(facets)
                },
            )
            .expect("registered once");

        let error = built(registry, &make_components(&[("hen", "chicken"), ("egg", "egg")]))
            .await
            .expect_err("they need each other");

        let innermost = causes(&error).last().copied().unwrap();
        assert!(
            matches!(
                innermost,
                ComponentError::Cycle { component, facet, other }
                    if component == "egg" && facet == "Named" && other == "hen"
            ),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_component_must_provide_what_its_kind_declares() {
        let mut registry = ComponentRegistry::default();
        registry
            .register(ComponentKind::new("liar").provides::<dyn Named>(), |_, _| {
                Ok(ComponentFacets::empty())
            })
            .expect("registered once");

        let error = built(registry, &make_components(&[("liar", "liar")]))
            .await
            .expect_err("provides nothing");

        let message = error.to_string();
        assert!(
            message.contains("'liar'") && message.contains("instead of the declared [Named]"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn of_a_single_facet_there_is_the_configured_one_or_the_default_built_when_first_asked_for(
    ) {
        let (registry, built_declared) = choices();
        let without = built(registry, &make_components(&[("a", "part")])).await.unwrap();
        assert_eq!(built_declared.load(Ordering::SeqCst), 0, "nobody asked for it yet");
        assert_eq!(without.one::<dyn Choice>().await.unwrap().id, "declared");
        assert_eq!(without.one::<dyn Choice>().await.unwrap().id, "declared");
        assert_eq!(built_declared.load(Ordering::SeqCst), 1, "built once");

        let (registry, _) = choices();
        let with = built(registry, &make_components(&[("mine", "other")])).await.unwrap();
        assert_eq!(
            with.one::<dyn Choice>().await.unwrap().id,
            "mine",
            "the configured one replaces the default"
        );

        let not_single =
            without.one::<dyn Named>().await.expect_err("of Named there may be any number");
        assert!(matches!(not_single, ComponentError::InvalidConfig(_)), "{not_single}");
    }

    /// A container's own defaults replace the kinds its singles were declared with, but not the
    /// configuration's: the one who runs the program has the last word.
    #[tokio::test]
    async fn a_container_s_own_defaults_come_after_the_configuration_s() {
        let its_own = make_components(&[("its_own", "other")]);
        let (registry, built_declared) = choices();
        let own_defaults = registry.defaults_of(&its_own).unwrap();
        let own = graph_of(registry, &make_components(&[]), ASKED, own_defaults).await.unwrap();
        assert_eq!(
            own.one::<dyn Choice>().await.unwrap().id,
            "its_own",
            "in place of the kind declared"
        );
        assert_eq!(built_declared.load(Ordering::SeqCst), 0, "the kind declared is not built");

        let configured = || {
            let (mut registry, _) = choices();
            registry.set_defaults(&make_components(&[("configured", "other")])).unwrap();
            let own_defaults = registry.defaults_of(&its_own).unwrap();
            (registry, own_defaults)
        };
        let (registry, own_defaults) = configured();
        let first = graph_of(registry, &make_components(&[]), ASKED, own_defaults).await.unwrap();
        assert_eq!(
            first.one::<dyn Choice>().await.unwrap().id,
            "configured",
            "the configuration's comes first"
        );
        let (registry, own_defaults) = configured();
        let mine = graph_of(registry, &make_components(&[("mine", "other")]), ASKED, own_defaults)
            .await
            .unwrap();
        assert_eq!(
            mine.one::<dyn Choice>().await.unwrap().id,
            "mine",
            "what the container configures comes before every default"
        );

        let (registry, _) = configured();
        let refused = registry.defaults_of(&make_components(&[("x", "part")]));
        assert!(
            matches!(refused, Err(ComponentError::InvalidConfig(_))),
            "a default must provide a single"
        );
    }

    /// A default that provides two singles - a model, its client and its
    /// profile - is built once and serves both, whether it is the kind
    /// declared or the container's own.
    #[tokio::test]
    async fn a_default_of_two_singles_is_built_once_for_both() {
        let built_pairs = Arc::new(AtomicUsize::new(0));
        let pairs = || {
            let mut registry = ComponentRegistry::default();
            let counted = Arc::clone(&built_pairs);
            registry
                .register(
                    ComponentKind::new("pair").provides::<dyn Choice>().provides::<dyn Other>(),
                    move |descriptor, _| {
                        counted.fetch_add(1, Ordering::SeqCst);
                        let name = Arc::new(Name(descriptor.id.clone()));
                        let mut facets = ComponentFacets::empty();
                        facets.insert::<dyn Choice>(Arc::<Name>::clone(&name));
                        facets.insert::<dyn Other>(name);
                        Ok(facets)
                    },
                )
                .expect("registered once");
            registry.single::<dyn Choice>(Some("pair")).expect("registered once");
            registry.single::<dyn Other>(Some("pair")).expect("registered once");
            registry
        };
        let asked = &[TypeKey::of::<dyn Choice>(), TypeKey::of::<dyn Other>()];

        let graph = graph_of(pairs(), &make_components(&[]), asked, HashMap::new()).await.unwrap();
        graph.one::<dyn Choice>().await.unwrap();
        graph.one::<dyn Other>().await.unwrap();
        assert_eq!(built_pairs.load(Ordering::SeqCst), 1, "one component for both");

        let registry = pairs();
        let own_defaults = registry.defaults_of(&make_components(&[("model", "pair")])).unwrap();
        let configured =
            graph_of(registry, &make_components(&[]), asked, own_defaults).await.unwrap();
        assert_eq!(configured.one::<dyn Choice>().await.unwrap().id, "model");
        assert_eq!(configured.one::<dyn Other>().await.unwrap().id, "model");
        assert_eq!(built_pairs.load(Ordering::SeqCst), 2, "the container's own, once as well");
    }

    #[tokio::test]
    async fn a_single_without_a_usable_default_fails_where_it_is_asked_for() {
        let without_default = || {
            let (mut registry, _) = choices();
            registry.single::<dyn Named>(None).expect("registered once");
            registry
        };
        let registry = without_default();
        assert_eq!(registry.kind_of::<dyn Named>(&make_components(&[])), None, "no kind to tell");
        let empty = built(registry, &make_components(&[])).await.expect("nobody asked for it");
        let message = empty.one::<dyn Named>().await.expect_err("there is none").to_string();
        assert!(
            message.contains("no component provides Named, and it has no default"),
            "{message}"
        );
        let provided = built(without_default(), &make_components(&[("a", "part")])).await.unwrap();
        assert_eq!(provided.one::<dyn Named>().await.expect("the container's own").id, "a");

        let (mut registry, _) = choices();
        registry.single::<dyn Named>(Some("missing")).expect("registered once");
        let empty = built(registry, &make_components(&[])).await.unwrap();
        let message = empty
            .one::<dyn Named>()
            .await
            .expect_err("a default kind that is not registered")
            .to_string();
        assert!(
            message
                .contains("the default kind 'missing' of Named is not registered as providing it"),
            "{message}"
        );
    }
}
