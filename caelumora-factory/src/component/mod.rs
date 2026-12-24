//! What a component is declared, configured and built as (`ComponentKind`): its kind with its
//! factory and the parameters it takes, and what a component is built with and held as.
//!
//! A kind is registered with its factory (`ComponentKind`, `ComponentFactory`), a library's through
//! `LibraryComponents`, the kinds a plugin of the platform brings as `ComponentFactories`, and its
//! components are written down (`ComponentConfig`). The registry holds the kinds and the singles
//! with their defaults (`ComponentRegistry`). A configuration is planned and checked against them
//! (`ComponentPlan`), the bundles its `ref`s name given by `Bundles`, and the graph builds a plan
//! on demand: a component is built with a `ComponentContext`, its owner holds the graph as a
//! `ComponentContainer` and is handed a built component as one of its facets (`ComponentImpl`).
//! What building one fails with is a `ComponentError`.
//!
//! Components are wired the way Spring Boot wires beans: a component kind declares, when it is
//! registered, which facets it provides; what a component needs, its factory asks its context for
//! by type while it is built (`context.all::<dyn PromptProvider>()`), which builds the components
//! that provide it on demand. Nothing is wired by hand, so nothing can be forgotten.
//!
//! Of most facets there may be any number. Of some there is exactly one per container
//! (`ComponentRegistry::single`, such as what assembles the model's context): two components
//! providing one are an error, and if none does, a default is built when it is first asked for,
//! the configuration's (`ComponentRegistry::set_defaults`) or else the kind registered in code.

mod config;
mod container;
mod plan;
mod registry;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use config::{ComponentConfig, ComponentDescriptor, ComponentFailPolicy};
pub use container::Graph;
pub use plan::{Bundles, ComponentPlan, Planned};
pub use registry::{ComponentRegistry, BUNDLE_REF_KIND, COMPONENT_DEFAULT_KIND};

use crate::error::{FactoryError, RegisteredTwice};
use crate::params::{NoParams, Params};
use crate::service::service_of;
use crate::type_map::{TypeKey, TypeMap};
use async_trait::async_trait;
use caelumora_commons::error::describe_chain;
use futures::future::BoxFuture;
use serde_json::Value;
use std::error::Error;
use std::fmt::{self, Debug};
use std::future::{self, Future};
use std::ops::Deref;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum ComponentError {
    #[error("unsupported component kind: {0}")]
    UnsupportedKind(String),
    #[error("duplicate component id: {0}")]
    DuplicateId(String),
    /// Two components need each other: `component` asked for `facet`,
    /// which `other` provides - and `other` is still being built, waiting
    /// for `component` or for something that waits for it.
    #[error("component '{component}' needs the {facet} of component '{other}', which is being built and needs it in turn")]
    Cycle { component: String, facet: String, other: String },
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    /// What a component or its builder could not have of another subject, as `0` says.
    #[error("{0}")]
    Failed(#[source] Box<dyn Error + Send + Sync>),
    /// A component asked for a service its kind does not declare it uses, or one its graph is not
    /// built with.
    #[error("the {0} is not a service offered to the component")]
    NoService(String),
    /// A facet was asked for that was not declared: by a component, one its
    /// kind does not declare it needs (`ComponentKind::needs`); by the owner
    /// of a container, one it was not built for (issue 337).
    #[error("{0} is not among the facets declared to be asked for")]
    Undeclared(String),
    /// The component bundle a `ref` names cannot be read: gone, withdrawn from the reader, or its
    /// store failed, as `cause` says. `cause` is the error of the store of bundles (`StoreError`).
    #[error("component bundle '{name}' cannot be read: {cause}")]
    Bundle {
        name: String,
        #[source]
        cause: Box<dyn Error + Send + Sync>,
    },
    /// A component of a graph could not be built. Wraps whatever went wrong
    /// with the component's id and kind, so that the message names the
    /// offending component on its own (issue 02).
    #[error("component '{component}' ({kind}) cannot be built: {cause}")]
    Build {
        component: String,
        kind: String,
        #[source]
        cause: Box<ComponentError>,
    },
    /// The kinds of components are not bound yet: a builder was asked before the registry of the
    /// kinds was made.
    #[error("the kinds of components are not bound yet")]
    NoKinds,
}

impl ComponentError {
    /// The error for `facet`, asked for as one of which there is one, which it is not.
    pub fn not_single(facet: TypeKey) -> Self {
        Self::InvalidConfig(format!("{} is not a facet of which there is one", facet.name()))
    }

    /// `cause`, as what went wrong with the component `entry` (`Build`).
    pub fn of_component(entry: &ComponentDescriptor, cause: ComponentError) -> Self {
        Self::Build {
            component: entry.id.clone(),
            kind: entry.kind.clone(),
            cause: Box::new(cause),
        }
    }
}

/// What could not be made of a configuration is a component that could not be built: its
/// parameters invalid, or a service it asks for not offered to it.
impl From<FactoryError> for ComponentError {
    fn from(error: FactoryError) -> Self {
        match error {
            FactoryError::InvalidParams(message) => Self::InvalidConfig(message),
            FactoryError::NoService(service) => Self::NoService(service),
        }
    }
}

pub type ComponentResult<T> = Result<T, ComponentError>;

/// Whether `T` is among the facets `declared` to be asked for.
///
/// # Errors
/// `ComponentError::Undeclared` if it is not.
fn require_declared<T: ?Sized + 'static>(declared: &[TypeKey]) -> ComponentResult<()> {
    let facet = TypeKey::of::<T>();
    if declared.iter().any(|f| f.id == facet.id) {
        Ok(())
    } else {
        Err(ComponentError::Undeclared(facet.name()))
    }
}

