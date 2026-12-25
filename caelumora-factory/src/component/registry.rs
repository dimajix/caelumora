//! The registry of component kinds (`ComponentRegistry`): what each kind provides and needs, and
//! how a component of a kind is built.
//!
//! It holds the singles with their defaults too. It is filled as a program is put together, and
//! read once it is.

use super::{
    async_factory, factory, ComponentConfig, ComponentContext, ComponentDescriptor, ComponentError,
    ComponentFacets, ComponentFactories, ComponentFactory, ComponentGraph, ComponentKind,
    ComponentKinds, ComponentRegistration, ComponentResult, Face, Services,
};
use crate::error::RegisteredTwice;
use crate::registration::{Registrar, Registrations};
use crate::type_map::TypeKey;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::Value;
use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fmt::Debug;
use std::future::Future;
use std::sync::Arc;

/// A registered kind.
struct RegisteredKind {
    /// The kind, as it was declared.
    kind: ComponentKind,
    factory: ComponentFactory,
}

/// Reserved `kind` that stands for the components of a bundle (`ComponentBundle`, issue 455)
/// instead of invoking a factory. `params` must deserialize to `{ "name": "<its name>" }`, with
/// `"scope"` beside it where the bundle lies in another than the global one.
pub const BUNDLE_REF_KIND: &str = "ref";

/// Reserved `kind` that builds on a component default (issue 445): one of
/// `AppConfig::component_defaults`, or of the defaults a container was built
/// with. `params` must deserialize to `{ "id": "<the default's id>",
/// "params": { ... } }`; the component is the default's kind, with its params
/// and those given over them.
pub const COMPONENT_DEFAULT_KIND: &str = "default";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultRef {
    id: String,
    #[serde(default)]
    params: Value,
}

/// The component kinds a program builds components of, and the singles with their defaults: filled
/// while the program is built, read once it is.
pub struct ComponentRegistry {
    kinds: Registrations<String, RegisteredKind>,
    /// The facets of which there is exactly one per container, each with the kind that is built if
    /// no component of the container provides it - if there is one that makes sense.
    singles: Registrations<TypeKey, Option<String>>,
    /// Who registers now (`registering`).
    registrar: Registrar,
    /// The configuration's defaults for singles (`AppConfig::component_defaults`),
    /// by the single they provide.
    defaults: HashMap<TypeId, ComponentDescriptor>,
}

impl Debug for ComponentRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentRegistry")
            .field("kind_count", &self.kinds.len())
            .field("singles", &self.singles.iter().map(|(f, _, _)| f.name()).collect::<Vec<_>>())
            .finish()
    }
}

/// None registered.
///
/// What is registered outside `collect` is the kernel's: the kinds of its own are the kernel's,
/// until the service `components` collects them.
impl Default for ComponentRegistry {
    fn default() -> Self {
        Self {
            kinds: Registrations::new(|kind| format!("The component kind '{kind}'")),
            singles: Registrations::new(|facet| format!("The single {}", facet.name())),
            registrar: Registrar::Kernel,
            defaults: HashMap::new(),
        }
    }
}

impl ComponentRegistry {
    /// The extensions the registered kinds declare they need (`ComponentKind::reads`, `writes`),
    /// each with the name of the kind.
    pub fn extensions_declared(&self) -> impl Iterator<Item = (&str, Face, TypeKey)> {
        self.kinds.iter().flat_map(|(name, registered, _)| {
            registered.kind.extensions().iter().map(move |(face, key)| (name.as_str(), *face, *key))
        })
    }

