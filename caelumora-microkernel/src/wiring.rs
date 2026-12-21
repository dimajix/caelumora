//! How the interfaces of the services reach those that use them: who provides which, in which
//! order the services are made, and what each is handed as it is made.

use crate::error::WiringError;
use crate::opening::Opens;
use crate::reach::{admits, Client, Reach};
use std::any::{self, Any, TypeId};
use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;

/// How a service is made, of the interfaces it declared it uses.
pub(crate) type Factory = dyn Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync;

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
    pub factory: Box<Factory>,
}

/// What a factory made: an `Arc` of each interface the service provides, and what it opens.
#[derive(Default)]
pub struct Provided {
    interfaces: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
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

/// What a client is handed as it is made: the interfaces it declared it uses, nothing else.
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
    made: &'a Made,
}

impl Wiring<'_> {
    /// The interface `I`.
    ///
    /// # Errors
    /// `Undeclared` if the client did not declare that it uses it.
    pub fn get<I: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<I>, WiringError> {
        let Interface { id, name: interface } = Interface::of::<I>();
        let declared = self.uses.iter().any(|used| used.id == id);
        let value = self.made.0.get(&id).filter(|_| declared);
        value
            .and_then(|value| value.downcast_ref::<Arc<I>>())
            .map(Arc::clone)
            .ok_or_else(|| WiringError::Undeclared { client: self.client.to_string(), interface })
    }

    /// The error of the client it serves, which cannot be made for a reason of its own.
    pub fn failed(&self, source: impl Into<Box<dyn Error + Send + Sync>>) -> WiringError {
        WiringError::Failed { client: self.client.to_string(), source: source.into() }
    }
}

/// The interfaces of the services made so far.
#[derive(Default)]
pub(crate) struct Made(HashMap<TypeId, Box<dyn Any + Send + Sync>>);

impl Made {
    /// What `client`, which declared `uses`, is handed of them.
    pub fn wiring<'a>(&'a self, client: &'a str, uses: &'a [Interface]) -> Wiring<'a> {
        Wiring { client, uses, made: self }
    }

    /// Makes `service`, adds the interfaces it declared, and answers what it opens.
    ///
    /// # Errors
    /// What its factory fails with; `NotProvided` for an interface it declared and did not make.
    pub fn make(&mut self, service: &Service) -> Result<Vec<Arc<dyn Opens>>, WiringError> {
        let mut provided = (service.factory)(&self.wiring(&service.name, &service.uses))?;
        for Provision { interface, .. } in &service.provides {
            let Some(value) = provided.interfaces.remove(&interface.id) else {
                let (service, interface) = (service.name.clone(), interface.name);
                return Err(WiringError::NotProvided { service, interface });
            };
            self.0.insert(interface.id, value);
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

/// Who provides which interface, as the services declared it.
pub(crate) struct Providers(HashMap<TypeId, Provider>);

impl Providers {
    /// What `services` declare they provide.
    ///
    /// # Errors
    /// `RegisteredTwice` for an interface two of them provide.
    pub fn of(services: &[Service]) -> Result<Self, WiringError> {
        let mut providers: HashMap<TypeId, Provider> = HashMap::new();
        for (index, service) in services.iter().enumerate() {
            for Provision { interface, reach } in &service.provides {
                let provider = Provider { service: index, reach: *reach };
                if let Some(first) = providers.insert(interface.id, provider) {
                    return Err(WiringError::RegisteredTwice {
                        what: format!("the interface {}", interface.name),
                        first: services[first.service].name.clone(),
                        again: service.name.clone(),
                    });
                }
            }
        }
        Ok(Self(providers))
    }

    /// The place of the service that provides `interface` to `client`, named `name`.
    ///
    /// # Errors
    /// `Missing` if none provides it; `Unreachable` if its reach does not admit the client.
    pub fn admit(
        &self,
        interface: Interface,
        name: &str,
        client: Client,
    ) -> Result<usize, WiringError> {
        let Interface { id, name: interface } = interface;
        let Some(provider) = self.0.get(&id) else {
            return Err(WiringError::Missing { client: name.to_string(), interface });
        };
        if !admits(provider.reach, client) {
            let Client { circle, role } = client;
            let client = name.to_string();
            return Err(WiringError::Unreachable { client, interface, circle, role });
        }
        Ok(provider.service)
    }

    /// The places of `services` in the order they are made: each after those it uses.
    ///
    /// # Errors
    /// As `admit` for each interface used; `Cycle` for services that use each other.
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
    /// Places service `index` after those it uses, if it is not placed yet.
    ///
    /// # Errors
    /// As `Providers::order`.
    fn place(&mut self, index: usize) -> Result<(), WiringError> {
        if self.placed.contains(&index) {
            return Ok(());
        }
        let Service { name, client, uses, .. } = &self.services[index];
        self.under_way.push(index);
        for interface in uses {
            let used = self.providers.admit(*interface, name, *client)?;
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
