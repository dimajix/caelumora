//! How the interfaces of the services reach those that use them: who provides which, in which
//! order the services are made, and what each is handed as it is made.
//!
//! An interface a service collects is an extension point. Any number of services provide it, of the
//! trusts its collector admits, and it is handed to that service alone. Every other interface has
//! one provider, and is handed to every service and frontend that uses it and every service that
//! binds it, as its reach admits. One a service binds is handed to it only once its provider is
//! made, so that the two need not be made one before the other (`Binding`).

use crate::error::WiringError;
use crate::opening::Opens;
use crate::reach::{admits, reaches_beyond, Client, Reach, Trust};
use std::any::{self, Any, TypeId};
use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

/// How a service is made, of the interfaces it declared it uses, collects and binds.
pub(crate) type Factory = dyn Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync;

/// An `Arc` of an interface, as its type is not known here, shared as the interface is handed out.
type Erased = Arc<dyn Any + Send + Sync>;

/// An interface by its type, with its name for messages.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Interface {
    id: TypeId,
    name: &'static str,
}

impl Interface {
    /// The interface `I`.
    pub fn of<I: ?Sized + 'static>() -> Self {
        Self { id: TypeId::of::<I>(), name: any::type_name::<I>() }
    }
}

/// An interface a service declares it provides, and whom it reaches.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Provision {
    pub interface: Interface,
    pub reach: Reach,
}

/// An extension point a service declares it collects, and the trusts of the services it admits as
/// its providers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Collection {
    pub interface: Interface,
    pub from: &'static [Trust],
}

impl Collection {
    /// Requires that it admits `provider`'s trust, to provide its extension point to the collector
    /// named `collector`: an extension point is handed to its collector alone, which decides whose
    /// word it takes, so that this is the one check of a provider, of either trust.
    ///
    /// # Errors
    /// `NotAdmitted` if it does not.
    fn require_admits(&self, provider: &Provider, collector: &str) -> Result<(), WiringError> {
        if self.from.contains(&provider.trust) {
            return Ok(());
        }
        Err(WiringError::NotAdmitted {
            provider: provider.name.clone(),
            trust: provider.trust,
            interface: self.interface.name,
            collector: collector.to_string(),
        })
    }
}

/// What one service provides to an extension point, with the plugin and the trust of the service.
pub struct Contribution<I: ?Sized> {
    /// The plugin of the service, as messages name it.
    pub plugin: &'static str,
    /// The trust of the service.
    pub trust: Trust,
    pub value: Arc<I>,
}

/// A service as it is registered.
pub(crate) struct Service {
    /// Its name, as messages name it.
    pub name: String,
    /// The plugin that registered it.
    pub plugin: &'static str,
    pub client: Client,
    pub provides: Vec<Provision>,
    pub uses: Vec<Interface>,
    pub collects: Vec<Collection>,
    pub binds: Vec<Interface>,
    pub factory: Box<Factory>,
}

impl Service {
    /// Requires that what a service of the agent side provides reaches no client of another trust:
    /// the platform decides by what is its own, and the word of the agent side, trusted for its
    /// honesty alone, reaches the platform only where a collector admits it (`Collection`).
    ///
    /// # Errors
    /// `ReachesBeyond`, naming the first interface that does.
    pub fn require_reach_within_its_side(&self) -> Result<(), WiringError> {
        let Client { trust, .. } = self.client;
        if trust == Trust::Platform {
            return Ok(());
        }
        let beyond = self.provides.iter().find(|provision| reaches_beyond(provision.reach, trust));
        match beyond {
            Some(provision) => Err(WiringError::ReachesBeyond {
                service: self.name.clone(),
                trust,
                interface: provision.interface.name,
            }),
            None => Ok(()),
        }
    }
}

/// What a factory made: an `Arc` of each interface the service provides, and what it opens.
#[derive(Default)]
pub struct Provided {
    interfaces: HashMap<TypeId, Erased>,
    opens: Vec<Arc<dyn Opens>>,
}

