//! The registry of component kinds (`ComponentRegistry`): what each kind
//! provides and needs, and how a configuration is checked against them
//! before a container builds it - its `ref`s resolved to the component
//! bundles they name (issue 455), its components on the defaults of the
//! singles (issue 445).

use super::container::Planned;
use crate::{command, moderator};
use caelumora_api::component::{
    async_factory, factory, ComponentContext, ComponentFacets, ComponentFactory, ComponentGraph,
    ComponentKind, ComponentKinds, Face, LibraryComponents, Services,
};
use caelumora_api::component::{ComponentError, ComponentResult};
use caelumora_domain::component::{ComponentBundle, ComponentConfig, ComponentDescriptor};
use caelumora_domain::scope::Scope;
use caelumora_domain::type_map::TypeKey;
use caelumora_domain::value::name::{Name, ScopedName};
use caelumora_security::secret::SecretManager;
use caelumora_security::SecurityContext;
use caelumora_store::EntityStore;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::Value;
use std::any::TypeId;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fmt::Debug;
use std::future::Future;
use std::sync::Arc;

/// A registered kind.
pub(super) struct Registration {
    /// The kind, as it was declared.
    kind: ComponentKind,
    /// Who registered it.
    origin: Origin,
    factory: ComponentFactory,
}

/// Who registered a kind or declared a single (issue 521): the kernel, a plugin or a library -
/// which is trusted for its honesty alone (issues 516, 656) -, or a test.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Origin {
    Kernel,
    Plugin(&'static str),
    Library(&'static str),
    #[cfg(any(test, feature = "test-support"))]
    Test,
}

impl Origin {
    fn is_library(self) -> bool {
        matches!(self, Self::Library(_))
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Kernel => f.write_str("the kernel"),
            Self::Plugin(name) => write!(f, "the plugin {name}"),
            Self::Library(name) => write!(f, "the library {name}"),
            #[cfg(any(test, feature = "test-support"))]
            Self::Test => f.write_str("the test"),
        }
    }
}

/// A facet of which there is exactly one per container, with the kind that
/// is built if no component of the container provides it - if there is one
/// that makes sense.
#[derive(Debug, Clone)]
struct Single {
    facet: TypeKey,
    default_kind: Option<String>,
    /// Who declared it.
    origin: Origin,
}

/// Reserved `kind` that stands for the components of a bundle (`ComponentBundle`, issue 455)
/// instead of invoking a factory. `params` must deserialize to `{ "name": "<its name>" }`, with
/// `"scope"` beside it where the bundle lies in another than the global one.
pub const BUNDLE_REF_KIND: &str = "ref";

/// The bundle a `ref` names: its name, in exactly its scope.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleRef {
    name: Name,
    #[serde(default)]
    scope: Scope,
}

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

pub struct ComponentRegistry {
    kinds: HashMap<String, Registration>,
    singles: HashMap<TypeId, Single>,
    /// Who registers now (`registering`).
    origin: Origin,
    /// The first kind registered under a name that was taken, or single declared again (issue
    /// 521), naming who made each: what keeps the kernel from being built.
    registered_twice: Option<String>,
    /// The configuration's defaults for singles (`AppConfig::component_defaults`),
    /// by the single they provide.
    defaults: HashMap<TypeId, ComponentDescriptor>,
    bundles: Arc<dyn EntityStore<ComponentBundle>>,
    /// What the credentials of the components that reach a remote side are asked of (issue 310).
    secrets: Arc<SecretManager>,
}

impl Debug for ComponentRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentRegistry")
            .field("kind_count", &self.kinds.len())
            .field("singles", &self.singles.values().map(|s| s.facet.name()).collect::<Vec<_>>())
            .finish()
    }
}

impl ComponentRegistry {
    /// A registry without kinds, resolving the bundles a `ref` names in `bundles`, and asking
    /// whether the credentials of the components that reach a remote side may be used of
    /// `secrets`.
    pub fn new(
        bundles: Arc<dyn EntityStore<ComponentBundle>>,
        secrets: Arc<SecretManager>,
    ) -> Self {
        Self {
            kinds: HashMap::new(),
            singles: HashMap::new(),
            origin: Origin::Kernel,
            registered_twice: None,
            defaults: HashMap::new(),
            bundles,
            secrets,
        }
    }

    /// A registry with the kernel's own component kinds - the user commands (`command`) and a
    /// channel's moderation (`moderator`) -, resolving the bundles a `ref` names in `bundles`. The
    /// kinds of an agent's components are the agents' library's
    /// (`caelumora_agents::library::AgentsLibrary`, issue 370), those of other libraries and
    /// plugins theirs. A binary passes it to the `KernelBuilder` as it is; a test may register
    /// kinds of its own, such as a stand-in for the model.
    pub fn built_in(
        bundles: Arc<dyn EntityStore<ComponentBundle>>,
        secrets: Arc<SecretManager>,
    ) -> Self {
        let mut registry = Self::new(bundles, secrets);
        command::register_all(&mut registry);
        moderator::register_all(&mut registry);
        registry
    }

    /// The extensions the registered kinds declare they need (`ComponentKind::reads`, `writes`),
    /// each with the name of the kind.
    pub(crate) fn extensions_declared(&self) -> impl Iterator<Item = (&str, Face, TypeKey)> {
        self.kinds.iter().flat_map(|(name, registration)| {
            registration
                .kind
                .extensions()
                .iter()
                .map(move |(face, key)| (name.as_str(), *face, *key))
        })
    }