    /// Requires that what the plugins of the agent side registered (`ComponentRegistration`) keeps
    /// apart from the kernel: such a plugin is trusted for its honesty alone, so its components
    /// may be built in no name but their container's and reach no service but those open to them.
    /// Refused are a kind that provides a facet the kernel builds in its own name for the
    /// containers that ask for `asked`, which are those facets and, on and on, what the kinds not
    /// of the agent side that provide one need; a kind that provides one of the facets `needless`
    /// and needs another component, which would be built in the system's name with it; a single
    /// of one of the former that the agent side declared; and a kind that uses a service
    /// `open_to_agent_side` does not admit.
    ///
    /// # Errors
    /// Naming the first such kind or single and what it provides, needs, declares or uses.
    pub fn require_agent_side_apart_from_the_kernel(
        &self,
        asked: &[TypeKey],
        needless: &[TypeKey],
        open_to_agent_side: impl Fn(&TypeKey) -> bool,
    ) -> anyhow::Result<()> {
        let kernel = self.built_for(asked);
        let of_kernel = |facet: &TypeKey| kernel.iter().any(|c| c.id == facet.id);
        for (kind, registered, registrar) in
            self.kinds.iter().filter(|(_, _, registrar)| registrar.is_agent_side())
        {
            if let Some(facet) = registered.kind.provided().iter().find(|f| of_kernel(f)) {
                anyhow::bail!(
                    "The component kind '{kind}' of {registrar} provides {}, which the kernel builds \
                     in its own name",
                    facet.name()
                );
            }
            let in_systems_name = registered
                .kind
                .provided()
                .iter()
                .find(|provided| needless.iter().any(|facet| facet.id == provided.id));
            if let (Some(facet), Some(needed)) = (in_systems_name, registered.kind.needed().first())
            {
                anyhow::bail!(
                    "The component kind '{kind}' of {registrar} provides {}, which the kernel builds \
                     in its own name, and needs {}, which would be built so with it",
                    facet.name(),
                    needed.name()
                );
            }
            if let Some(service) = registered.kind.used().iter().find(|s| !open_to_agent_side(s)) {
                anyhow::bail!(
                    "The component kind '{kind}' of {registrar} uses {}, a service of the kernel",
                    service.name()
                );
            }
        }
        let mut of_agent_side =
            self.singles.iter().filter(|(_, _, registrar)| registrar.is_agent_side());
        if let Some((facet, _, registrar)) = of_agent_side.find(|(facet, _, _)| of_kernel(facet)) {
            anyhow::bail!(
                "{registrar} declares {} a single, which the kernel builds in its own name",
                facet.name()
            );
        }
        Ok(())
    }

    /// Makes what is registered from now on `registrar`'s, until another is named: the kernel's
    /// unless what is collected names who brought it (`collect`), or a test registers its own
    /// (`register_as_test`).
    fn registering(&mut self, registrar: Registrar) {
        self.registrar = registrar;
    }

    /// Registers what each of `collected` brings, each as who brought it, in their order; what is
    /// registered after it is of whoever registered before.
    ///
    /// # Errors
    /// As `ComponentFactories::register`: what is registered first is kept.
    pub fn collect(
        &mut self,
        collected: &[(Registrar, Arc<dyn ComponentFactories>)],
    ) -> Result<(), RegisteredTwice> {
        let before = self.registrar;
        let registered = collected.iter().try_for_each(|(registrar, kinds)| {
            self.registering(*registrar);
            kinds.register(&mut self.registration())
        });
        self.registrar = before;
        registered
    }

    /// The facets built for containers that ask for `asked`: those, and what the kinds that are not
    /// of the agent side and provide one of them need, on and on.
    fn built_for(&self, asked: &[TypeKey]) -> Vec<TypeKey> {
        let mut facets = asked.to_vec();
        let mut at = 0;
        while at < facets.len() {
            let facet = facets[at];
            let not_of_agent_side =
                self.kinds.iter().filter(|(_, _, registrar)| !registrar.is_agent_side());
            for (_, registered, _) in not_of_agent_side {
                if registered.kind.provided().iter().any(|p| p.id == facet.id) {
                    for need in registered.kind.needed() {
                        if !facets.iter().any(|f| f.id == need.id) {
                            facets.push(*need);
                        }
                    }
                }
            }
            at += 1;
        }
        facets
    }

    /// Registers `kind` with a factory that builds without waiting.
    ///
    /// # Errors
    /// `RegisteredTwice` if a kind of its name is registered already: the first is kept.
    pub fn register<F>(&mut self, kind: ComponentKind, build: F) -> Result<(), RegisteredTwice>
    where
        F: Fn(&ComponentDescriptor, &ComponentContext) -> ComponentResult<ComponentFacets>
            + Send
            + Sync
            + 'static,
    {
        self.add(kind, factory(build))
    }