impl Provided {
    /// Nothing provided yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an interface, as the `Arc` its clients are handed.
    pub fn with<I: ?Sized + Send + Sync + 'static>(mut self, value: Arc<I>) -> Self {
        self.interfaces.insert(TypeId::of::<I>(), Arc::new(value));
        self
    }

    /// Adds what the service opens once every service is made.
    pub fn opens(mut self, opening: Arc<dyn Opens>) -> Self {
        self.opens.push(opening);
        self
    }
}

/// What a client is handed as it is made: the interfaces it declared it uses, collects and binds,
/// nothing else.
///
/// A factory keeps what it took, never the `Wiring`, which is borrowed for as long as it runs:
///
/// ```compile_fail
/// use caelumora_microkernel::{Provided, ServiceDecl, Wiring};
/// use std::sync::Arc;
///
/// struct Late<'a>(&'a Wiring<'a>);
/// ServiceDecl::new("late", |wiring| Ok(Provided::new().with(Arc::new(Late(wiring)))));
/// ```
pub struct Wiring<'a> {
    /// The client, as messages name it.
    client: &'a str,
    uses: &'a [Interface],
    collects: &'a [Collection],
    binds: &'a [Interface],
    made: &'a Made,
}

impl Wiring<'_> {
    /// The interface `I`.
    ///
    /// # Errors
    /// `Undeclared` if the client did not declare that it uses it.
    pub fn get<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<I>, WiringError> {
        let made = self.made::<I>().pop().filter(|_| self.uses.iter().copied().any(is::<I>));
        made.map(|(_, value)| value).ok_or_else(|| {
            let interface = Interface::of::<I>().name;
            WiringError::Undeclared { client: self.client.to_string(), interface }
        })
    }

    /// The interface `I` of every service providing it, each with that service's plugin and
    /// trust, in the order the plugins were listed.
    ///
    /// # Errors
    /// `Uncollected` if the client did not declare that it collects it.
    pub fn collected<I: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Vec<Contribution<I>>, WiringError> {
        let collects = self.collects.iter().map(|collection| &collection.interface);
        if !collects.copied().any(is::<I>) {
            let interface = Interface::of::<I>().name;
            return Err(WiringError::Uncollected { client: self.client.to_string(), interface });
        }
        let made = self.made::<I>().into_iter();
        let contribution = |(made, value): (&MadeBy, _)| Contribution {
            plugin: made.plugin,
            trust: made.trust,
            value,
        };
        Ok(made.map(contribution).collect())
    }

    /// The binding of the interface `I`, bound once the service that provides it is made: by then,
    /// or later, if it is made after the client.
    ///
    /// # Errors
    /// `Unbound` if the client did not declare that it binds it.
    pub fn binding<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Binding<I>, WiringError> {
        let bound = self.binds.iter().copied().any(is::<I>);
        let slot = self.made.bindings.get(&TypeId::of::<I>()).filter(|_| bound);
        let slot = slot.ok_or_else(|| {
            let interface = Interface::of::<I>().name;
            WiringError::Unbound { client: self.client.to_string(), interface }
        })?;
        Ok(Binding { slot: Arc::clone(slot), interface: PhantomData })
    }

    /// The error of the client it serves, which cannot be made for a reason of its own.
    pub fn failed(&self, source: impl Into<Box<dyn Error + Send + Sync>>) -> WiringError {
        WiringError::Failed { client: self.client.to_string(), source: source.into() }
    }

    /// What was made of `I`, each with its service as it was made, in the order the services were
    /// registered.
    fn made<I: ?Sized + Send + Sync + 'static>(&self) -> Vec<(&MadeBy, Arc<I>)> {
        let made =
            self.made.interfaces.get(&TypeId::of::<I>()).map(Vec::as_slice).unwrap_or_default();
        let made = made.iter().filter_map(|made| {
            made.value.downcast_ref::<Arc<I>>().map(|value| (made, Arc::clone(value)))
        });
        made.collect()
    }
}

