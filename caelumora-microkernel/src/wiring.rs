//! How the interfaces of the services reach those that use them: who provides which, in which
//! order the services are made, and what each is handed as it is made.
//!
//! An interface a service needs is an extension point. Any number of services provide it, and it
//! is handed to that service alone, its holder. Every other interface has one provider.

use crate::error::WiringError;
use crate::opening::Opens;
use crate::reach::{admits, Client, Reach};
use std::any::{self, Any, TypeId};
use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;

/// How a service is made, of the interfaces it declared it uses and needs.
pub(crate) type Factory = dyn Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync;

/// An `Arc` of an interface, as its type is not known here.
type Erased = Box<dyn Any + Send + Sync>;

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

/// A service as it is registered.
pub(crate) struct Service {
    /// Its name, as messages name it.
    pub name: String,
    /// The plugin that registered it.
    pub plugin: &'static str,
    pub client: Client,
    pub provides: Vec<Provision>,
    pub uses: Vec<Interface>,
    pub needs: Vec<Interface>,
    pub factory: Box<Factory>,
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
        self.interfaces.insert(TypeId::of::<I>(), Box::new(value));
        self
    }

    /// Adds what the service opens once every service is made.
    pub fn opens(mut self, opening: Arc<dyn Opens>) -> Self {
        self.opens.push(opening);
        self
    }
}

/// What a client is handed as it is made: the interfaces it declared it uses and needs, nothing
/// else.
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
    needs: &'a [Interface],
    made: &'a Made,
}

impl Wiring<'_> {
    /// The interface `I`.
    ///
    /// # Errors
    /// `Undeclared` if the client did not declare that it uses it.
    pub fn get<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<I>, WiringError> {
        let made = self.made::<I>().pop().filter(|_| declares::<I>(self.uses));
        made.map(|(_, value)| value).ok_or_else(|| {
            let interface = Interface::of::<I>().name;
            WiringError::Undeclared { client: self.client.to_string(), interface }
        })
    }

    /// The interface `I` of every service providing it, with that service's plugin, in the order
    /// the plugins were listed.
    ///
    /// # Errors
    /// `Unneeded` if the client did not declare that it needs it.
    pub fn all<I: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Vec<(&'static str, Arc<I>)>, WiringError> {
        if !declares::<I>(self.needs) {
            let interface = Interface::of::<I>().name;
            return Err(WiringError::Unneeded { client: self.client.to_string(), interface });
        }
        Ok(self.made::<I>())
    }

    /// The error of the client it serves, which cannot be made for a reason of its own.
    pub fn failed(&self, source: impl Into<Box<dyn Error + Send + Sync>>) -> WiringError {
        WiringError::Failed { client: self.client.to_string(), source: source.into() }
    }

    /// What was made of `I`, each with the plugin of its service, in the order the services were
    /// registered.
    fn made<I: ?Sized + Send + Sync + 'static>(&self) -> Vec<(&'static str, Arc<I>)> {
        let made = self.made.0.get(&TypeId::of::<I>()).map(Vec::as_slice).unwrap_or_default();
        let made = made.iter().filter_map(|made| {
            made.value.downcast_ref::<Arc<I>>().map(|value| (made.plugin, Arc::clone(value)))
        });
        made.collect()
    }
}

/// Whether `I` is among the interfaces `declared`.
fn declares<I: ?Sized + 'static>(declared: &[Interface]) -> bool {
    declared.iter().any(|interface| interface.id == TypeId::of::<I>())
}

/// An interface as a service made it.
struct MadeBy {
    /// The place of the service among the services.
    service: usize,
    /// The plugin of the service.
    plugin: &'static str,
    value: Erased,
}

/// The interfaces of the services made so far, each in the order its services were registered.
#[derive(Default)]
pub(crate) struct Made(HashMap<TypeId, Vec<MadeBy>>);

impl Made {
    /// What `client`, which declared `uses` and `needs`, is handed of them.
    pub fn wiring<'a>(
        &'a self,
        client: &'a str,
        uses: &'a [Interface],
        needs: &'a [Interface],
    ) -> Wiring<'a> {
        Wiring { client, uses, needs, made: self }
    }

    /// Makes `service`, the one at `place` among the services, adds the interfaces it declared,
    /// and answers what it opens.
    ///
    /// # Errors
    /// What its factory fails with; `NotProvided` for an interface it declared and did not make.
    pub fn make(
        &mut self,
        place: usize,
        service: &Service,
    ) -> Result<Vec<Arc<dyn Opens>>, WiringError> {
        let wiring = self.wiring(&service.name, &service.uses, &service.needs);
        let mut provided = (service.factory)(&wiring)?;
        for Provision { interface, .. } in &service.provides {
            let Some(value) = provided.interfaces.remove(&interface.id) else {
                let (service, interface) = (service.name.clone(), interface.name);
                return Err(WiringError::NotProvided { service, interface });
            };
            let made = self.0.entry(interface.id).or_default();
            let at = made.partition_point(|earlier| earlier.service < place);
            made.insert(at, MadeBy { service: place, plugin: service.plugin, value });
        }
        Ok(provided.opens)
    }
}