    /// Registers `kind` with a factory that waits: for a remote system, or
    /// for other components (`ComponentContext::all`, `one`).
    ///
    /// # Errors
    /// As `register`.
    pub fn register_async<F, Fut>(
        &mut self,
        kind: ComponentKind,
        build: F,
    ) -> Result<(), RegisteredTwice>
    where
        F: Fn(ComponentDescriptor, ComponentContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ComponentResult<ComponentFacets>> + Send + 'static,
    {
        self.add(kind, async_factory(build))
    }

    /// The kinds a plugin registers with the registry, registered as here, as whoever registers now
    /// (`registering`): those of a plugin of the agent side are marked as its own as they are
    /// collected, so that the kernel is not built where one provides a facet the kernel builds in
    /// its own name or uses a service of the kernel.
    pub fn registration(&mut self) -> ComponentRegistration<'_> {
        ComponentRegistration::new(Box::new(ForPlugin(self)))
    }

    /// Registers `kind` as the kind of its name, built by `factory`, as `registrar`'s.
    fn add(
        &mut self,
        kind: ComponentKind,
        factory: ComponentFactory,
    ) -> Result<(), RegisteredTwice> {
        let name = kind.name().to_string();
        self.kinds.insert(name, RegisteredKind { kind, factory }, self.registrar)
    }