    /// Refuses what a library registered (`LibraryComponents`, issue 516) and may not: a kind that
    /// provides one of the facets the kernel builds in its own name, from the containers that ask
    /// for `asked` - those facets and, of the kinds a library did not register that provide one,
    /// what they need, on and on -, a single of one of them a library declared, and a kind that
    /// uses a service `of_libraries` does not answer for.
    ///
    /// # Errors
    /// Naming the first such kind or single and what it provides, declares or uses.
    pub(crate) fn keeps_libraries_to_their_side(
        &self,
        asked: &[TypeKey],
        of_libraries: impl Fn(&TypeKey) -> bool,
    ) -> anyhow::Result<()> {
        let kernel = self.built_for(asked);
        let of_kernel = |facet: &TypeKey| kernel.iter().any(|c| c.id == facet.id);
        for (kind, registration) in self.kinds.iter().filter(|(_, r)| r.origin.is_library()) {
            if let Some(facet) = registration.kind.provided().iter().find(|f| of_kernel(f)) {
                anyhow::bail!(
                    "The component kind '{kind}' of {} provides {}, which the kernel builds in its \
                     own name",
                    registration.origin,
                    facet.name()
                );
            }
            if let Some(service) = registration.kind.used().iter().find(|s| !of_libraries(s)) {
                anyhow::bail!(
                    "The component kind '{kind}' of {} uses {}, a service of the kernel",
                    registration.origin,
                    service.name()
                );
            }
        }
        let mut of_library = self.singles.values().filter(|single| single.origin.is_library());
        if let Some(single) = of_library.find(|single| of_kernel(&single.facet)) {
            anyhow::bail!(
                "{} declares {} a single, which the kernel builds in its own name",
                single.origin,
                single.facet.name()
            );
        }
        Ok(())
    }

    /// Refuses a registry in which a kind was registered under a name that was taken, or a single
    /// declared again (issue 521): what a program is built of does not depend on the order its
    /// plugins and libraries register in.
    ///
    /// # Errors
    /// Naming the first such kind or single, and who registered or declared it each time.
    pub(crate) fn registered_once(&self) -> anyhow::Result<()> {
        match &self.registered_twice {
            Some(twice) => anyhow::bail!("{twice}"),
            None => Ok(()),
        }
    }

    /// Makes what is registered from now on `origin`'s, until another is named: the kernel's
    /// unless the `KernelBuilder` names a plugin or a library as it registers it, or a test's
    /// kernel the test (`KernelBuilder::registering_as`).
    pub(crate) fn registering(&mut self, origin: Origin) {
        self.origin = origin;
    }

