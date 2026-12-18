//! The one engine that wires services and components alike: nodes that provide, use and need
//! interfaces by type, built on demand, cycles refused.
//!
//! A node is a service of the process or a component of an owner. What it `uses` is resolved in
//! the graph of the process - its own, for a service -, what it `needs` in its own graph. Every
//! lookup asks the reach of what it finds against the circle and role of the node that asks.

use crate::{
    error::WiringError,
    reach::{Circle, Client, Reach, Role},
};
use std::{
    any::{self, Any, TypeId},
    cell::RefCell,
    sync::Arc,
};

/// What a node has built: each interface it provides, as an `Arc` of it, erased.
pub(crate) type Value = Arc<dyn Any + Send + Sync>;

/// How a node is made, from the interfaces it declared.
pub(crate) type FactoryFn = dyn Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync;

/// An interface or a facet, by type, with its name for messages.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ty {
    pub(crate) id: TypeId,
    pub(crate) name: &'static str,
}

impl Ty {
    pub(crate) fn of<I: ?Sized + 'static>() -> Ty {
        Ty { id: TypeId::of::<I>(), name: any::type_name::<I>() }
    }
}

/// An interface a node provides, with its reach.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Provision {
    pub(crate) ty: Ty,
    pub(crate) reach: Reach,
}

/// What a node declares: its name, what it is as a client, what it provides, uses and needs.
#[derive(Clone, Debug)]
pub(crate) struct Head {
    pub(crate) name: String,
    pub(crate) client: Client,
    pub(crate) provides: Vec<Provision>,
    pub(crate) uses: Vec<Ty>,
    pub(crate) needs: Vec<Ty>,
}

impl Head {
    /// Its provision of the interface, if it provides it.
    pub(crate) fn provides(&self, ty: Ty) -> Option<&Provision> {
        self.provides.iter().find(|provision| provision.ty.id == ty.id)
    }

    /// Whether it declared it needs the interface: an extension point it holds, or a facet.
    pub(crate) fn needs(&self, ty: Ty) -> bool {
        self.needs.iter().any(|needed| needed.id == ty.id)
    }
}

/// What a factory made: an `Arc` of each interface it provides.
#[derive(Default)]
pub struct Provided {
    values: Vec<(TypeId, Value)>,
}

impl Provided {
    /// Nothing provided yet.
    pub fn new() -> Provided {
        Provided::default()
    }

    /// Adds an interface, as the `Arc` clients are handed.
    pub fn with<I: ?Sized + Send + Sync + 'static>(mut self, value: Arc<I>) -> Provided {
        self.values.push((TypeId::of::<I>(), Arc::new(value)));
        self
    }
}

/// What an owner provides the components of its container: values of its own, each with its
/// reach, which the components use as they use the services of the process. An interface the owner
/// provides that a service of the process provides too is refused as provided by several, so that
/// nothing is shadowed unseen.
#[derive(Default)]
pub struct OwnerProvided {
    provisions: Vec<Provision>,
    values: Vec<(TypeId, Value)>,
}

impl OwnerProvided {
    /// Nothing provided.
    pub fn new() -> OwnerProvided {
        OwnerProvided::default()
    }

    /// Provides the value as the interface `I`, to the components `reach` admits.
    pub fn with<I: ?Sized + Send + Sync + 'static>(
        mut self,
        value: Arc<I>,
        reach: Reach,
    ) -> OwnerProvided {
        self.provisions.push(Provision { ty: Ty::of::<I>(), reach });
        self.values.push((TypeId::of::<I>(), Arc::new(value)));
        self
    }
}

/// The one node of `heads` but `skip` that provides `ty`, if the reach admits the client and no
/// node of `heads` gathers it, an extension point handed to its holder alone.
pub(crate) fn provider(
    heads: &[Head],
    skip: Option<usize>,
    ty: Ty,
    client: &str,
    by: Client,
) -> Result<usize, WiringError> {
    if let Some(holder) = heads.iter().find(|head| head.needs(ty)) {
        return Err(WiringError::NotTheHolder {
            client: client.to_owned(),
            interface: ty.name,
            holder: holder.name.clone(),
        });
    }
    let mut found = heads
        .iter()
        .enumerate()
        .filter(|(i, head)| Some(*i) != skip && head.provides(ty).is_some());
    let Some((index, head)) = found.next() else {
        return Err(WiringError::Missing { client: client.to_owned(), interface: ty.name });
    };
    if found.next().is_some() {
        return Err(WiringError::Several { client: client.to_owned(), interface: ty.name });
    }
    admit(head, ty, client, by)?;
    Ok(index)
}

fn admit(head: &Head, ty: Ty, client: &str, by: Client) -> Result<(), WiringError> {
    match head.provides(ty) {
        Some(provision) if provision.reach.admits(by.circle, by.role) => Ok(()),
        _ => Err(WiringError::Unreachable {
            client: client.to_owned(),
            interface: ty.name,
            circle: by.circle,
            role: by.role,
        }),
    }
}