    /// Makes `T` a facet of which there is exactly one per container, built
    /// from `default_kind` if no component of the container provides it and
    /// neither the configuration (`set_defaults`) nor the container's own
    /// defaults (`defaults_of`) name another. With
    /// no default, a container that is asked for `T` and provides none fails
    /// where `T` is asked for: a remote agent has no default.
    ///
    /// # Errors
    /// `RegisteredTwice` if `T` is declared a single already: the first declaration is kept.
    pub fn single<T: ?Sized + 'static>(
        &mut self,
        default_kind: Option<&str>,
    ) -> Result<(), RegisteredTwice> {
        self.single_of(TypeKey::of::<T>(), default_kind)
    }

    fn single_of(
        &mut self,
        facet: TypeKey,
        default_kind: Option<&str>,
    ) -> Result<(), RegisteredTwice> {
        self.singles.insert(facet, default_kind.map(str::to_string), self.registrar)
    }

    /// Takes the configuration's defaults (`AppConfig::component_defaults`): each of its components
    /// replaces the default kind of the singles it provides, for every container - a model, of its
    /// `LanguageModelClient` and of its profile alike, built once for both.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` naming the component if one is a `ref` or builds on a
    /// default, has an id another of them has too, has an unknown kind or params its kind does not
    /// take or finds wrong (`Params::check`), provides no single, or provides one that another of
    /// them provides too; nothing is taken then.
    pub fn set_defaults(&mut self, config: &ComponentConfig) -> ComponentResult<()> {
        self.defaults = self.defaults_of(config)?;
        Ok(())
    }

    /// The components of `config` as defaults of singles, by the single each
    /// provides: for the whole registry (`set_defaults`), or as one container's own.
    ///
    /// # Errors
    /// As `set_defaults`.
    pub fn defaults_of(
        &self,
        config: &ComponentConfig,
    ) -> ComponentResult<HashMap<TypeId, ComponentDescriptor>> {
        let mut defaults: HashMap<TypeId, ComponentDescriptor> = HashMap::new();
        // By its id a component builds on a default (`COMPONENT_DEFAULT_KIND`).
        let mut ids = HashSet::new();
        for node in &config.component_nodes {
            if node.kind == BUNDLE_REF_KIND {
                return Err(ComponentError::InvalidConfig(format!(
                    "component default '{}' cannot be a ref",
                    node.id
                )));
            }
            if node.kind == COMPONENT_DEFAULT_KIND {
                return Err(ComponentError::InvalidConfig(format!(
                    "component default '{}' cannot build on a default",
                    node.id
                )));
            }
            if !ids.insert(node.id.as_str()) {
                return Err(ComponentError::InvalidConfig(format!(
                    "two component defaults have the id '{}'",
                    node.id
                )));
            }
            let registered = self.kinds.get(&node.kind).ok_or_else(|| {
                ComponentError::InvalidConfig(format!(
                    "component default '{}' has the unknown kind '{}'",
                    node.id, node.kind
                ))
            })?;
            registered.kind.check_params(&node.params).map_err(|cause| {
                ComponentError::InvalidConfig(format!(
                    "component default '{}' ({}): {cause}",
                    node.id, node.kind
                ))
            })?;
            let singles: Vec<&TypeKey> = registered
                .kind
                .provided()
                .iter()
                .filter(|f| self.singles.contains(&f.id))
                .collect();
            if singles.is_empty() {
                return Err(ComponentError::InvalidConfig(format!(
                    "component default '{}' ({}) provides no facet of which there is one per agent",
                    node.id, node.kind
                )));
            }
            for single in singles {
                if let Some(other) = defaults.insert(single.id, node.clone()) {
                    return Err(ComponentError::InvalidConfig(format!(
                        "component defaults '{}' and '{}' both provide {}",
                        other.id,
                        node.id,
                        single.name()
                    )));
                }
            }
        }
        Ok(defaults)
    }

    /// The kind of the component of `config` that provides `T`, a facet of
    /// which there is one, or else of the default the configuration or the
    /// declaration gives it, as configured, without building anything; of one
    /// that builds on a default, the default's. A container's own
    /// defaults it does not know. `None` if `T` is no such facet, or if
    /// `config` refers to a bundle (`ref`) and none of its own provides `T`:
    /// what that one provides only the bundle in the store tells.
    pub fn kind_of<T: ?Sized + 'static>(&self, config: &ComponentConfig) -> Option<String> {
        let facet = TypeKey::of::<T>();
        if !self.is_single(facet.id) {
            return None;
        }
        let provides = |kind: &str| {
            self.kind(kind).is_some_and(|kind| kind.provided().iter().any(|f| f.id == facet.id))
        };
        let kind_of = |node: &ComponentDescriptor| match node.kind.as_str() {
            COMPONENT_DEFAULT_KIND => {
                self.on_default(node, &HashMap::new()).ok().map(|built| built.kind)
            }
            kind => Some(kind.to_string()),
        };
        if let Some(kind) =
            config.component_nodes.iter().filter_map(kind_of).find(|kind| provides(kind))
        {
            return Some(kind);
        }
        if config.component_nodes.iter().any(|node| node.kind == BUNDLE_REF_KIND) {
            return None;
        }
        self.default_for(facet.id, &HashMap::new()).map(|descriptor| descriptor.kind)
    }

    /// Whether `facet` is a facet of which there is one (`single`).
    pub fn is_single(&self, facet: TypeId) -> bool {
        self.singles.contains(&facet)
    }

    /// The kind registered under `name`, as it was declared; `None` for one that is not.
    pub fn kind(&self, name: &str) -> Option<&ComponentKind> {
        self.kinds.get(name).map(|registered| &registered.kind)
    }

    /// The facets of which there is one per container (`single`).
    pub fn singles(&self) -> impl Iterator<Item = &TypeKey> {
        self.singles.iter().map(|(single, _, _)| single)
    }

    /// What is built for the single `facet` if no component of a container with the defaults
    /// `own_defaults` provides it: the configuration's default, or else the container's own, or
    /// else the kind it was declared with, if it has one. The configuration comes first, since the
    /// one who runs the program writes it, and the code its owner's defaults.
    pub fn default_for(
        &self,
        facet: TypeId,
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
    ) -> Option<ComponentDescriptor> {
        let declared = || {
            let kind = self.singles.get(&facet)?.as_deref()?;
            Some(ComponentDescriptor::new(kind, kind))
        };
        self.defaults.get(&facet).or_else(|| own_defaults.get(&facet)).cloned().or_else(declared)
    }

    /// `node`, of `kind: "default"`, as the component default it names, with the params it gives
    /// over the default's. The default is the configuration's of that id, or else the container's
    /// own (`own_defaults`). Each param given replaces the default's of its name whole, so that
    /// nothing of the default's stays beside what it changes: an `endpoint` given takes none of the
    /// default's `auth` along.
    /// Its kind is the default's; its id and fail policy are its own.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if its params are not of that form, there is no default of
    /// that id, or the params it gives over the default's are no object.
    pub fn on_default(
        &self,
        node: &ComponentDescriptor,
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
    ) -> ComponentResult<ComponentDescriptor> {
        let target: DefaultRef = serde_json::from_value(node.params.clone())
            .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
        let base = self
            .defaults
            .values()
            .chain(own_defaults.values())
            .find(|default| default.id == target.id)
            .ok_or_else(|| {
                ComponentError::InvalidConfig(format!(
                    "there is no component default '{}'",
                    target.id
                ))
            })?;
        // A default's params are an object or left out, as `defaults_of` checked.
        let mut params = base.params.as_object().cloned().unwrap_or_default();
        match target.params {
            Value::Object(own) => params.extend(own),
            Value::Null => {}
            _ => {
                return Err(ComponentError::InvalidConfig(format!(
                    "the params given over component default '{}' are no object",
                    base.id
                )))
            }
        }
        Ok(ComponentDescriptor {
            kind: base.kind.clone(),
            params: Value::Object(params),
            ..node.clone()
        })
    }

    /// The factory's building of `node`, the component `node.id` of `graph`, given the services of
    /// `services` its kind uses and the facets it needs.
    pub fn dispatch(
        &self,
        node: ComponentDescriptor,
        services: &Services,
        graph: Arc<dyn ComponentGraph>,
    ) -> ComponentResult<BoxFuture<'static, ComponentResult<ComponentFacets>>> {
        let Some(registered) = self.kinds.get(&node.kind) else {
            return Err(ComponentError::UnsupportedKind(node.kind.clone()));
        };
        let context = ComponentContext::new(
            services.only(registered.kind.used()),
            registered.kind.needed().to_vec(),
            graph,
            node.id.clone(),
        );
        Ok((registered.factory)(node, context))
    }
}