/// A built component as one of its facets: the facet with the component's id
/// and fail policy. It dereferences to the facet, so that the facet's methods
/// are called on it directly; `facet` is needed only for the `Arc` itself.
#[derive(Debug, Clone)]
pub struct ComponentImpl<T>
where
    T: ?Sized + Send + Sync,
{
    pub id: String,
    pub fail_policy: ComponentFailPolicy,
    pub facet: Arc<T>,
}

impl<T> ComponentImpl<T>
where
    T: ?Sized + Send + Sync,
{
    /// `result` of a call of the facet, as the component's fail policy
    /// says: a failure fails the caller if the component fails closed - the
    /// caller names it with the component, in the error type of the facet's
    /// caller (`ContextError::Component`); if it fails open, it is logged
    /// and the component's part left out - `None`.
    ///
    /// # Errors
    /// The failure of a component that fails closed.
    pub fn apply_fail_policy<R, E: Error + 'static>(
        &self,
        result: Result<R, E>,
    ) -> Result<Option<R>, E> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(e) => match self.fail_policy {
                ComponentFailPolicy::FailOpen => {
                    tracing::warn!(
                        "Component '{}' failed and is left out, as it fails open: {}",
                        self.id,
                        describe_chain(&e)
                    );
                    Ok(None)
                }
                ComponentFailPolicy::FailClosed => Err(e),
            },
        }
    }
}

impl<T> Deref for ComponentImpl<T>
where
    T: ?Sized + Send + Sync,
{
    type Target = T;

    fn deref(&self) -> &T {
        &self.facet
    }
}

/// The facets a component provides, by type.
pub type ComponentFacets = TypeMap;

/// The services a graph of components is built with, by type: the policies, the secrets, the
/// managers components use and what the plugins and the libraries provide. A component is given
/// those its kind uses (`ComponentKind::uses`).
pub type Services = TypeMap;

/// A component kind as it is registered: its name, the parameters it takes and the values of a type
/// extracted of them, the facets it provides, the services it uses, the facets of others it needs
/// and the extensions it reads and writes by - which is how a component's params are checked and
/// the remote sides they name found, components that provide a facet are found, what a container
/// accepts is known, a kernel that lacks an extension is refused and a credential that may not be
/// used is refused, before anything is built. The container checks that the factory kept to it.
#[derive(Clone)]
pub struct ComponentKind {
    name: String,
    params: Arc<ParamsCheck>,
    /// The type of the parameters it takes, which its extractions read.
    params_of: TypeKey,
    /// How the values of each type are extracted of its params, by the type of the extraction
    /// (`Extraction`).
    extractions: TypeMap,
    provides: Vec<TypeKey>,
    uses: Vec<TypeKey>,
    needs: Vec<TypeKey>,
    extensions: Vec<(Face, TypeKey)>,
}