fn find(values: &[(TypeId, Value)], ty: Ty, node: &str) -> Result<Value, WiringError> {
    values
        .iter()
        .find(|(id, _)| *id == ty.id)
        .map(|(_, value)| Arc::clone(value))
        .ok_or_else(|| WiringError::NotProvided { service: node.to_owned(), interface: ty.name })
}

/// The services of the process, built: what is looked up in it is never built again.
pub(crate) struct Built {
    heads: Vec<Head>,
    values: Vec<Vec<(TypeId, Value)>>,
}

impl Built {
    /// The services of the process with what an owner provides beside them, as one more node: the
    /// layer an owner's components are wired against.
    pub(crate) fn with_owner(&self, owner: OwnerProvided) -> Built {
        let mut heads = self.heads.clone();
        let mut values = self.values.clone();
        heads.push(Head {
            name: "owner".to_owned(),
            client: Client::new(Circle::Platform, Role::Service),
            provides: owner.provisions,
            uses: Vec::new(),
            needs: Vec::new(),
        });
        values.push(owner.values);
        Built { heads, values }
    }

    /// Refuses an interface nobody provides, or whose reach does not admit the client.
    pub(crate) fn admit(&self, ty: Ty, client: &str, by: Client) -> Result<(), WiringError> {
        provider(&self.heads, None, ty, client, by).map(drop)
    }

    /// The interface, for the client.
    pub(crate) fn value(&self, ty: Ty, client: &str, by: Client) -> Result<Value, WiringError> {
        let index = provider(&self.heads, None, ty, client, by)?;
        find(&self.values[index], ty, &self.heads[index].name)
    }
}

enum State {
    Unbuilt,
    Building,
    Built(Vec<(TypeId, Value)>),
}

/// Nodes being wired: the services of the process, or the components of one owner.
pub(crate) struct Graph<'k> {
    /// The services of the process, for a graph of components; none for the process's own.
    root: Option<&'k Built>,
    heads: Vec<Head>,
    factories: Vec<Arc<FactoryFn>>,
    states: RefCell<Vec<State>>,
}

impl<'k> Graph<'k> {
    pub(crate) fn new(
        root: Option<&'k Built>,
        heads: Vec<Head>,
        factories: Vec<Arc<FactoryFn>>,
    ) -> Graph<'k> {
        let states = heads.iter().map(|_| State::Unbuilt).collect();
        Graph { root, heads, factories, states: RefCell::new(states) }
    }

    pub(crate) fn heads(&self) -> &[Head] {
        &self.heads
    }

    /// Refuses, before anything is built, a use nobody provides or whose reach does not admit it.
    pub(crate) fn check_uses(&self) -> Result<(), WiringError> {
        for (index, head) in self.heads.iter().enumerate() {
            for ty in &head.uses {
                match self.root {
                    Some(root) => provider(&root.heads, None, *ty, &head.name, head.client)?,
                    None => provider(&self.heads, Some(index), *ty, &head.name, head.client)?,
                };
            }
        }
        Ok(())
    }

    /// The interface `ty` of node `index`, built for `requester` if it is not yet.
    pub(crate) fn value_of(
        &self,
        index: usize,
        ty: Ty,
        requester: &str,
    ) -> Result<Value, WiringError> {
        self.build(index, requester)?;
        let states = self.states.borrow();
        let values = match &states[index] {
            State::Built(values) => values.as_slice(),
            State::Unbuilt | State::Building => &[],
        };
        find(values, ty, &self.heads[index].name)
    }

    /// Builds node `index` for `requester`, if it is not yet, and checks that it made every
    /// interface it declared it provides.
    fn build(&self, index: usize, requester: &str) -> Result<(), WiringError> {
        let building = match &self.states.borrow()[index] {
            State::Built(_) => return Ok(()),
            State::Building => true,
            State::Unbuilt => false,
        };
        if building {
            let second = self.heads[index].name.clone();
            return Err(WiringError::Cycle { first: requester.to_owned(), second });
        }
        self.states.borrow_mut()[index] = State::Building;
        let wiring = Wiring { source: Source::Graph(self, index) };
        let made = self.factories[index].as_ref()(&wiring);
        let provided = match made {
            Ok(provided) => provided,
            Err(error) => {
                self.states.borrow_mut()[index] = State::Unbuilt;
                return Err(error);
            }
        };
        for provision in &self.heads[index].provides {
            find(&provided.values, provision.ty, &self.heads[index].name)?;
        }
        self.states.borrow_mut()[index] = State::Built(provided.values);
        Ok(())
    }

    /// Builds every node - one that provides nothing too -, in the order their uses ask for.
    pub(crate) fn build_all(self, requester: &str) -> Result<Built, WiringError> {
        for index in 0..self.heads.len() {
            self.build(index, requester)?;
        }
        let values = self
            .states
            .into_inner()
            .into_iter()
            .map(|state| match state {
                State::Built(values) => values,
                State::Unbuilt | State::Building => Vec::new(),
            })
            .collect();
        Ok(Built { heads: self.heads, values })
    }
}