/// Which service provides an interface, and whom it reaches.
struct Provider {
    /// Its place among the services.
    service: usize,
    reach: Reach,
}

impl Provider {
    /// Requires that its reach admits `client`, named `name`, to `interface`: a client is handed
    /// only what its circle and role may reach.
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
        let Client { circle, role } = client;
        let (client, interface) = (name.to_string(), interface.name);
        Err(WiringError::Unreachable { client, interface, circle, role })
    }
}

/// Who provides which interface, and who holds which extension point, as the services declared
/// it.
pub(crate) struct Providers {
    providers: HashMap<TypeId, Vec<Provider>>,
    /// The name of the service that needs each extension point.
    holders: HashMap<TypeId, String>,
}

impl Providers {
    /// What `services` declare they provide and need.
    ///
    /// # Errors
    /// `NotTheHolder` for an extension point a second of them needs; `RegisteredTwice` for an
    /// interface two of them provide that none needs.
    pub fn of(services: &[Service]) -> Result<Self, WiringError> {
        let mut holders: HashMap<TypeId, String> = HashMap::new();
        for service in services {
            for interface in &service.needs {
                if let Some(holder) = holders.get(&interface.id).filter(|h| **h != service.name) {
                    let (client, holder) = (service.name.clone(), holder.clone());
                    let interface = interface.name;
                    return Err(WiringError::NotTheHolder { client, interface, holder });
                }
                holders.insert(interface.id, service.name.clone());
            }
        }
        let mut providers: HashMap<TypeId, Vec<Provider>> = HashMap::new();
        for (index, service) in services.iter().enumerate() {
            for Provision { interface, reach } in &service.provides {
                let those = providers.entry(interface.id).or_default();
                if let Some(first) = those.first().filter(|_| !holders.contains_key(&interface.id))
                {
                    return Err(WiringError::RegisteredTwice {
                        what: format!("the interface {}", interface.name),
                        first: services[first.service].name.clone(),
                        again: service.name.clone(),
                    });
                }
                those.push(Provider { service: index, reach: *reach });
            }
        }
        Ok(Self { providers, holders })
    }

    /// The place of the service that provides `interface` to `client`, named `name`.
    ///
    /// # Errors
    /// `NotTheHolder` if it is an extension point; `Missing` if none provides it; `Unreachable` if
    /// its reach does not admit the client.
    pub fn admit(
        &self,
        interface: Interface,
        name: &str,
        client: Client,
    ) -> Result<usize, WiringError> {
        if let Some(holder) = self.holders.get(&interface.id) {
            let (client, holder) = (name.to_string(), holder.clone());
            return Err(WiringError::NotTheHolder { client, interface: interface.name, holder });
        }
        let Some(provider) = self.providers.get(&interface.id).and_then(|those| those.first())
        else {
            let interface = interface.name;
            return Err(WiringError::Missing { client: name.to_string(), interface });
        };
        provider.require_admits(interface, name, client)?;
        Ok(provider.service)
    }

    /// The places of the other services that provide the extension point `interface` to its
    /// holder, the service at `holder` named `name`, a `client`.
    ///
    /// # Errors
    /// `Unreachable` if the reach of one does not admit the holder.
    fn gathered(
        &self,
        interface: Interface,
        holder: usize,
        name: &str,
        client: Client,
    ) -> Result<Vec<usize>, WiringError> {
        let those = self.providers.get(&interface.id).map(Vec::as_slice).unwrap_or_default();
        let others = those.iter().filter(|provider| provider.service != holder);
        let admitted = |provider: &Provider| {
            provider.require_admits(interface, name, client).map(|()| provider.service)
        };
        others.map(admitted).collect()
    }

    /// The places of `services` in the order they are made: each after those it uses, and after
    /// every provider of what it needs.
    ///
    /// # Errors
    /// As `admit` for each interface used, as `gathered` for each needed; `Cycle` for services
    /// that use each other.
    pub fn order(&self, services: &[Service]) -> Result<Vec<usize>, WiringError> {
        let mut order =
            Order { providers: self, services, under_way: Vec::new(), placed: Vec::new() };
        for index in 0..services.len() {
            order.place(index)?;
        }
        Ok(order.placed)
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
    /// Places service `index` after those it uses and the providers of what it needs, if it is
    /// not placed yet.
    ///
    /// # Errors
    /// As `Providers::order`.
    fn place(&mut self, index: usize) -> Result<(), WiringError> {
        if self.placed.contains(&index) {
            return Ok(());
        }
        let Service { name, client, uses, needs, .. } = &self.services[index];
        self.under_way.push(index);
        let mut before = Vec::new();
        for interface in uses {
            before.push(self.providers.admit(*interface, name, *client)?);
        }
        for interface in needs {
            before.extend(self.providers.gathered(*interface, index, name, *client)?);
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
