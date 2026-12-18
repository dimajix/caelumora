//! What a plugin registers: its services with their interfaces, its component kinds, and the
//! sections of the configuration it claims.

use crate::{
    error::WiringError,
    graph::{FactoryFn, Head, Provided, Provision, Ty, Wiring},
    reach::{Circle, Client, Reach, Role},
    section::Sections,
};
use serde::de::DeserializeOwned;
use std::{collections::BTreeMap, sync::Arc};

/// A crate that registers what it brings: its services and its component kinds.
pub trait Plugin {
    /// The name its registrations are told by in messages.
    fn name(&self) -> &'static str;

    /// Registers its services and component kinds.
    ///
    /// # Errors
    /// What `PluginBuilder` refuses of what it registers or claims, handed on.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError>;
}

/// A service as it is declared: its name, its interfaces, its uses and needs - not its circle and
/// role, which the program gives the plugin that registers it.
pub struct ServiceDecl {
    name: &'static str,
    provides: Vec<Provision>,
    uses: Vec<Ty>,
    needs: Vec<Ty>,
    factory: Arc<FactoryFn>,
}

impl ServiceDecl {
    /// A service of the name, made by the factory, from the interfaces it declares it uses.
    pub fn new(
        name: &'static str,
        factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
    ) -> ServiceDecl {
        let factory = Arc::new(factory);
        ServiceDecl { name, provides: Vec::new(), uses: Vec::new(), needs: Vec::new(), factory }
    }

    /// Declares an interface it provides, and whom it reaches.
    pub fn provides<I: ?Sized + 'static>(mut self, reach: Reach) -> ServiceDecl {
        self.provides.push(Provision { ty: Ty::of::<I>(), reach });
        self
    }

    /// Declares an interface of another service it uses.
    pub fn uses<I: ?Sized + 'static>(mut self) -> ServiceDecl {
        self.uses.push(Ty::of::<I>());
        self
    }

    /// Declares an extension point it takes every provider of (`Wiring::all`): an interface it
    /// defines, which other services implement for it - none, one or many -, and which is handed
    /// to it alone, its holder.
    pub fn needs<I: ?Sized + 'static>(mut self) -> ServiceDecl {
        self.needs.push(Ty::of::<I>());
        self
    }
}

/// A kind of component: the facets it provides and needs, the interfaces it uses.
pub struct ComponentKind {
    name: &'static str,
    provides: Vec<Ty>,
    needs: Vec<Ty>,
    uses: Vec<Ty>,
    factory: Arc<FactoryFn>,
}

impl ComponentKind {
    /// A kind of the name, made by the factory.
    pub fn new(
        name: &'static str,
        factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
    ) -> ComponentKind {
        let factory = Arc::new(factory);
        ComponentKind { name, provides: Vec::new(), needs: Vec::new(), uses: Vec::new(), factory }
    }

    /// Declares a facet its components provide.
    pub fn provides<F: ?Sized + 'static>(mut self) -> ComponentKind {
        self.provides.push(Ty::of::<F>());
        self
    }

    /// Declares a facet of other components of its graph it needs.
    pub fn needs<F: ?Sized + 'static>(mut self) -> ComponentKind {
        self.needs.push(Ty::of::<F>());
        self
    }

    /// Declares an interface of a service it uses.
    pub fn uses<I: ?Sized + 'static>(mut self) -> ComponentKind {
        self.uses.push(Ty::of::<I>());
        self
    }
}

/// A kind as the microkernel keeps it: its components are of the role `Component`, in the circle
/// the program gave its plugin.
pub(crate) struct Kind {
    pub(crate) client: Client,
    pub(crate) registrant: String,
    pub(crate) provides: Vec<Ty>,
    pub(crate) needs: Vec<Ty>,
    pub(crate) uses: Vec<Ty>,
    pub(crate) factory: Arc<FactoryFn>,
}

/// What a plugin registers with: what it registers is a client of the circle and role the program
/// listed the plugin with.
pub struct PluginBuilder<'b> {
    pub(crate) plugin: &'static str,
    pub(crate) sections: &'b mut Sections,
    pub(crate) client: Client,
    pub(crate) heads: &'b mut Vec<Head>,
    pub(crate) factories: &'b mut Vec<Arc<FactoryFn>>,
    pub(crate) kinds: &'b mut BTreeMap<&'static str, Kind>,
}

impl PluginBuilder<'_> {
    /// Registers a service: its interfaces with their reach, what it uses, how it is made.
    ///
    /// # Errors
    /// `ReachesBeyond` for a service of the agent side whose interfaces reach past it;
    /// `RegisteredTwice` for a service of the name the plugin registered before.
    pub fn service(&mut self, service: ServiceDecl) -> Result<(), WiringError> {
        let name = format!("service {} of {}", service.name, self.plugin);
        let agent_side_only = Reach::circle(Circle::Agent);
        let beyond = self.client.circle == Circle::Agent
            && !service.provides.iter().all(|p| p.reach.within(agent_side_only));
        if beyond {
            return Err(WiringError::ReachesBeyond { plugin: self.plugin, what: name });
        }
        if self.heads.iter().any(|head| head.name == name) {
            let registrant = format!("plugin {}", self.plugin);
            return Err(WiringError::RegisteredTwice {
                what: format!("service {}", service.name),
                first: registrant.clone(),
                second: registrant,
            });
        }
        self.heads.push(Head {
            name,
            client: self.client,
            provides: service.provides,
            uses: service.uses,
            needs: service.needs,
        });
        self.factories.push(service.factory);
        Ok(())
    }

    /// Claims the section `name` of the configuration for what the plugin registers and reads it
    /// as `C`; left out, it is `C::default()`. A plugin of the agent side claims under `agents`.
    ///
    /// # Errors
    /// `RegisteredTwice` naming both claimants if it was claimed before; `SectionUnreadable` if it
    /// is not a `C`; `SectionReserved` for `agents` from the platform, or a name with a dot.
    pub fn section<C: DeserializeOwned + Default>(&mut self, name: &str) -> Result<C, WiringError> {
        let claimant = format!("plugin {}", self.plugin);
        self.sections.claim(name, claimant, self.client.circle)
    }

    /// Registers a component kind: the facets it provides and needs, the interfaces it uses. Its
    /// components are clients of the role `Component`, in the circle of the plugin.
    ///
    /// # Errors
    /// `RegisteredTwice`, naming both plugins, for a kind of a name registered before.
    pub fn component(&mut self, kind: ComponentKind) -> Result<(), WiringError> {
        let registrant = format!("plugin {}", self.plugin);
        if let Some(first) = self.kinds.get(kind.name) {
            return Err(WiringError::RegisteredTwice {
                what: format!("component kind {}", kind.name),
                first: first.registrant.clone(),
                second: registrant,
            });
        }
        self.kinds.insert(
            kind.name,
            Kind {
                client: Client::new(self.client.circle, Role::Component),
                registrant,
                provides: kind.provides,
                needs: kind.needs,
                uses: kind.uses,
                factory: kind.factory,
            },
        );
        Ok(())
    }
}