enum Source<'a> {
    /// A node being built in a graph.
    Graph(&'a Graph<'a>, usize),
    /// A frontend being built, handed of what the process built what it declared.
    Frontend { built: &'a Built, name: &'a str, uses: &'a [Ty] },
}

/// What a client is handed while it is built: the interfaces it declared, nothing else.
///
/// A factory is handed it for as long as it runs and keeps what it took as fields. It borrows the
/// graph being built, whose states lie in a `RefCell`, so it is neither `Send` nor `Sync`, and no
/// reference to it is `Send`; nothing it builds - every interface is `Send + Sync + 'static` - can
/// keep it to look up later, refused for want of `Sync` before its lifetime is asked:
///
/// ```compile_fail,E0277
/// use std::sync::Arc;
/// use microkernel::{Provided, ServiceDecl, Wiring};
///
/// struct Late<'a>(&'a Wiring<'a>);
/// ServiceDecl::new("late", |wiring| Ok(Provided::new().with(Arc::new(Late(wiring)))));
/// ```
pub struct Wiring<'a> {
    source: Source<'a>,
}

impl<'a> Wiring<'a> {
    pub(crate) fn frontend(built: &'a Built, name: &'a str, uses: &'a [Ty]) -> Wiring<'a> {
        Wiring { source: Source::Frontend { built, name, uses } }
    }

    /// The interface, if the client declared it uses it and its reach admits the client; what it
    /// needs it takes by `all`.
    ///
    /// # Errors
    /// `Undeclared` for an interface it did not declare it uses; `Unreachable` where the reach does
    /// not admit it; `NotTheHolder` for an extension point; `Missing` or `Several` where none or
    /// more than one provide it; `Cycle`, `NotProvided` or what a factory returns, as its provider
    /// is built.
    pub fn get<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<I>, WiringError> {
        let ty = Ty::of::<I>();
        let value = match self.source {
            Source::Frontend { built, name, uses } => {
                if !uses.iter().any(|used| used.id == ty.id) {
                    return Err(self.undeclared(ty));
                }
                built.value(ty, name, Client::new(Circle::Platform, Role::Frontend))?
            }
            Source::Graph(graph, index) => {
                let head = &graph.heads[index];
                if head.uses.iter().any(|used| used.id == ty.id) {
                    match graph.root {
                        Some(root) => root.value(ty, &head.name, head.client)?,
                        None => {
                            let at =
                                provider(&graph.heads, Some(index), ty, &head.name, head.client)?;
                            graph.value_of(at, ty, &head.name)?
                        }
                    }
                } else {
                    return Err(self.undeclared(ty));
                }
            }
        };
        downcast(&value, ty, self.client())
    }

    /// Every other node of the client's own graph that provides the facet or extension point it
    /// declared it needs, in their order: a component's of its owner's graph, a service's of the
    /// process's.
    ///
    /// # Errors
    /// `Undeclared` for one it did not declare it needs; `Unreachable` where a provider's reach
    /// does not admit it; `Cycle`, `NotProvided` or what a factory returns, as a provider is built.
    pub fn all<F: ?Sized + Send + Sync + 'static>(&self) -> Result<Vec<Arc<F>>, WiringError> {
        let ty = Ty::of::<F>();
        let Source::Graph(graph, index) = self.source else {
            return Err(self.undeclared(ty));
        };
        let head = &graph.heads[index];
        if !head.needs(ty) {
            return Err(self.undeclared(ty));
        }
        let mut all = Vec::new();
        for (at, other) in graph.heads.iter().enumerate() {
            if at != index && other.provides(ty).is_some() {
                admit(other, ty, &head.name, head.client)?;
                all.push(downcast(&graph.value_of(at, ty, &head.name)?, ty, &head.name)?);
            }
        }
        Ok(all)
    }

    fn client(&self) -> &str {
        match self.source {
            Source::Frontend { name, .. } => name,
            Source::Graph(graph, index) => &graph.heads[index].name,
        }
    }

    fn undeclared(&self, ty: Ty) -> WiringError {
        WiringError::Undeclared { client: self.client().to_owned(), interface: ty.name }
    }
}

pub(crate) fn downcast<I: ?Sized + Send + Sync + 'static>(
    value: &Value,
    ty: Ty,
    client: &str,
) -> Result<Arc<I>, WiringError> {
    value.downcast_ref::<Arc<I>>().map(Arc::clone).ok_or_else(|| WiringError::Failed {
        client: client.to_owned(),
        message: format!("{} was provided as another type", ty.name),
    })
}
