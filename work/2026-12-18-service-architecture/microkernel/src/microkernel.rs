//! The program's composition: the plugins with the circles and roles it gives them, the services
//! built of them, the frontends built of the services, and the containers of the owners'
//! components.

use crate::{
    error::WiringError,
    graph::{self, Built, Graph, Head, OwnerProvided, Provision, Ty, Value, Wiring},
    plugin::{Kind, Plugin, PluginBuilder},
    reach::{Circle, Client, Reach, Role},
    section::Sections,
};
use serde::de::DeserializeOwned;
use std::{any::TypeId, collections::BTreeMap, sync::Arc};

/// The program's composition: the plugins, each with the circle and role it gives what the plugin
/// registers.
///
/// `platform`, `procedures` and `agents` take it by value and hand it back, so that the program
/// lists its plugins as one chain; `section` borrows it, since what it hands back is the section
/// read.
pub struct MicrokernelBuilder<'m> {
    plugins: Vec<(&'m dyn Plugin, Client)>,
    sections: Sections,
}

impl<'m> MicrokernelBuilder<'m> {
    /// A composition of no plugin yet, of the configuration: a tree read from the program's file,
    /// whose sections are claimed - `Value::Null` for none.
    pub fn new(configuration: serde_json::Value) -> MicrokernelBuilder<'m> {
        MicrokernelBuilder { plugins: Vec::new(), sections: Sections::of(configuration) }
    }

    /// Lists a plugin of the platform: its services are `Service` of the circle `Platform`, its
    /// components `Component` of it.
    pub fn platform(mut self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m> {
        self.plugins.push((plugin, Client::new(Circle::Platform, Role::Service)));
        self
    }

    /// Lists a plugin that carries out procedures across services - the platform's orchestrator, or
    /// a subject's own: its services are `Procedure` of the circle `Platform`, which alone reach
    /// the services' steps, its components `Component` of it.
    pub fn procedures(mut self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m> {
        self.plugins.push((plugin, Client::new(Circle::Platform, Role::Procedure)));
        self
    }

    /// Lists a plugin of the agent side: its services are `Service` of the circle `Agent` and reach
    /// no other circle, its components `Component` of it.
    pub fn agents(mut self, plugin: &'m dyn Plugin) -> MicrokernelBuilder<'m> {
        self.plugins.push((plugin, Client::new(Circle::Agent, Role::Service)));
        self
    }

    /// Claims a section for the program itself - the server's, the log's - and reads it as `C`;
    /// left out, it is `C::default()`.
    ///
    /// # Errors
    /// As `PluginBuilder::section`, the program claiming as the platform does.
    pub fn section<C: DeserializeOwned + Default>(&mut self, name: &str) -> Result<C, WiringError> {
        self.sections.claim(name, "the program".to_owned(), Circle::Platform)
    }

    /// Checks every declaration and that every section of the configuration was claimed, and
    /// builds the services, in the order their uses ask for. An extension point is gathered by one
    /// service alone, its holder.
    ///
    /// # Errors
    /// What a plugin's `register` returns; `SectionUnclaimed` or `SectionUnreadable` for the
    /// configuration; `NotTheHolder` for a second gatherer of an extension point; `RegisteredTwice`
    /// for an interface two services provide; what a use fails with as `Wiring::get` does; and
    /// `NotProvided`, or what a factory returns, as a service is built.
    pub fn build(self) -> Result<Microkernel, WiringError> {
        let MicrokernelBuilder { plugins, mut sections } = self;
        let mut heads = Vec::new();
        let mut factories = Vec::new();
        let mut kinds = BTreeMap::new();
        for (plugin, client) in plugins {
            let mut builder = PluginBuilder {
                plugin: plugin.name(),
                sections: &mut sections,
                client,
                heads: &mut heads,
                factories: &mut factories,
                kinds: &mut kinds,
            };
            plugin.register(&mut builder)?;
        }
        sections.all_claimed()?;
        refuse_gathered_twice(&heads)?;
        refuse_provided_twice(&heads)?;
        let graph = Graph::new(None, heads, factories);
        graph.check_uses()?;
        Ok(Microkernel { services: graph.build_all("microkernel")?, kinds })
    }
}

/// Refuses a second service that needs an extension point another needs already: it is handed to
/// its holder alone.
fn refuse_gathered_twice(heads: &[Head]) -> Result<(), WiringError> {
    for (index, head) in heads.iter().enumerate() {
        for ty in &head.needs {
            let earlier = heads[..index].iter().find(|other| other.needs(*ty));
            if let Some(holder) = earlier {
                return Err(WiringError::NotTheHolder {
                    client: head.name.clone(),
                    interface: ty.name,
                    holder: holder.name.clone(),
                });
            }
        }
    }
    Ok(())
}

/// Refuses an interface two services provide, unless a service needs it - an extension point,
/// which many provide by its nature.
fn refuse_provided_twice(heads: &[Head]) -> Result<(), WiringError> {
    let extension = |ty| heads.iter().any(|head| head.needs(ty));
    for (index, head) in heads.iter().enumerate() {
        for provision in head.provides.iter().filter(|p| !extension(p.ty)) {
            let earlier =
                heads[..index].iter().find(|other| other.provides(provision.ty).is_some());
            if let Some(first) = earlier {
                return Err(WiringError::RegisteredTwice {
                    what: provision.ty.name.to_owned(),
                    first: first.name.clone(),
                    second: head.name.clone(),
                });
            }
        }
    }
    Ok(())
}

/// A component of an owner's configuration: its id and its kind.
#[derive(Clone, Debug)]
pub struct ComponentDescriptor {
    /// Its id, unique among the owner's components.
    pub(crate) id: String,
    /// The name of its kind, as a plugin registered it.
    pub(crate) kind: String,
}

impl ComponentDescriptor {
    /// The component of the id, of the kind.
    pub fn new(id: &str, kind: &str) -> ComponentDescriptor {
        ComponentDescriptor { id: id.to_owned(), kind: kind.to_owned() }
    }
}

/// A facet an owner asks its container for.
#[derive(Clone, Copy, Debug)]
pub struct FacetType(Ty);

impl FacetType {
    /// The facet of the type.
    pub fn of<F: ?Sized + 'static>() -> FacetType {
        FacetType(Ty::of::<F>())
    }
}

/// A frontend as it is declared: its name, the interfaces it uses, how it is built of them - its
/// role `Frontend` of the circle `Platform`, as the frontends are the program's own.
pub struct FrontendDecl<F> {
    name: &'static str,
    uses: Vec<Ty>,
    factory: Box<FrontendFactory<F>>,
}

/// How a frontend is built, from the interfaces it declared it uses.
type FrontendFactory<F> = dyn FnOnce(&Wiring<'_>) -> Result<F, WiringError>;

impl<F> FrontendDecl<F> {
    /// A frontend of the name, built by the factory once, from the interfaces it declares it uses.
    pub fn new(
        name: &'static str,
        factory: impl FnOnce(&Wiring<'_>) -> Result<F, WiringError> + 'static,
    ) -> FrontendDecl<F> {
        FrontendDecl { name, uses: Vec::new(), factory: Box::new(factory) }
    }

    /// Declares an interface of a service it uses.
    pub fn uses<I: ?Sized + 'static>(mut self) -> FrontendDecl<F> {
        self.uses.push(Ty::of::<I>());
        self
    }
}

/// The services of the program, built, and the kinds of component its plugins registered.
pub struct Microkernel {
    services: Built,
    kinds: BTreeMap<&'static str, Kind>,
}

impl Microkernel {
    /// Builds a frontend of the interfaces it declared, each of a reach that admits a `Frontend`:
    /// every use is checked before its factory runs, which is handed what was declared alone.
    ///
    /// # Errors
    /// `Unreachable`, `NotTheHolder`, `Missing` or `Several` for a use, before the factory runs;
    /// then what the factory returns.
    pub fn frontend<F>(&self, decl: FrontendDecl<F>) -> Result<F, WiringError> {
        let name = format!("frontend {}", decl.name);
        for ty in &decl.uses {
            self.services.admit(*ty, &name, Client::new(Circle::Platform, Role::Frontend))?;
        }
        (decl.factory)(&Wiring::frontend(&self.services, &name, &decl.uses))
    }

    /// A container of an owner's components, given the facets it asks for and what it provides:
    /// a component's `uses` is resolved in the services of the process and in what the owner
    /// provides, by the reach of each.
    ///
    /// # Errors
    /// `UnknownKind` for a component of a kind nobody registered; `NotAccepted` for one that
    /// serves none of the facets asked for; what a use fails with as `Wiring::get` does; and
    /// `NotProvided`, or what a factory returns, as a component is built.
    pub fn container(
        &self,
        config: &[ComponentDescriptor],
        asks: &[FacetType],
        owner: OwnerProvided,
    ) -> Result<Container, WiringError> {
        let mut heads = Vec::new();
        let mut factories = Vec::new();
        for descriptor in config {
            let component = format!("component {} (kind {})", descriptor.id, descriptor.kind);
            let Some(kind) = self.kinds.get(descriptor.kind.as_str()) else {
                return Err(WiringError::UnknownKind { component, kind: descriptor.kind.clone() });
            };
            heads.push(Head {
                name: component,
                client: kind.client,
                provides: kind
                    .provides
                    .iter()
                    .map(|&ty| Provision { ty, reach: Reach::ANY })
                    .collect(),
                uses: kind.uses.clone(),
                needs: kind.needs.clone(),
            });
            factories.push(Arc::clone(&kind.factory));
        }
        refuse_unaccepted(&heads, asks)?;
        let layer = self.services.with_owner(owner);
        let graph = Graph::new(Some(&layer), heads, factories);
        graph.check_uses()?;
        let mut facets = Vec::new();
        for ask in asks {
            let mut values = Vec::new();
            for (index, head) in graph.heads().iter().enumerate() {
                if head.provides(ask.0).is_some() {
                    values.push(graph.value_of(index, ask.0, "owner")?);
                }
            }
            facets.push((ask.0.id, values));
        }
        Ok(Container { facets })
    }
}

/// Refuses a component that provides nothing of the closure of what the owner asks for.
fn refuse_unaccepted(heads: &[Head], asks: &[FacetType]) -> Result<(), WiringError> {
    let mut wanted: Vec<TypeId> = asks.iter().map(|ask| ask.0.id).collect();
    let mut accepted = vec![false; heads.len()];
    loop {
        let mut grown = false;
        for (index, head) in heads.iter().enumerate() {
            if !accepted[index] && head.provides.iter().any(|p| wanted.contains(&p.ty.id)) {
                accepted[index] = true;
                wanted.extend(head.needs.iter().map(|needed| needed.id));
                grown = true;
            }
        }
        if !grown {
            break;
        }
    }
    match heads.iter().zip(&accepted).find(|(_, accepted)| !**accepted) {
        Some((head, _)) => Err(WiringError::NotAccepted { component: head.name.clone() }),
        None => Ok(()),
    }
}

/// The facets an owner asked for, built of its components.
pub struct Container {
    facets: Vec<(TypeId, Vec<Value>)>,
}

impl Container {
    /// Every component's facet of the type, in the order of the configuration.
    ///
    /// # Errors
    /// `NotAsked` for a facet the owner did not ask for.
    pub fn all<F: ?Sized + Send + Sync + 'static>(&self) -> Result<Vec<Arc<F>>, WiringError> {
        let ty = Ty::of::<F>();
        let Some((_, values)) = self.facets.iter().find(|(id, _)| *id == ty.id) else {
            return Err(WiringError::NotAsked { facet: ty.name });
        };
        values.iter().map(|value| graph::downcast(value, ty, "owner")).collect()
    }
}