/// An interface of another service, handed to a service that binds it once its provider is made.
///
/// The two services are made in either order, so that each may use what the other provides. Until
/// its provider is made, it is bound to nothing. It holds what it is bound to as a use does; a
/// provider that holds a service that binds it, directly or by what it is made of, makes a cycle of
/// `Arc`s that is never freed, and holds that part weakly.
pub struct Binding<I: ?Sized> {
    slot: Arc<OnceLock<Erased>>,
    interface: PhantomData<fn() -> Arc<I>>,
}

impl<I: ?Sized + Send + Sync + 'static> Binding<I> {
    /// What it is bound to, `None` while its provider is not made.
    pub fn get(&self) -> Option<Arc<I>> {
        self.slot.get().and_then(|value| value.downcast_ref::<Arc<I>>()).map(Arc::clone)
    }
}

/// One bound to nothing yet, which a test binds by hand.
#[cfg(any(test, feature = "test-support"))]
impl<I: ?Sized> Default for Binding<I> {
    fn default() -> Self {
        Self { slot: Arc::default(), interface: PhantomData }
    }
}

/// What tests bind by hand, past a microkernel.
#[cfg(any(test, feature = "test-support"))]
impl<I: ?Sized + Send + Sync + 'static> Binding<I> {
    /// Binds it to `value`, once: a second binding is ignored.
    pub fn bind(&self, value: Arc<I>) {
        let _ = self.slot.set(Arc::new(value));
    }
}

impl<I: ?Sized> Clone for Binding<I> {
    fn clone(&self) -> Self {
        Self { slot: Arc::clone(&self.slot), interface: PhantomData }
    }
}

impl<I: ?Sized> fmt::Debug for Binding<I> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bound = self.slot.get().is_some();
        f.debug_struct("Binding")
            .field("interface", &any::type_name::<I>())
            .field("bound", &bound)
            .finish()
    }
}

/// Whether `interface` is `I`.
fn is<I: ?Sized + 'static>(interface: Interface) -> bool {
    interface.id == TypeId::of::<I>()
}

/// An interface as a service made it.
struct MadeBy {
    /// The place of the service among the services.
    service: usize,
    /// The plugin of the service.
    plugin: &'static str,
    /// The trust of the service.
    trust: Trust,
    value: Erased,
}

/// The interfaces of the services made so far, each in the order its services were registered,
/// and the bindings, each bound as its provider is made.
pub(crate) struct Made {
    interfaces: HashMap<TypeId, Vec<MadeBy>>,
    bindings: HashMap<TypeId, Arc<OnceLock<Erased>>>,
}

impl Made {
    /// Nothing made yet, and a binding of each interface one of `services` binds, bound to nothing
    /// yet.
    pub fn of(services: &[Service]) -> Self {
        let bound = services.iter().flat_map(|service| &service.binds);
        let bindings = bound.map(|interface| (interface.id, Arc::default())).collect();
        Self { interfaces: HashMap::new(), bindings }
    }

    /// What `client`, which declared `uses`, `collects` and `binds`, is handed of them.
    pub fn wiring<'a>(
        &'a self,
        client: &'a str,
        uses: &'a [Interface],
        collects: &'a [Collection],
        binds: &'a [Interface],
    ) -> Wiring<'a> {
        Wiring { client, uses, collects, binds, made: self }
    }

    /// Makes `service`, the one at `place` among the services, adds the interfaces it declared,
    /// binds those another service binds, and answers what it opens.
    ///
    /// # Errors
    /// What its factory fails with; `NotProvided` for an interface it declared and did not make.
    pub fn make(
        &mut self,
        place: usize,
        service: &Service,
    ) -> Result<Vec<Arc<dyn Opens>>, WiringError> {
        let wiring = self.wiring(&service.name, &service.uses, &service.collects, &service.binds);
        let mut provided = (service.factory)(&wiring)?;
        for Provision { interface, .. } in &service.provides {
            let Some(value) = provided.interfaces.remove(&interface.id) else {
                let (service, interface) = (service.name.clone(), interface.name);
                return Err(WiringError::NotProvided { service, interface });
            };
            if let Some(binding) = self.bindings.get(&interface.id) {
                // The one provider of what is bound, so it is bound once.
                let _ = binding.set(Arc::clone(&value));
            }
            let made = self.interfaces.entry(interface.id).or_default();
            let at = made.partition_point(|earlier| earlier.service < place);
            let (plugin, trust) = (service.plugin, service.client.trust);
            made.insert(at, MadeBy { service: place, plugin, trust, value });
        }
        Ok(provided.opens)
    }
}