/// How the params of a component of a kind are checked: read as the parameters the kind declared
/// (`ComponentKind::params`), which check their values (`Params::check`).
type ParamsCheck = dyn Fn(&Value) -> ComponentResult<()> + Send + Sync;

/// How the values of `T` are extracted of the params of a component of a kind
/// (`ComponentKind::extracts`).
type Extraction<T> = dyn Fn(&Value) -> ComponentResult<Vec<T>> + Send + Sync;

/// Checks params by reading them as a `C`.
fn checking<C: Params + 'static>() -> Arc<ParamsCheck> {
    Arc::new(|params| C::read(params).map(drop).map_err(ComponentError::from))
}

/// Shown without how its params are read and extracted, which are functions.
impl Debug for ComponentKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentKind")
            .field("name", &self.name)
            .field("params", &self.params_of)
            .field("extracts", &self.extractions.names())
            .field("provides", &self.provides)
            .field("uses", &self.uses)
            .field("needs", &self.needs)
            .field("extensions", &self.extensions)
            .finish_non_exhaustive()
    }
}

impl ComponentKind {
    /// What the configuration names it by.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether `params` are those of one of its components, read as it declared them and checked
    /// (`params`).
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig`, naming the parameter, if they are not.
    pub fn check_params(&self, params: &Value) -> ComponentResult<()> {
        (self.params)(params)
    }

    /// The facets it provides (`provides`).
    pub fn provided(&self) -> &[TypeKey] {
        &self.provides
    }

    /// The services it uses (`uses`).
    pub fn used(&self) -> &[TypeKey] {
        &self.uses
    }

    /// The facets of other components it needs (`needs`).
    pub fn needed(&self) -> &[TypeKey] {
        &self.needs
    }

    /// The extensions it reads and writes by (`reads`, `writes`).
    pub fn extensions(&self) -> &[(Face, TypeKey)] {
        &self.extensions
    }

    /// The values of `T` extracted of `params`, as its declaration finds them (`extracts`): none
    /// for a kind that declares none of `T`.
    ///
    /// # Errors
    /// As `check_params`, for a kind that declares values of `T`.
    pub fn extracted<T: 'static>(&self, params: &Value) -> ComponentResult<Vec<T>> {
        match self.extractions.get::<Extraction<T>>() {
            Some(extraction) => extraction(params),
            None => Ok(Vec::new()),
        }
    }

    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            params: checking::<NoParams>(),
            params_of: TypeKey::of::<NoParams>(),
            extractions: TypeMap::empty(),
            provides: Vec::new(),
            uses: Vec::new(),
            needs: Vec::new(),
            extensions: Vec::new(),
        }
    }

    /// Declares that components of this kind take the parameters `C` (`Params`), which their
    /// factory reads with `Params::read`. A kind that declares none takes none. The kernel checks a
    /// component's params before anything is built. The last declaration stands, as `declaring`
    /// says.
    pub fn params<C: Params + 'static>(mut self) -> Self {
        self.declaring::<C>();
        self
    }

    /// Declares that components of this kind take the parameters `C`, as `params` does, of which
    /// `found` extracts the values of `T` (`extracted`). The last declaration stands, as
    /// `declaring` says, and so does the last of one `T`.
    pub fn extracts<C, T>(mut self, found: fn(&C) -> Vec<&T>) -> Self
    where
        C: Params + 'static,
        T: Clone + 'static,
    {
        self.declaring::<C>();
        let extraction: Arc<Extraction<T>> = Arc::new(move |params| {
            let read = C::read(params)?;
            Ok(found(&read).into_iter().cloned().collect())
        });
        self.extractions.insert(extraction);
        self
    }

    /// Takes the parameters `C`. Of others declared before, what was extracted goes with them,
    /// since it reads them: the last declaration of the parameters stands.
    fn declaring<C: Params + 'static>(&mut self) {
        let of = TypeKey::of::<C>();
        if self.params_of != of {
            self.params = checking::<C>();
            self.params_of = of;
            self.extractions = TypeMap::empty();
        }
    }

    /// Declares that components of this kind provide `T`.
    pub fn provides<T: ?Sized + 'static>(mut self) -> Self {
        self.provides.push(TypeKey::of::<T>());
        self
    }

    /// Declares that components of this kind use the service `T`: their factory is given it
    /// (`ComponentContext::service`), and none it does not declare.
    pub fn uses<T: ?Sized + 'static>(mut self) -> Self {
        self.uses.push(TypeKey::of::<T>());
        self
    }

    /// Declares that components of this kind need the facet `T` of others:
    /// their factory may ask for it (`ComponentContext::all`, `one`), and
    /// for none it does not declare; and a container that accepts them
    /// accepts components that provide it (issue 337).
    pub fn needs<T: ?Sized + 'static>(mut self) -> Self {
        self.needs.push(TypeKey::of::<T>());
        self
    }

    /// Declares that components of this kind read by the reader `T` a plugin binds to the work they
    /// serve (`KernelBuilder::extend_readers`, issue 516): the kernel is not built where no plugin
    /// binds it.
    pub fn reads<T: ?Sized + 'static>(mut self) -> Self {
        self.extensions.push((Face::Reader, TypeKey::of::<T>()));
        self
    }

    /// Declares that components of this kind act by the writer `T` a plugin binds to the work they
    /// serve (`KernelBuilder::extend_writers`), as `reads` declares a reader.
    pub fn writes<T: ?Sized + 'static>(mut self) -> Self {
        self.extensions.push((Face::Writer, TypeKey::of::<T>()));
        self
    }
}

/// What builds a component of a kind: from its entry of the configuration and the context it is
/// given, its facets - waiting, if it needs to, for a remote system or for other components.
pub type ComponentFactory = Box<
    dyn Fn(
            ComponentDescriptor,
            ComponentContext,
        ) -> BoxFuture<'static, ComponentResult<ComponentFacets>>
        + Send
        + Sync,
>;

/// The factory of `build`, which builds without waiting.
pub fn factory<F>(build: F) -> ComponentFactory
where
    F: Fn(&ComponentDescriptor, &ComponentContext) -> ComponentResult<ComponentFacets>
        + Send
        + Sync
        + 'static,
{
    Box::new(move |descriptor, context| {
        let built = build(&descriptor, &context);
        Box::pin(future::ready(built))
    })
}

/// The factory of `build`, which waits: for a remote system, or for other components
/// (`ComponentContext::all`, `one`).
pub fn async_factory<F, Fut>(build: F) -> ComponentFactory
where
    F: Fn(ComponentDescriptor, ComponentContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ComponentResult<ComponentFacets>> + Send + 'static,
{
    Box::new(move |descriptor, context| Box::pin(build(descriptor, context)))
}

/// The kinds of components a library registers with (issue 516): the kernel's registry. The kernel
/// marks what a library registers as the library's as it registers the library, so that the kernel
/// is not built where one provides a facet the kernel builds in its own name or uses a service of
/// the kernel.
pub trait ComponentKinds {
    /// Registers `kind`, built by `factory`.
    ///
    /// # Errors
    /// `RegisteredTwice` if a kind of its name is registered already: the first is kept.
    fn register(
        &mut self,
        kind: ComponentKind,
        factory: ComponentFactory,
    ) -> Result<(), RegisteredTwice>;

    /// Makes `facet` one of which there is exactly one per container, built from `default_kind`
    /// where no component provides it, as a library declares it.
    ///
    /// # Errors
    /// `RegisteredTwice` if `facet` is declared a single already: the first declaration is kept.
    fn single_of(
        &mut self,
        facet: TypeKey,
        default_kind: Option<&str>,
    ) -> Result<(), RegisteredTwice>;
}

/// The component kinds a plugin of the platform brings, each with its factory: what it provides to
/// the service that collects them, which registers them (`ComponentRegistry::collect`).
pub trait ComponentFactories: Send + Sync {
    /// Registers each with `kinds`.
    ///
    /// # Errors
    /// `RegisteredTwice` if one is of a name registered already, or a single is declared again.
    fn register(&self, kinds: &mut LibraryComponents<'_>) -> Result<(), RegisteredTwice>;
}

/// The component kinds a library or a plugin of the platform registers, typed over the registration
/// of the registry (`ComponentKinds`): a library is handed it, never the registry
/// (`LibraryBuilder::components`), and so is a plugin of the platform for its `ComponentFactories`.
pub struct LibraryComponents<'a> {
    kinds: Box<dyn ComponentKinds + 'a>,
}

impl<'a> LibraryComponents<'a> {
    /// The kinds registered through `kinds`.
    pub fn new(kinds: Box<dyn ComponentKinds + 'a>) -> Self {
        Self { kinds }
    }

    /// Registers `kind` with a factory that builds without waiting.
    ///
    /// # Errors
    /// As `ComponentKinds::register`.
    pub fn register<F>(&mut self, kind: ComponentKind, build: F) -> Result<(), RegisteredTwice>
    where
        F: Fn(&ComponentDescriptor, &ComponentContext) -> ComponentResult<ComponentFacets>
            + Send
            + Sync
            + 'static,
    {
        self.kinds.register(kind, factory(build))
    }

    /// Registers `kind` with a factory that waits.
    ///
    /// # Errors
    /// As `ComponentKinds::register`.
    pub fn register_async<F, Fut>(
        &mut self,
        kind: ComponentKind,
        build: F,
    ) -> Result<(), RegisteredTwice>
    where
        F: Fn(ComponentDescriptor, ComponentContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ComponentResult<ComponentFacets>> + Send + 'static,
    {
        self.kinds.register(kind, async_factory(build))
    }

    /// Makes `T` a facet of which there is exactly one per container.
    ///
    /// # Errors
    /// As `ComponentKinds::single_of`.
    pub fn single<T: ?Sized + 'static>(
        &mut self,
        default_kind: Option<&str>,
    ) -> Result<(), RegisteredTwice> {
        self.kinds.single_of(TypeKey::of::<T>(), default_kind)
    }
}

/// Which face of a service an extension is: what a work reads by, handed out where it reads
/// (`Situation`), or what it acts by, handed out where it acts (`Turn`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    Reader,
    Writer,
}

impl fmt::Display for Face {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Reader => "reader",
            Self::Writer => "writer",
        })
    }
}

/// A graph of components as it is built: each component when it is asked for, the rest in the
/// order of the configuration. Neither the graph nor its components keep a name: what a component
/// does later it does in the context of the act it serves. What a component is given to reach the
/// others while it is built (`ComponentContext`), and what an owner holds of the built graph
/// (`ComponentContainer`).
#[async_trait]
pub trait ComponentGraph: Send + Sync + Debug {
    /// Every planned component that provides `facet`, but `asking` itself, each built if it is
    /// not yet, in the order of the configuration.
    ///
    /// # Errors
    /// Whatever building one of them reports; `ComponentError::Cycle` if one of them is being built
    /// and waits for `asking`.
    async fn all_of(
        self: Arc<Self>,
        facet: TypeKey,
        asking: Option<&str>,
    ) -> ComponentResult<Vec<Arc<BuiltComponent>>>;

    /// The one component that provides the single `facet`: the planned one, or the default -
    /// built if it is not yet.
    ///
    /// # Errors
    /// `ComponentError::InvalidConfig` if `facet` is not a facet of which there is one, or nothing
    /// provides it; as [`all_of`](Self::all_of).
    async fn one_of(
        self: Arc<Self>,
        facet: TypeKey,
        asking: Option<&str>,
    ) -> ComponentResult<Arc<BuiltComponent>>;

    /// The components built of the configuration, in its order; those not built yet - none, once
    /// the graph is built - are left out, as are the defaults of singles.
    fn built(&self) -> Vec<Arc<BuiltComponent>>;

    /// What it was built from: its configuration with every `ref` resolved to the components of
    /// the bundle it stood for (issue 270), in their order.
    fn components(&self) -> ComponentConfig;

    /// The facets its owner asks it for (issue 337).
    fn asked(&self) -> &[TypeKey];
}

/// What a component is built with: the services of its graph its kind uses (`service`) and, while
/// it is built, the other components of its graph, asked for by type (`all`, `one`). This is all a
/// component is given: not its actor's runtime, so that it cannot store its actor's state past the
/// `Turn` it is called with (issue 128); of the services, only those its kind declares it uses
/// (`ComponentKind::uses`, issue 296); of the other components, only the facets it declares it
/// needs (`ComponentKind::needs`); and not the name its graph is built in.
#[derive(Clone)]
pub struct ComponentContext {
    /// The services of its graph its kind uses.
    services: Services,
    /// The facets of other components it may ask for, those its kind needs.
    needs: Vec<TypeKey>,
    /// The graph being built.
    graph: Arc<dyn ComponentGraph>,
    /// The component this context was given to.
    component: String,
}

impl Debug for ComponentContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentContext")
            .field("services", &self.services.names())
            .field("needs", &self.needs)
            .field("component", &self.component)
            .finish()
    }
}

impl ComponentContext {
    /// The context of the component `component` of `graph`, while it is built: with `services`,
    /// those its kind uses, and the facets `needs` of others, those its kind needs.
    pub fn new(
        services: Services,
        needs: Vec<TypeKey>,
        graph: Arc<dyn ComponentGraph>,
        component: String,
    ) -> Self {
        Self { services, needs, graph, component }
    }

    /// The service `T` of its graph, such as the texts (`PromptCatalogue`) or a service of a
    /// library, for a component whose kind declares it uses it.
    ///
    /// # Errors
    /// `ComponentError::NoService` if the kind does not declare it, or the graph has none.
    pub fn service<T: ?Sized + Send + Sync + 'static>(&self) -> ComponentResult<&Arc<T>> {
        Ok(service_of(&self.services)?)
    }

    /// Every other component of the graph that provides `T`, in the order of
    /// the configuration - built first if they are not yet.
    ///
    /// # Errors
    /// `ComponentError::Undeclared` if the kind does not declare it needs
    /// `T`; whatever building one of them reports; `ComponentError::Cycle`
    /// if one of them is being built and waits for this one.
    pub async fn all<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> ComponentResult<Vec<ComponentImpl<T>>> {
        require_declared::<T>(&self.needs)?;
        let graph = Arc::clone(&self.graph);
        let built = graph.all_of(TypeKey::of::<T>(), Some(&self.component)).await?;
        Ok(built.iter().filter_map(|node| node.get::<T>()).collect())
    }

    /// The one component that provides `T`, a facet of which there is
    /// exactly one (`ComponentRegistry::single`): the graph's, or the
    /// default - built first if it is not yet.
    ///
    /// # Errors
    /// As [`all`](Self::all).
    pub async fn one<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> ComponentResult<ComponentImpl<T>> {
        require_declared::<T>(&self.needs)?;
        let graph = Arc::clone(&self.graph);
        let built = graph.one_of(TypeKey::of::<T>(), Some(&self.component)).await?;
        built.get::<T>().ok_or_else(|| ComponentError::not_single(TypeKey::of::<T>()))
    }
}

/// A built component: its id and its fail policy from its entry, and its facets.
#[derive(Debug)]
pub struct BuiltComponent {
    pub id: String,
    pub fail_policy: ComponentFailPolicy,
    pub facets: ComponentFacets,
}

impl BuiltComponent {
    /// It as its facet `T`, if it provides it.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<ComponentImpl<T>> {
        self.facets.get::<T>().map(|facet| ComponentImpl {
            id: self.id.clone(),
            fail_policy: self.fail_policy,
            facet: Arc::clone(facet),
        })
    }
}

/// The components of one configuration, built (`ComponentBuilder::build`): what their owner asks
/// for of them.
#[derive(Debug)]
pub struct ComponentContainer {
    graph: Arc<dyn ComponentGraph>,
}

impl ComponentContainer {
    /// The container of the built `graph`.
    pub fn new(graph: Arc<dyn ComponentGraph>) -> Self {
        Self { graph }
    }

    /// What it was built from: its configuration with every `ref` resolved
    /// to the components of the bundle it stood for (issue 270), in their
    /// order. The defaults built for singles it does not configure are not
    /// among them.
    pub fn components(&self) -> ComponentConfig {
        self.graph.components()
    }

    /// Every component that provides `T`, in the order of the configuration.
    ///
    /// # Errors
    /// `ComponentError::Undeclared` if `T` is not among the facets it was
    /// built for.
    pub fn get_all<T>(&self) -> ComponentResult<Vec<ComponentImpl<T>>>
    where
        T: ?Sized + Send + Sync + 'static,
    {
        require_declared::<T>(self.graph.asked())?;
        Ok(self.graph.built().iter().filter_map(|node| node.get::<T>()).collect())
    }

    /// Every component that provides `T`, or `U` in its place, made one by `as_t` - functions as
    /// tools or as commands (issue 645) -, in the order of the configuration, so that the first
    /// configured owns a name and is listed first, whichever facet it provides.
    ///
    /// # Errors
    /// `ComponentError::Undeclared` if `T` or `U` is not among the facets it was built for.
    pub fn get_all_or<T, U>(
        &self,
        as_t: impl Fn(Arc<U>) -> Arc<T>,
    ) -> ComponentResult<Vec<ComponentImpl<T>>>
    where
        T: ?Sized + Send + Sync + 'static,
        U: ?Sized + Send + Sync + 'static,
    {
        require_declared::<T>(self.graph.asked())?;
        require_declared::<U>(self.graph.asked())?;
        let mut all = Vec::new();
        for node in self.graph.built() {
            all.extend(node.get::<T>());
            all.extend(node.get::<U>().map(|instead| ComponentImpl {
                id: instead.id,
                fail_policy: instead.fail_policy,
                facet: as_t(instead.facet),
            }));
        }
        Ok(all)
    }

    /// The one component that provides `T`, a facet of which there is
    /// exactly one: the container's, or the default - built when it is first
    /// asked for.
    ///
    /// # Errors
    /// `ComponentError::Undeclared` if `T` is not among the facets it was
    /// built for; whatever building the default reports;
    /// `ComponentError::InvalidConfig` if `T` is not a facet of which there
    /// is one.
    pub async fn one<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> ComponentResult<ComponentImpl<T>> {
        require_declared::<T>(self.graph.asked())?;
        Arc::clone(&self.graph)
            .one_of(TypeKey::of::<T>(), None)
            .await?
            .get::<T>()
            .ok_or_else(|| ComponentError::not_single(TypeKey::of::<T>()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::testing::*;
    use serde::Deserialize;
    use serde_json::json;
    use std::sync::Mutex;

    /// A remote side a kind's params name.
    #[derive(Debug, Clone, Deserialize)]
    struct RemoteEndpoint {
        url: String,
    }

    /// What a kind that reaches two remote sides is configured with.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Reaching {
        first: RemoteEndpoint,
        second: RemoteEndpoint,
    }

    impl Params for Reaching {}

    /// The URL of each of `endpoints`, in their order.
    fn urls(endpoints: &[RemoteEndpoint]) -> Vec<&str> {
        endpoints.iter().map(|endpoint| endpoint.url.as_str()).collect()
    }

    /// A kind's declaration extracts the values of its type of the params, read as its parameters,
    /// and none of another type; params that are not its parameters are refused.
    #[test]
    fn a_kind_extracts_the_values_of_the_type_it_declares() {
        let kind = ComponentKind::new("reaching")
            .extracts(|params: &Reaching| vec![&params.first, &params.second]);
        let params = json!({ "first": { "url": "https://a.example" },
                             "second": { "url": "https://b.example" } });

        let extracted = kind.extracted::<RemoteEndpoint>(&params).unwrap();

        assert_eq!(urls(&extracted), ["https://a.example", "https://b.example"], "in their order");
        assert!(kind.extracted::<String>(&params).unwrap().is_empty(), "none of another type");
        let missing = json!({ "first": { "url": "https://a.example" } });
        let refused = kind.extracted::<RemoteEndpoint>(&missing);
        assert!(matches!(refused, Err(ComponentError::InvalidConfig(_))), "{refused:?}");
        assert!(kind.check_params(&missing).is_err(), "checked as its parameters");
    }

    /// A kind that declares no extraction of a type extracts nothing of it, without reading its
    /// params: those it does not take are refused by `check_params` alone.
    #[test]
    fn a_kind_that_declares_none_extracts_nothing() {
        let kind = ComponentKind::new("plain");
        let untaken = json!({ "x": 1 });

        let extracted = kind.extracted::<RemoteEndpoint>(&untaken).unwrap();

        assert!(extracted.is_empty(), "nothing extracted: {}", extracted.len());
        assert!(kind.check_params(&untaken).is_err(), "refused as its params");
    }

    /// The last declaration stands: one of other parameters drops what was extracted of the
    /// earlier, and one of the same type replaces it.
    #[test]
    fn the_last_declaration_of_a_kind_stands() {
        let both: fn(&Reaching) -> Vec<&RemoteEndpoint> = |p| vec![&p.first, &p.second];
        let params = json!({ "first": { "url": "https://a.example" },
                             "second": { "url": "https://b.example" } });
        let replaced = ComponentKind::new("reaching")
            .extracts(both)
            .extracts(|params: &Reaching| vec![&params.second]);
        let dropped = ComponentKind::new("reaching").extracts(both).params::<NoParams>();

        let second = replaced.extracted::<RemoteEndpoint>(&params).unwrap();

        assert_eq!(urls(&second), ["https://b.example"], "the last of one type");
        let none = dropped.extracted::<RemoteEndpoint>(&json!({})).unwrap();
        assert!(none.is_empty(), "with the parameters it read: {}", none.len());
    }

    #[tokio::test]
    async fn a_component_gets_every_other_that_provides_what_it_asks_for_in_the_order_of_the_configuration(
    ) {
        let mut registry = ComponentRegistry::default();
        registry
            .register(ComponentKind::new("part").provides::<dyn Named>(), |descriptor, _| {
                Ok(named(&descriptor.id))
            })
            .expect("registered once");
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        // Provides what it collects, so that it has to leave itself out.
        registry
            .register_async(
                ComponentKind::new("collector").provides::<dyn Named>().needs::<dyn Named>(),
                move |descriptor, context| {
                    let recorded = Arc::clone(&recorded);
                    async move {
                        let parts = context.all::<dyn Named>().await?;
                        recorded.lock().unwrap().extend(parts.iter().map(|part| part.name()));
                        Ok(named(&descriptor.id))
                    }
                },
            )
            .expect("registered once");

        // Configured before what it collects, which is built for it first.
        let config = make_components(&[("collector", "collector"), ("a", "part"), ("b", "part")]);
        let container =
            graph_of(registry, &config, &ComponentConfig::default(), ASKED).await.expect("builds");

        assert_eq!(
            *seen.lock().unwrap(),
            ["a", "b"],
            "every other component with the facet, in the order of the configuration"
        );
        let all: Vec<_> =
            container.get_all::<dyn Named>().unwrap().iter().map(|c| c.id.clone()).collect();
        assert_eq!(
            all,
            ["collector", "a", "b"],
            "the container keeps the order of the configuration"
        );
    }

    /// A component may ask for the facets its kind needs and no other, an
    /// owner for those it built its container for (issue 337).
    #[tokio::test]
    async fn a_facet_that_was_not_declared_is_refused() {
        let kinds = || {
            let mut registry = ComponentRegistry::default();
            registry
                .register_async(
                    ComponentKind::new("greedy").provides::<dyn Named>(),
                    |descriptor, context| async move {
                        context.all::<dyn Named>().await?;
                        Ok(named(&descriptor.id))
                    },
                )
                .expect("registered once");
            registry
                .register(
                    ComponentKind::new("part").provides::<dyn Named>().provides::<dyn Other>(),
                    |descriptor, _| {
                        Ok(named(&descriptor.id)
                            .with(Arc::new(Name(descriptor.id.clone())) as Arc<dyn Other>))
                    },
                )
                .expect("registered once");
            registry
        };
        let greedy = make_components(&[("greedy", "greedy")]);
        let error = graph_of(kinds(), &greedy, &ComponentConfig::default(), NAMED)
            .await
            .expect_err("its kind does not need Named");
        assert!(
            causes(&error)
                .iter()
                .any(|e| matches!(e, ComponentError::Undeclared(name) if name == "Named")),
            "{error}"
        );

        let part = make_components(&[("a", "part")]);
        let container = graph_of(kinds(), &part, &ComponentConfig::default(), NAMED)
            .await
            .expect("provides Named");
        assert!(
            matches!(
                container.get_all::<dyn Other>(),
                Err(ComponentError::Undeclared(name)) if name == "Other"
            ),
            "not built for Other"
        );
        assert!(
            matches!(
                container.one::<dyn Choice>().await,
                Err(ComponentError::Undeclared(name)) if name == "Choice"
            ),
            "not built for Choice"
        );
    }
}