/// The registry as a plugin registers with it (`ComponentRegistry::registration`).
struct ForPlugin<'a>(&'a mut ComponentRegistry);

impl ComponentKinds for ForPlugin<'_> {
    fn register(
        &mut self,
        kind: ComponentKind,
        factory: ComponentFactory,
    ) -> Result<(), RegisteredTwice> {
        self.0.add(kind, factory)
    }

    fn single_of(
        &mut self,
        facet: TypeKey,
        default_kind: Option<&str>,
    ) -> Result<(), RegisteredTwice> {
        self.0.single_of(facet, default_kind)
    }
}

/// What the tests read of a registry past its own API, behind the feature `test-support` alone,
/// under names of their own - the registry's API is not widened by them.
#[cfg(any(test, feature = "test-support"))]
impl ComponentRegistry {
    /// The names of the kinds registered, for a test that asks something of every one of them.
    pub fn registered_kinds(&self) -> Vec<&str> {
        let mut kinds: Vec<&str> = self.kinds.iter().map(|(kind, _, _)| kind.as_str()).collect();
        kinds.sort_unstable();
        kinds
    }

    /// What `register` answers, what it registers made the test's (`Registrar::Test`); what is
    /// registered after it is the kernel's again.
    pub fn register_as_test<R>(&mut self, register: impl FnOnce(&mut Self) -> R) -> R {
        self.registering(Registrar::Test);
        let registered = register(self);
        self.registering(Registrar::Kernel);
        registered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    #[tokio::test]
    async fn the_configuration_replaces_a_default_for_every_container() {
        let (mut registry, built) = choices();
        registry
            .set_defaults(&make_components(&[("configured", "other")]))
            .expect("replaces the default of Choice");

        let container =
            graph_of(registry, &make_components(&[]), &ComponentConfig::default(), ASKED)
                .await
                .unwrap();
        assert_eq!(container.one::<dyn Choice>().await.unwrap().id, "configured");
        assert_eq!(built.load(Ordering::SeqCst), 0, "the built-in default is not built");
    }

    #[test]
    fn the_kind_of_a_single_is_told_from_the_configuration_without_building_it() {
        let (mut registry, built) = choices();
        assert_eq!(
            registry
                .kind_of::<dyn Choice>(&make_components(&[("a", "part"), ("mine", "other")]))
                .as_deref(),
            Some("other")
        );
        assert_eq!(
            registry.kind_of::<dyn Choice>(&make_components(&[("a", "part")])).as_deref(),
            Some("declared"),
            "the default if none provides it"
        );
        assert_eq!(
            registry.kind_of::<dyn Choice>(&make_components(&[("shared", BUNDLE_REF_KIND)])),
            None,
            "one of a bundle might provide it"
        );
        assert_eq!(
            registry.kind_of::<dyn Named>(&make_components(&[("a", "part")])),
            None,
            "of Named there may be any number"
        );
        registry.set_defaults(&make_components(&[("configured", "other")])).unwrap();
        assert_eq!(
            registry.kind_of::<dyn Choice>(&make_components(&[])).as_deref(),
            Some("other"),
            "the configured default"
        );
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing is built");
    }

    #[test]
    fn a_default_the_configuration_cannot_use_is_refused() {
        let (mut registry, _) = choices();
        for (nodes, expected) in [
            (make_components(&[("x", BUNDLE_REF_KIND)]), "cannot be a ref"),
            (make_components(&[("x", "unknown")]), "unknown kind 'unknown'"),
            (make_components(&[("x", "part")]), "provides no facet of which there is one"),
            (
                make_components(&[("x", "other"), ("y", "declared")]),
                "'x' and 'y' both provide Choice",
            ),
            (make_components(&[("x", COMPONENT_DEFAULT_KIND)]), "cannot build on a default"),
            (
                make_components(&[("x", "other"), ("x", "part")]),
                "two component defaults have the id 'x'",
            ),
            (
                ComponentConfig {
                    component_nodes: vec![descriptor("x", "other", json!({ "modell": "big" }))],
                },
                "invalid parameter 'modell'",
            ),
            (
                ComponentConfig { component_nodes: vec![descriptor("x", "other", json!(["big"]))] },
                "they must be an object",
            ),
        ] {
            let message = registry.set_defaults(&nodes).expect_err(expected).to_string();
            assert!(message.contains(expected), "{message}");
        }
    }

    /// A kind registered under a name that is taken, and a single declared again, are refused and
    /// the first kept, naming who made both (issues 521, 635).
    #[test]
    fn what_is_registered_again_is_refused_and_the_first_kept() {
        let (mut registry, _) = choices();
        let late: Arc<dyn ComponentFactories> = Arc::new(Declares);
        let refused = registry.collect(&[(Registrar::Platform("late"), late)]);
        let refused = refused.expect_err("declared twice").to_string();
        assert_eq!(
            refused, "The single Choice is registered by the kernel and again by the plugin late",
            "{refused}"
        );
        assert_eq!(
            registry.kind_of::<dyn Choice>(&make_components(&[])).as_deref(),
            Some("declared"),
            "the first declaration kept"
        );

        let (mut registry, _) = choices();
        let late: Arc<dyn ComponentFactories> = Arc::new(Part);
        let refused = registry.collect(&[(Registrar::AgentSide("late"), late)]);
        let refused = refused.expect_err("registered twice").to_string();
        assert_eq!(
            refused,
            "The component kind 'part' is registered by the kernel and again by the plugin late of \
             the agent side",
            "{refused}"
        );
        assert!(registry.kind("part").is_some_and(|kind| !kind.provided().is_empty()), "the first");
    }

    /// The kind `part` of no facet, as a plugin brings it.
    struct Part;

    /// Declares `Choice` a single, as a plugin may.
    struct Declares;

    impl ComponentFactories for Declares {
        fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
            kinds.single::<dyn Choice>(None)
        }
    }