/// Which service provides an interface, and whom it reaches.
struct Provider {
    /// Its place among the services.
    service: usize,
    /// Its name, as messages name it.
    name: String,
    trust: Trust,
    reach: Reach,
}

impl Provider {
    /// Requires that its reach admits `client`, named `name`, to `interface`: a client is handed
    /// only what its trust and role may reach.
    ///
    /// # Errors
    /// `Unreachable` if it does not.
    fn require_admits(
        &self,
        interface: Interface,
        name: &str,
        client: Client,
    ) -> Result<(), WiringError> {
        if admits(self.reach, client) {
            return Ok(());
        }
        let Client { trust, role } = client;
        let (client, interface) = (name.to_string(), interface.name);
        Err(WiringError::Unreachable { client, interface, trust, role })
    }
}

/// Who provides which interface, and who collects which extension point, as the services declared
/// it.
pub(crate) struct Providers {
    providers: HashMap<TypeId, Vec<Provider>>,
    /// The name of the service that collects each extension point.
    collectors: HashMap<TypeId, String>,
}

impl Providers {
    /// What `services` declare they provide, collect and bind.
    ///
    /// # Errors
    /// `NotTheCollector` for an extension point a second of them collects or another binds;
    /// `RegisteredTwice` for an interface two of them provide that none collects.
    pub fn of(services: &[Service]) -> Result<Self, WiringError> {
        let mut collectors: HashMap<TypeId, String> = HashMap::new();
        for service in services {
            for Collection { interface, .. } in &service.collects {
                require_no_other_collector(&collectors, service, interface)?;
                collectors.insert(interface.id, service.name.clone());
            }
        }
        for service in services {
            for interface in &service.binds {
                require_no_other_collector(&collectors, service, interface)?;
            }
        }
        let collected = services.iter().flat_map(|service| &service.collects);
        let collected: Vec<TypeId> = collected.map(|collection| collection.interface.id).collect();
        let bound: Vec<TypeId> = services.iter().flat_map(|s| &s.binds).map(|i| i.id).collect();
        // An extension point has any number of providers; what is bound, one.
        let many = |id: &TypeId| collected.contains(id) && !bound.contains(id);
        let mut providers: HashMap<TypeId, Vec<Provider>> = HashMap::new();
        for (index, service) in services.iter().enumerate() {
            for Provision { interface, reach } in &service.provides {
                let those = providers.entry(interface.id).or_default();
                if let Some(first) = those.first().filter(|_| !many(&interface.id)) {
                    return Err(WiringError::RegisteredTwice {
                        what: format!("the interface {}", interface.name),
                        first: services[first.service].name.clone(),
                        again: service.name.clone(),
                    });
                }
                let (name, trust) = (service.name.clone(), service.client.trust);
                those.push(Provider { service: index, name, trust, reach: *reach });
            }
        }
        Ok(Self { providers, collectors })
    }

    /// The place of the service that provides `interface` to `client`, named `name`.
    ///
    /// # Errors
    /// `NotTheCollector` if it is an extension point; as `provider` otherwise.
    pub fn admit(
        &self,
        interface: Interface,
        name: &str,
        client: Client,
    ) -> Result<usize, WiringError> {
        if let Some(collector) = self.collectors.get(&interface.id) {
            let (client, collector) = (name.to_string(), collector.clone());
            return Err(WiringError::NotTheCollector {
                client,
                interface: interface.name,
                collector,
            });
        }
        self.provider(interface, name, client)
    }