    /// The facets built for containers that ask for `asked`: those, and what the kinds that are no
    /// library's and provide one of them need, on and on.
    fn built_for(&self, asked: &[TypeKey]) -> Vec<TypeKey> {
        let mut facets = asked.to_vec();
        let mut at = 0;
        while at < facets.len() {
            let facet = facets[at];
            for registration in self.kinds.values().filter(|r| !r.origin.is_library()) {
                if registration.kind.provided().iter().any(|p| p.id == facet.id) {
                    for need in registration.kind.needed() {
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
    pub fn register<F>(&mut self, kind: ComponentKind, build: F)
    where
        F: Fn(&ComponentDescriptor, &ComponentContext) -> ComponentResult<ComponentFacets>
            + Send
            + Sync
            + 'static,
    {
        self.add(kind, factory(build));
    }

    /// Registers `kind` with a factory that waits: for a remote system, or
    /// for other components (`ComponentContext::all`, `one`).
    pub fn register_async<F, Fut>(&mut self, kind: ComponentKind, build: F)
    where
        F: Fn(ComponentDescriptor, ComponentContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ComponentResult<ComponentFacets>> + Send + 'static,
    {
        self.add(kind, async_factory(build));
    }

    /// The kinds a library registers with the registry (issue 516), registered as here. The
    /// `KernelBuilder` marks them as the library's as it registers it, so that the kernel is not
    /// built where one provides a facet the kernel builds in its own name or uses a service of the
    /// kernel.
    pub fn library_components(&mut self) -> LibraryComponents<'_> {
        LibraryComponents::new(Box::new(ForLibrary(self)))
    }

    /// Registers `kind`, unless its name is taken: the first registration is kept then, and the
    /// kernel is not built (`registered_once`).
    fn add(&mut self, kind: ComponentKind, factory: ComponentFactory) {
        match self.kinds.entry(kind.name().to_string()) {
            Entry::Occupied(first) => {
                let twice = format!(
                    "The component kind '{}' is registered by {} and again by {}",
                    first.key(),
                    first.get().origin,
                    self.origin
                );
                self.registered_twice.get_or_insert(twice);
            }
            Entry::Vacant(place) => {
                place.insert(Registration { kind, origin: self.origin, factory });
            }
        }
    }

    /// Makes `T` a facet of which there is exactly one per container, built
    /// from `default_kind` - unless the configuration names another default
    /// (`set_defaults`) - if no component of the container provides it. With
    /// no default, a container that is asked for `T` and provides none fails
    /// to build it (issue 179: a remote agent has no default). Declared
    /// again, the first declaration is kept, and the kernel is not built
    /// (`registered_once`, issue 521).
    pub fn single<T: ?Sized + 'static>(&mut self, default_kind: Option<&str>) {
        self.single_of(TypeKey::of::<T>(), default_kind);
    }

    fn single_of(&mut self, facet: TypeKey, default_kind: Option<&str>) {
        match self.singles.entry(facet.id) {
            Entry::Occupied(first) => {
                let twice = format!(
                    "{} is declared a single by {} and again by {}",
                    facet.name(),
                    first.get().origin,
                    self.origin
                );
                self.registered_twice.get_or_insert(twice);
            }
            Entry::Vacant(place) => {
                let default_kind = default_kind.map(str::to_string);
                place.insert(Single { facet, default_kind, origin: self.origin });
            }
        }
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
    /// provides - for the whole registry (`set_defaults`) or one container
    /// (`ComponentContainer::with_defaults`).
    ///
    /// # Errors
    /// As `set_defaults`.
    pub(super) fn defaults_of(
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
            let registration = self.kinds.get(&node.kind).ok_or_else(|| {
                ComponentError::InvalidConfig(format!(
                    "component default '{}' has the unknown kind '{}'",
                    node.id, node.kind
                ))
            })?;
            registration.kind.check_params(&node.params).map_err(|cause| {
                ComponentError::InvalidConfig(format!(
                    "component default '{}' ({}): {cause}",
                    node.id, node.kind
                ))
            })?;
            let singles: Vec<&Single> = registration
                .kind
                .provided()
                .iter()
                .filter_map(|f| self.singles.get(&f.id))
                .collect();
            if singles.is_empty() {
                return Err(ComponentError::InvalidConfig(format!(
                    "component default '{}' ({}) provides no facet of which there is one per agent",
                    node.id, node.kind
                )));
            }
            for single in singles {
                if let Some(other) = defaults.insert(single.facet.id, node.clone()) {
                    return Err(ComponentError::InvalidConfig(format!(
                        "component defaults '{}' and '{}' both provide {}",
                        other.id,
                        node.id,
                        single.facet.name()
                    )));
                }
            }
        }
        Ok(defaults)
    }

    /// The kind of the component of `config` that provides `T`, a facet of
    /// which there is one - or else of the default built for it - as
    /// configured, without building anything (issue 174); of one that builds
    /// on a default, the default's. `None` if `T` is no such facet, or if
    /// `config` refers to a bundle (`ref`) and none of its own provides `T`:
    /// what that one provides only the bundle in the store tells.
    pub fn kind_of<T: ?Sized + 'static>(&self, config: &ComponentConfig) -> Option<String> {
        let facet = TypeKey::of::<T>();
        if !self.is_single(facet.id) {
            return None;
        }
        let provides = |kind: &str| {
            self.provides(kind).is_some_and(|facets| facets.iter().any(|f| f.id == facet.id))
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
        self.default_of(facet.id).map(|descriptor| descriptor.kind)
    }

    /// Whether `facet` is a facet of which there is one (`single`).
    pub(super) fn is_single(&self, facet: TypeId) -> bool {
        self.singles.contains_key(&facet)
    }

    /// The facets `kind` provides; `None` for a kind that is not registered.
    pub(super) fn provides(&self, kind: &str) -> Option<&[TypeKey]> {
        self.kinds.get(kind).map(|registration| registration.kind.provided())
    }

    /// The facets of others `kind` needs; none for a kind that is not
    /// registered.
    fn needs(&self, kind: &str) -> &[TypeKey] {
        self.kinds.get(kind).map_or(&[], |registration| registration.kind.needed())
    }

    /// What is built for the single `facet` if no component of a container
    /// provides it: the configuration's default, or else the kind it was
    /// declared with, if it has one.
    fn default_of(&self, facet: TypeId) -> Option<ComponentDescriptor> {
        if let Some(descriptor) = self.defaults.get(&facet) {
            return Some(descriptor.clone());
        }
        let kind = self.singles.get(&facet)?.default_kind.as_deref()?;
        Some(ComponentDescriptor::new(kind, kind))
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
    /// As `ComponentContainer::from_config` before it builds anything: `ComponentError::Bundle`,
    /// wrapped with the `ref`, for one `context` may not read or whose store fails;
    /// `ComponentError::DuplicateId`, `ComponentError::UnsupportedKind`,
    /// `ComponentError::InvalidConfig` for two components of a single, one nobody asks for, or one
    /// whose params its kind does not take or finds wrong - wrapped with it, and with the `ref`
    /// that brings it -; `ComponentError::Secret`, wrapped so, for one whose credential `context`
    /// may not use or not send to its endpoint, or whose vault is not configured;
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
    pub(super) async fn plan(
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
                    .provides(&descriptor.kind)
                    .ok_or_else(|| {
                        ComponentError::of_component(
                            node,
                            ComponentError::UnsupportedKind(descriptor.kind.clone()),
                        )
                    })?
                    .to_vec();
                planned.push(Planned { descriptor, provides, brought_by: brought_by.clone() });
            }
        }
        for single in self.singles.values() {
            let providers: Vec<&str> = planned
                .iter()
                .filter(|p| p.provides.iter().any(|f| f.id == single.facet.id))
                .map(|p| p.descriptor.id.as_str())
                .collect();
            if let [first, second, ..] = providers.as_slice() {
                return Err(ComponentError::InvalidConfig(format!(
                    "components '{first}' and '{second}' both provide {}, of which there is one",
                    single.facet.name()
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
    pub(super) fn require_buildable(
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
            let checked = match self.kinds.get(&descriptor.kind) {
                Some(registration) => registration.kind.check_params(&descriptor.params),
                None => Err(ComponentError::UnsupportedKind(descriptor.kind.clone())),
            };
            checked.map_err(|cause| component.wrapped(cause))?;
        }
        Ok(())
    }

    /// Whether the credential of every component of `planned` whose kind reaches a remote side
    /// (`ComponentKind::reaches`) may be used in the name `context` and sent there (issue 310):
    /// for whoever writes a configuration, before the verb, and for its owner as it is built. The
    /// default of a single, built as it is first asked for and not planned, is asked only as its
    /// credential is read - only the operator configures one.
    ///
    /// # Errors
    /// `ComponentError::Secret` for the first whose credential may not, or whose vault is not
    /// configured; `ComponentError::InvalidConfig` for one that names no endpoint - each wrapped
    /// with the component and the `ref` that brings it (`Planned::wrapped`).
    pub(super) async fn require_usable(
        &self,
        planned: &[Planned],
        context: &SecurityContext,
    ) -> ComponentResult<()> {
        let secrets = self.secrets.for_context(context.clone());
        for component in planned {
            let descriptor = &component.descriptor;
            // A kind that is not registered was refused before (`require_params`).
            let Some(registration) = self.kinds.get(&descriptor.kind) else { continue };
            let checked = async {
                match registration.kind.endpoint_of(&descriptor.params)? {
                    Some(endpoint) => Ok(endpoint.require_usable(&secrets).await?),
                    None => Ok(()),
                }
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
                    self.default_for(facet.id, own_defaults).map(|descriptor| descriptor.kind),
                );
            }
            for need in kinds.iter().flat_map(|kind| self.needs(kind)) {
                if !closure.iter().any(|f| f.id == need.id) {
                    closure.push(*need);
                }
            }
        }
        closure
    }

    /// What is built for the single `facet` if no component of a container
    /// with the defaults `own_defaults` provides it: its own default, or
    /// else the registry's (`default_of`).
    pub(super) fn default_for(
        &self,
        facet: TypeId,
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
    ) -> Option<ComponentDescriptor> {
        own_defaults.get(&facet).cloned().or_else(|| self.default_of(facet))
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
            return Ok(vec![self.on_default(node, own_defaults)?]);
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
            .map_err(|cause| ComponentError::Bundle { name: name.to_string(), cause })?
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
                    .on_default(&inner, own_defaults)
                    .map_err(|cause| ComponentError::of_component(&inner, cause)),
                _ => Ok(inner),
            })
            .collect()
    }

    /// `node`, of `kind: "default"`, as the component default it names -
    /// the container's own (`own_defaults`), or else the configuration's -
    /// with the params it gives over the default's: each replaces the
    /// default's of its name whole, so that nothing of the default's stays
    /// beside what it changes - an `endpoint` given takes none of the
    /// default's `auth` along (issue 445). Its kind is the default's; its id,
    /// tags and fail policy are its own.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if its params are not of that form, there is no default of
    /// that id, or the params it gives over the default's are no object.
    fn on_default(
        &self,
        node: &ComponentDescriptor,
        own_defaults: &HashMap<TypeId, ComponentDescriptor>,
    ) -> ComponentResult<ComponentDescriptor> {
        let target: DefaultRef = serde_json::from_value(node.params.clone())
            .map_err(|e| ComponentError::InvalidConfig(e.to_string()))?;
        let base = own_defaults
            .values()
            .chain(self.defaults.values())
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
    pub(super) fn dispatch(
        &self,
        node: ComponentDescriptor,
        services: &Services,
        graph: Arc<dyn ComponentGraph>,
    ) -> ComponentResult<BoxFuture<'static, ComponentResult<ComponentFacets>>> {
        let Some(registration) = self.kinds.get(&node.kind) else {
            return Err(ComponentError::UnsupportedKind(node.kind.clone()));
        };
        let context = ComponentContext::new(
            services.only(registration.kind.used()),
            registration.kind.needed().to_vec(),
            graph,
            node.id.clone(),
        );
        Ok((registration.factory)(node, context))
    }
}

/// The registry as a library registers with it (`ComponentRegistry::library_components`).
struct ForLibrary<'a>(&'a mut ComponentRegistry);

impl ComponentKinds for ForLibrary<'_> {
    fn register(&mut self, kind: ComponentKind, factory: ComponentFactory) {
        self.0.add(kind, factory);
    }

    fn single_of(&mut self, facet: TypeKey, default_kind: Option<&str>) {
        self.0.single_of(facet, default_kind);
    }
}

/// What the tests read of a registry past its own API, behind the feature `test-support` alone,
/// under names of their own - the registry's API is not widened by them.
#[cfg(any(test, feature = "test-support"))]
impl ComponentRegistry {
    /// The names of the kinds registered, for a test that asks something of every one of them.
    pub fn registered_kinds(&self) -> Vec<&str> {
        let mut kinds: Vec<&str> = self.kinds.keys().map(String::as_str).collect();
        kinds.sort_unstable();
        kinds
    }

    /// Whether `T` is declared a single, for a test that declares a stand-in only where nothing
    /// else declares it (`with_unasked_language_model`).
    pub fn declares_single<T: ?Sized + 'static>(&self) -> bool {
        self.is_single(TypeId::of::<T>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use crate::component::BuildContext;
    use async_trait::async_trait;
    use caelumora_api::component::ComponentContainer;
    use caelumora_api::component::Params;
    use caelumora_api::component::Services;
    use caelumora_domain::actor::ActorId;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::component::{ComponentBundle, ComponentBundleId, ComponentFailPolicy};
    use caelumora_domain::query::{Page, Query};
    use caelumora_domain::remote::RemoteEndpoint;
    use caelumora_domain::removal::{Removal, RemovalId};
    use caelumora_domain::scope::ScopeField;
    use caelumora_domain::secret::SecretError;
    use caelumora_domain::security::SecurityAttributes;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::store::{StoreError, StoreResult};
    use caelumora_domain::user::UserId;
    use caelumora_security::{OwnershipPolicy, Policies};
    use caelumora_store::{Deleted, EntityStores, Persistence};
    use serde::Deserialize;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Debug)]
    struct MarkerImpl;
    impl Marker for MarkerImpl {}

    /// A store holding the global bundles `name`, each the list `nodes`.
    async fn store_with(
        bundles: &[(&str, &[(&str, &str)])],
    ) -> Arc<dyn EntityStore<ComponentBundle>> {
        let store = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .component_bundles;
        for (name, nodes) in bundles {
            store
                .create(&SecurityContext::default(), &mut bundle(name, config(nodes)))
                .await
                .unwrap();
        }
        store
    }

    /// The global bundle `name` of `components`.
    fn bundle(name: &str, components: ComponentConfig) -> ComponentBundle {
        ComponentBundle::new(
            ScopedName::new(name, Scope::GlobalScope).unwrap(),
            components,
            SecurityAttributes::systems(),
        )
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
        let mut registry = ComponentRegistry::new(store, no_secrets());
        registry.register(
            ComponentKind::new("counter").provides::<dyn Marker>(),
            move |_node, _context| {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn Marker>(Arc::new(MarkerImpl));
                Ok(facets)
            },
        );
        let registry = Arc::new(registry);
        let config = ComponentConfig { component_nodes: vec![reference("ref", "shared-marker")] };

        let container_a = registry.build(&config, ASKED, &test_context()).await.unwrap();
        let container_b = registry.build(&config, ASKED, &test_context()).await.unwrap();

        assert_eq!(
            build_count.load(Ordering::SeqCst),
            2,
            "each ref must build fresh, not reuse a cached instance"
        );
        assert!(!Arc::ptr_eq(
            &container_a.get_all::<dyn Marker>(None).unwrap()[0].facet,
            &container_b.get_all::<dyn Marker>(None).unwrap()[0].facet
        ));
    }

    /// A registry of the kind `named`, whose components are named by their
    /// id, resolving references in `store`.
    fn named_registry(store: Arc<dyn EntityStore<ComponentBundle>>) -> Arc<ComponentRegistry> {
        let mut registry = ComponentRegistry::new(store, no_secrets());
        registry.register(ComponentKind::new("named").provides::<dyn Named>(), |node, _| {
            Ok(named(&node.id))
        });
        Arc::new(registry)
    }

    fn names(container: &ComponentContainer) -> Vec<String> {
        container.get_all::<dyn Named>(None).unwrap().iter().map(|c| c.name()).collect()
    }

    #[tokio::test]
    async fn a_ref_stands_for_its_components_in_their_order_where_it_is_written() {
        let store = store_with(&[("basics", &[("stop", "named"), ("notes", "named")])]).await;
        let registry = named_registry(store);
        let config = ComponentConfig {
            component_nodes: vec![
                descriptor("prompt", "named", json!(null)),
                reference("basics", "basics"),
                descriptor("memory", "named", json!(null)),
            ],
        };

        let container = registry.build(&config, ASKED, &test_context()).await.unwrap();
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
        let registry = named_registry(store);
        let notes = || descriptor("notes", "named", json!(null));

        for (nodes, named) in [
            (vec![reference("basics", "basics"), notes()], "basics"),
            (vec![notes(), reference("basics", "basics")], "basics"),
            (vec![reference("basics", "basics"), reference("more", "more")], "more"),
            (vec![reference("basics", "basics"), reference("again", "basics")], "again"),
        ] {
            let error = registry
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
        let registry = named_registry(
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
                .unwrap()
                .component_bundles,
        );
        let config =
            ComponentConfig { component_nodes: vec![reference("ref-a", "does-not-exist")] };
        let error = registry.build(&config, ASKED, &test_context()).await.unwrap_err();
        assert!(
            matches!(
                causes(&error)[..],
                [ComponentError::Build { .. }, ComponentError::Bundle { .. }]
            ),
            "{error}"
        );
        assert!(error.is_unavailable(), "through the component it was building");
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
        let registry = named_registry(Arc::new(Failing));
        let config = ComponentConfig { component_nodes: vec![reference("ref-a", "tools")] };
        let error = registry.build(&config, ASKED, &test_context()).await.unwrap_err();
        assert!(
            matches!(
                causes(&error)[..],
                [
                    ComponentError::Build { .. },
                    ComponentError::Bundle { cause: StoreError::Backend(_), .. }
                ]
            ),
            "{error}"
        );
        assert!(!error.is_unavailable(), "the store failed");
    }

    /// A `ref` names a bundle by its name in exactly its scope, the global
    /// one unless it names another (issue 455), and by nothing else.
    #[tokio::test]
    async fn a_ref_names_a_bundle_in_exactly_its_scope() {
        let store = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .component_bundles;
        let user_id = UserId::new();
        let mut own = ComponentBundle::new(
            ScopedName::new("mine", Scope::UserScope { user_id }).unwrap(),
            config(&[("stop", "named")]),
            SecurityAttributes::owned_by(ActorId::User(user_id)),
        );
        store.create(&SecurityContext::default(), &mut own).await.unwrap();
        let registry = named_registry(store);
        let built = |params: Value| {
            let config = ComponentConfig {
                component_nodes: vec![descriptor("ref", BUNDLE_REF_KIND, params)],
            };
            let registry = Arc::clone(&registry);
            async move { registry.build(&config, ASKED, &test_context()).await }
        };

        let found =
            built(json!({ "name": "mine", "scope": { "UserScope": { "user_id": user_id } } }))
                .await
                .unwrap();
        assert_eq!(names(&found), ["stop"], "in the scope it names");
        let global = built(json!({ "name": "mine" })).await.unwrap_err();
        assert!(
            global.is_unavailable(),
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
        let store = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .component_bundles;
        let nested = ComponentConfig {
            component_nodes: vec![
                descriptor("plain", "named", json!(null)),
                reference("inner", "b"),
            ],
        };
        store.create(&SecurityContext::default(), &mut bundle("a", nested)).await.unwrap();
        let registry = named_registry(store);
        let config = ComponentConfig { component_nodes: vec![reference("ref-a", "a")] };
        let error = registry.build(&config, ASKED, &test_context()).await.unwrap_err();
        assert!(
            matches!(
                causes(&error)[..],
                [ComponentError::Build { .. }, ComponentError::InvalidConfig(_)]
            ),
            "{error}"
        );
        assert!(error.to_string().contains("'inner'"), "names the ref within: {error}");
    }

    /// Issue 515: a parameter a kind does not take is refused, naming the component and the
    /// parameter, whether the kind takes parameters or not - before anything is built, and before a
    /// configuration that names it is written; also one of a component a `ref` brings.
    #[tokio::test]
    async fn a_parameter_a_kind_does_not_take_is_refused_before_anything_is_built() {
        let store = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .component_bundles;
        let shared = ComponentConfig {
            component_nodes: vec![descriptor("within", "declared", json!({ "keep": 0.5 }))],
        };
        store.create(&SecurityContext::default(), &mut bundle("shared", shared)).await.unwrap();
        let (choices, built) = choices();
        let registry = Arc::new(ComponentRegistry { bundles: store, ..choices });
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
                registry.build(&config, ASKED, &test_context()).await.expect_err("not taken");
            let written = registry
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
            fn check(&self) -> ComponentResult<()> {
                if self.limit == 0 {
                    return Err(ComponentError::InvalidConfig(
                        "parameter 'limit' must be at least 1".to_string(),
                    ));
                }
                Ok(())
            }
        }
        let (mut registry, built) = choices();
        let counted = Arc::clone(&built);
        registry.register(
            ComponentKind::new("bounded").params::<BoundedParams>().provides::<dyn Choice>(),
            move |descriptor, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn Choice>(Arc::new(Name(descriptor.id.clone())));
                Ok(facets)
            },
        );
        let registry = Arc::new(registry);
        let config = ComponentConfig {
            component_nodes: vec![descriptor("mine", "bounded", json!({ "limit": 0 }))],
        };
        for refused in [
            registry
                .build(&config, ASKED, &test_context())
                .await
                .map(|_| ())
                .expect_err("not built"),
            registry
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

    /// A registry of `part`, providing `Named` and counting how often it is
    /// built; `stray`, providing `Other`; `picky`, providing `Named` and
    /// needing `Choice`; and the single `Choice`, whose default kind
    /// `choosing` needs `Other`, and `other`, which needs nothing.
    fn needing() -> (Arc<ComponentRegistry>, Arc<AtomicUsize>) {
        let mut registry = ComponentRegistry::new(
            EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
                .unwrap()
                .component_bundles,
            no_secrets(),
        );
        let built = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&built);
        let choice = |id: &str| {
            ComponentFacets::empty().with(Arc::new(Name(id.to_string())) as Arc<dyn Choice>)
        };
        registry.register(
            ComponentKind::new("part").provides::<dyn Named>(),
            move |descriptor, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(named(&descriptor.id))
            },
        );
        registry.register(ComponentKind::new("stray").provides::<dyn Other>(), |descriptor, _| {
            Ok(ComponentFacets::empty()
                .with(Arc::new(Name(descriptor.id.clone())) as Arc<dyn Other>))
        });
        registry.register_async(
            ComponentKind::new("picky").provides::<dyn Named>().needs::<dyn Choice>(),
            |descriptor, context| async move {
                context.one::<dyn Choice>().await?;
                Ok(named(&descriptor.id))
            },
        );
        registry.register_async(
            ComponentKind::new("choosing").provides::<dyn Choice>().needs::<dyn Other>(),
            move |descriptor, context| async move {
                context.all::<dyn Other>().await?;
                Ok(choice(&descriptor.id))
            },
        );
        registry.register(
            ComponentKind::new("other").provides::<dyn Choice>(),
            move |descriptor, _| Ok(choice(&descriptor.id)),
        );
        registry.single::<dyn Choice>(Some("choosing"));
        (Arc::new(registry), built)
    }

    /// A component that provides nothing its owner asks for, nor anything
    /// a component it asks for needs, is refused before anything is built
    /// (issue 337) - named by the entry that brings it, a `ref` too.
    #[tokio::test]
    async fn a_component_nobody_asks_for_is_refused_before_anything_is_built() {
        let (registry, built) = needing();
        let error = registry
            .build(&config(&[("a", "part"), ("tracker", "stray")]), NAMED, &test_context())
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
        let mut through_ref = ComponentRegistry::new(store, no_secrets());
        through_ref.register(ComponentKind::new("stray").provides::<dyn Other>(), |_, _| {
            unreachable!("refused before it is built")
        });
        let error = (Arc::new(through_ref))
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
        let (registry, _) = needing();
        let refused = registry.build(&config(&[("mine", "other")]), NAMED, &test_context()).await;
        assert!(refused.is_err(), "nobody asks for Choice");

        let container = registry
            .build(&config(&[("picky", "picky"), ("mine", "other")]), NAMED, &test_context())
            .await
            .expect("picky needs Choice");
        assert_eq!(container.get_all::<dyn Named>(None).unwrap().len(), 1);

        registry
            .build(&config(&[("picky", "picky"), ("stray", "stray")]), NAMED, &test_context())
            .await
            .expect("the default of Choice needs Other");
        let error = registry
            .build(
                &config(&[("picky", "picky"), ("mine", "other"), ("stray", "stray")]),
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

    #[tokio::test]
    async fn the_configuration_replaces_a_default_for_every_container() {
        let (mut registry, built) = choices();
        registry
            .set_defaults(&config(&[("configured", "other")]))
            .expect("replaces the default of Choice");
        let registry = Arc::new(registry);

        let container = registry.build(&config(&[]), ASKED, &test_context()).await.unwrap();
        assert_eq!(container.one::<dyn Choice>().await.unwrap().id, "configured");
        assert_eq!(built.load(Ordering::SeqCst), 0, "the built-in default is not built");
    }

    #[test]
    fn the_kind_of_a_single_is_told_from_the_configuration_without_building_it() {
        let (mut registry, built) = choices();
        assert_eq!(
            registry.kind_of::<dyn Choice>(&config(&[("a", "part"), ("mine", "other")])).as_deref(),
            Some("other")
        );
        assert_eq!(
            registry.kind_of::<dyn Choice>(&config(&[("a", "part")])).as_deref(),
            Some("declared"),
            "the default if none provides it"
        );
        assert_eq!(
            registry.kind_of::<dyn Choice>(&config(&[("shared", BUNDLE_REF_KIND)])),
            None,
            "one of a bundle might provide it"
        );
        assert_eq!(
            registry.kind_of::<dyn Named>(&config(&[("a", "part")])),
            None,
            "of Named there may be any number"
        );
        registry.set_defaults(&config(&[("configured", "other")])).unwrap();
        assert_eq!(
            registry.kind_of::<dyn Choice>(&config(&[])).as_deref(),
            Some("other"),
            "the configured default"
        );
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing is built");
    }

    #[test]
    fn a_default_the_configuration_cannot_use_is_refused() {
        let (mut registry, _) = choices();
        for (nodes, expected) in [
            (config(&[("x", BUNDLE_REF_KIND)]), "cannot be a ref"),
            (config(&[("x", "unknown")]), "unknown kind 'unknown'"),
            (config(&[("x", "part")]), "provides no facet of which there is one"),
            (config(&[("x", "other"), ("y", "declared")]), "'x' and 'y' both provide Choice"),
            (config(&[("x", COMPONENT_DEFAULT_KIND)]), "cannot build on a default"),
            (config(&[("x", "other"), ("x", "part")]), "two component defaults have the id 'x'"),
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

    /// An entry that builds on the default `target` with `params` over its own.
    fn on_default(id: &str, target: &str, params: Value) -> ComponentDescriptor {
        descriptor(id, COMPONENT_DEFAULT_KIND, json!({ "id": target, "params": params }))
    }

    /// A component that builds on a default (issue 445) is the default's
    /// kind, with the default's params and its own over them - each of
    /// its own replacing the default's of its name whole - and its own id,
    /// tags and fail policy.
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
        let registry = Arc::new(registry);
        let mine = ComponentDescriptor {
            fail_policy: ComponentFailPolicy::FailClosed,
            tags: vec!["mine".to_string()],
            ..on_default(
                "mine",
                "model",
                json!({ "endpoint": { "url": "http://elsewhere" }, "prompt_texts": "gemma4" }),
            )
        };
        let container = registry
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
            json!({ "model": "big", "endpoint": { "url": "http://elsewhere" }, "prompt_texts": "gemma4" }),
            "no auth beside the endpoint given"
        );
        assert_eq!(
            (resolved.tags, resolved.fail_policy),
            (vec!["mine".to_string()], ComponentFailPolicy::FailClosed),
            "its own"
        );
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

    /// The default is found among the container's own defaults first, then
    /// the configuration's; within a bundle as where it is written.
    #[tokio::test]
    async fn a_component_builds_on_the_containers_own_default_and_within_a_ref_as_well() {
        let store = EntityStores::open(&Persistence::in_memory(), &Policies::permitting_all())
            .unwrap()
            .component_bundles;
        let mut shared = bundle(
            "shared",
            ComponentConfig { component_nodes: vec![on_default("listed", "model", json!(null))] },
        );
        store.create(&SecurityContext::default(), &mut shared).await.unwrap();
        let (choices, _) = choices();
        let mut registry = ComponentRegistry { bundles: store, ..choices };
        registry.set_defaults(&config(&[("model", "other")])).unwrap();
        let registry = Arc::new(registry);
        let kinds = |container: &ComponentContainer| {
            container
                .components()
                .component_nodes
                .into_iter()
                .map(|node| (node.id, node.kind))
                .collect::<Vec<_>>()
        };

        let own = registry
            .build_with_defaults(
                &ComponentConfig {
                    component_nodes: vec![on_default("mine", "model", json!(null))],
                },
                &config(&[("model", "declared")]),
                ASKED,
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(
            kinds(&own),
            [("mine".to_string(), "declared".to_string())],
            "the container's own first"
        );
        let listed = registry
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

    #[tokio::test]
    async fn a_component_built_on_a_default_that_cannot_be_had_is_refused_naming_it() {
        let (mut registry, _) = choices();
        registry.set_defaults(&config(&[("model", "other")])).unwrap();
        let registry = Arc::new(registry);
        for (params, expected) in [
            (json!({ "id": "missing" }), "there is no component default 'missing'"),
            (json!({ "id": "model", "parms": {} }), "unknown field `parms`"),
            (json!({ "id": "model", "params": { "modell": "big" } }), "invalid parameter 'modell'"),
        ] {
            let config = ComponentConfig {
                component_nodes: vec![descriptor("mine", COMPONENT_DEFAULT_KIND, params)],
            };
            let error = registry.build(&config, ASKED, &test_context()).await.expect_err(expected);
            assert!(
                matches!(&error, ComponentError::Build { component, .. } if component == "mine"),
                "{error}"
            );
            assert!(error.to_string().contains(expected), "{error}");
        }
        let (mut registry, _) = choices();
        registry.set_defaults(&config(&[("model", "other")])).unwrap();
        let error = (Arc::new(registry))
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

    /// A kind registered under a name that is taken, and a single declared again, keep the first
    /// and refuse the registry, naming who made both (issue 521).
    #[test]
    fn what_is_registered_again_keeps_the_first_and_refuses_the_registry() {
        let (mut registry, _) = choices();
        registry.registered_once().expect("everything once");

        registry.registering(Origin::Plugin("late"));
        registry.single::<dyn Choice>(None);
        assert_eq!(
            registry.kind_of::<dyn Choice>(&config(&[])).as_deref(),
            Some("declared"),
            "the first declaration kept"
        );
        let refused = registry.registered_once().expect_err("declared twice").to_string();
        assert_eq!(
            refused, "Choice is declared a single by the kernel and again by the plugin late",
            "{refused}"
        );

        let (mut registry, _) = choices();
        registry.registering(Origin::Library("late"));
        registry.register(ComponentKind::new("part"), |_, _| unreachable!("never registered"));
        assert!(registry.provides("part").is_some_and(|facets| !facets.is_empty()), "the first");
        let refused = registry.registered_once().expect_err("registered twice").to_string();
        assert_eq!(
            refused,
            "The component kind 'part' is registered by the kernel and again by the library late",
            "{refused}"
        );
    }

    /// What a kind that reaches a remote side is configured with: where it reaches it, which only
    /// the registry reads here.
    #[derive(Deserialize)]
    struct Reaching {
        #[expect(dead_code, reason = "read by the registry (`ComponentKind::endpoint_of`)")]
        endpoint: RemoteEndpoint,
    }

    impl Params for Reaching {}

    /// Issue 310: whoever writes a configuration, and the owner it is built for, may use the
    /// credential of each component that reaches a remote side and send it there - asked before
    /// anything is built, without reading it.
    #[tokio::test]
    async fn a_credential_that_may_not_be_used_or_sent_there_is_refused_before_anything_is_built() {
        let secrets = Arc::new(SecretManager::of_test_vaults(Arc::new(OwnershipPolicy::new())));
        let mut registry = ComponentRegistry::new(store_with(&[]).await, secrets);
        let built = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&built);
        registry.register(
            ComponentKind::new("reaching").params::<Reaching>().reaches().provides::<dyn Marker>(),
            move |_, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut facets = ComponentFacets::empty();
                facets.insert::<dyn Marker>(Arc::new(MarkerImpl));
                Ok(facets)
            },
        );
        let registry = Arc::new(registry);
        let reaching = |url: &str, secret: &str| {
            let auth = json!({ "type": "bearer", "secret": secret });
            let params = json!({ "endpoint": { "url": url, "auth": auth } });
            ComponentConfig { component_nodes: vec![descriptor("remote", "reaching", params)] }
        };
        let alice = SecurityContext::new(
            ActorId::User(UserId::new()),
            SessionId::default(),
            ChannelId::default(),
        );
        let refused = |result: ComponentResult<()>| match result {
            Ok(()) => None,
            Err(ComponentError::Build { cause, .. }) => match *cause {
                ComponentError::Secret(SecretError::PermissionDenied { .. }) => Some("not hers"),
                ComponentError::Secret(SecretError::NotSentTo { .. }) => Some("not sent there"),
                ComponentError::Secret(SecretError::UnknownVault(_)) => Some("no such vault"),
                other => panic!("refused otherwise: {other}"),
            },
            Err(other) => panic!("refused otherwise: {other}"),
        };
        let written = |config: ComponentConfig, context: SecurityContext| {
            let registry = Arc::clone(&registry);
            async move { refused(registry.require_acceptable(&config, ASKED, &context).await) }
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
        let building = registry.build(&withheld, ASKED, &context).await.map(drop);
        assert_eq!(refused(building), Some("not hers"), "in the owner's name, as it is built");
        assert_eq!(built.load(Ordering::SeqCst), 0, "nothing built");
    }
}