    impl ComponentFactories for Part {
        fn register(&self, kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
            kinds.register(ComponentKind::new("part"), |_, _| unreachable!("never built"))
        }
    }

    /// What the plugins of both sides bring is collected as theirs, in their order: a kind the
    /// first brought is refused of the second, naming both, and what is registered afterwards is of
    /// whoever registered before.
    #[test]
    fn what_plugins_bring_is_collected_as_theirs_in_their_order() {
        let mut registry = ComponentRegistry::default();
        let brought: Vec<(Registrar, Arc<dyn ComponentFactories>)> = vec![
            (Registrar::Platform("first"), Arc::new(Part)),
            (Registrar::AgentSide("second"), Arc::new(Part)),
        ];
        let refused = registry.collect(&brought).expect_err("brought twice").to_string();
        assert_eq!(
            refused,
            "The component kind 'part' is registered by the plugin first and again by the plugin \
             second of the agent side",
            "{refused}"
        );
        let refused = registry.collect(&brought[..1]).expect_err("brought again").to_string();
        assert!(refused.contains("again by the plugin first"), "{refused}");
        let refused = registry
            .register(ComponentKind::new("part"), |_, _| unreachable!("never registered"))
            .expect_err("registered after them")
            .to_string();
        assert!(refused.ends_with("again by the kernel"), "{refused}");
    }
}