    /// The place of the one service that provides `interface` to `client`, named `name`, whoever
    /// collects it.
    ///
    /// # Errors
    /// `Missing` if none provides it; `Unreachable` if its reach does not admit the client.
    fn provider(
        &self,
        interface: Interface,
        name: &str,
        client: Client,
    ) -> Result<usize, WiringError> {
        let Some(provider) = self.providers.get(&interface.id).and_then(|those| those.first())
        else {
            let interface = interface.name;
            return Err(WiringError::Missing { client: name.to_string(), interface });
        };
        provider.require_admits(interface, name, client)?;
        Ok(provider.service)
    }

    /// The places of the other services that provide the extension point of `collection` to its
    /// collector, the service at `collector` named `name`. Their reach is not asked: what is
    /// collected is handed to the collector alone, as its collection admits (`from`).
    ///
    /// # Errors
    /// `NotAdmitted` if the collection does not admit the trust of one.
    fn collected(
        &self,
        collection: Collection,
        collector: usize,
        name: &str,
    ) -> Result<Vec<usize>, WiringError> {
        let those = self.providers.get(&collection.interface.id).map(Vec::as_slice);
        let others = those.unwrap_or_default().iter().filter(|p| p.service != collector);
        let admitted = |provider: &Provider| {
            collection.require_admits(provider, name)?;
            Ok(provider.service)
        };
        others.map(admitted).collect()
    }

    /// The places of `services` in the order they are made: each after those it uses, and after
    /// every provider of what it collects; what it binds orders nothing.
    ///
    /// # Errors
    /// As `admit` for each interface used, as `collected` for each collected, as `provider` for
    /// each bound; `Cycle` for services that use each other.
    pub fn order(&self, services: &[Service]) -> Result<Vec<usize>, WiringError> {
        let mut order =
            Order { providers: self, services, under_way: Vec::new(), placed: Vec::new() };
        for index in 0..services.len() {
            order.place(index)?;
        }
        Ok(order.placed)
    }
}

/// Requires that no service but `service`, which collects or binds `interface`, collects it as an
/// extension point: what is collected for one collector is handed to it alone.
///
/// # Errors
/// `NotTheCollector` if it is.
fn require_no_other_collector(
    collectors: &HashMap<TypeId, String>,
    service: &Service,
    interface: &Interface,
) -> Result<(), WiringError> {
    match collectors.get(&interface.id).filter(|collector| **collector != service.name) {
        Some(collector) => {
            let (client, collector) = (service.name.clone(), collector.clone());
            Err(WiringError::NotTheCollector { client, interface: interface.name, collector })
        }
        None => Ok(()),
    }
}

/// The order of the services as it is worked out.
struct Order<'a> {
    providers: &'a Providers,
    services: &'a [Service],
    /// The services whose uses are being placed, each used by the one before it.
    under_way: Vec<usize>,
    /// The services placed, in their order.
    placed: Vec<usize>,
}

impl Order<'_> {
    /// Places service `index` after those it uses and the providers of what it collects, if it is
    /// not placed yet.
    ///
    /// # Errors
    /// As `Providers::order`.
    fn place(&mut self, index: usize) -> Result<(), WiringError> {
        if self.placed.contains(&index) {
            return Ok(());
        }
        let Service { name, client, uses, collects, binds, .. } = &self.services[index];
        for interface in binds {
            self.providers.provider(*interface, name, *client)?;
        }
        self.under_way.push(index);
        let mut before = Vec::new();
        for interface in uses {
            before.push(self.providers.admit(*interface, name, *client)?);
        }
        for collection in collects {
            before.extend(self.providers.collected(*collection, index, name)?);
        }
        for used in before {
            if self.under_way.contains(&used) {
                let second = self.services[used].name.clone();
                return Err(WiringError::Cycle { first: name.clone(), second });
            }
            self.place(used)?;
        }
        self.under_way.pop();
        self.placed.push(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_binding_bound_by_hand_keeps_what_it_was_bound_to_first() {
        let binding = Binding::<str>::default();
        assert!(binding.get().is_none(), "bound to nothing yet");
        let copy = binding.clone();
        binding.bind(Arc::from("first"));
        binding.bind(Arc::from("second"));
        assert_eq!(copy.get().as_deref(), Some("first"), "{copy:?}");
    }
}
