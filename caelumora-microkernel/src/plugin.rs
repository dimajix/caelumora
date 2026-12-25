//! What a plugin registers: its services, each as it is declared, and the claim of its section of
//! the configuration.

use crate::error::WiringError;
use crate::reach::{Client, Reach, Trust};
use crate::section::Claims;
use crate::wiring::{Collection, Factory, Interface, Provided, Provision, Service, Wiring};
use serde::de::DeserializeOwned;
use std::error::Error;
use std::sync::Arc;

/// A crate the program lists, which registers what it brings.
pub trait Plugin {
    /// Its name, as messages name it, and the name of its section of the configuration.
    fn name(&self) -> &'static str;

    /// Registers its services, and claims its section if it has one.
    ///
    /// # Errors
    /// What `builder` refuses.
    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError>;
}

/// A service as it is declared: its name, the interfaces it provides, uses, collects and binds, and
/// its factory.
///
/// Its trust and role are those of the plugin that registers it.
pub struct ServiceDecl {
    name: &'static str,
    provides: Vec<Provision>,
    uses: Vec<Interface>,
    collects: Vec<Collection>,
    binds: Vec<Interface>,
    factory: Box<Factory>,
}

impl ServiceDecl {
    /// A service of the name, made once by `factory` of the interfaces it declares it uses,
    /// collects and binds.
    pub fn new(
        name: &'static str,
        factory: impl Fn(&Wiring<'_>) -> Result<Provided, WiringError> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name,
            provides: Vec::new(),
            uses: Vec::new(),
            collects: Vec::new(),
            binds: Vec::new(),
            factory: Box::new(factory),
        }
    }

    /// A service of the name that makes nothing: it provides the values it is given (`offers`).
    pub fn given(name: &'static str) -> Self {
        Self::new(name, |_| Ok(Provided::new()))
    }

    /// Provides `value` as `I` to whom `reach` admits, beside what its factory makes.
    pub fn offers<I: ?Sized + Send + Sync + 'static>(self, value: Arc<I>, reach: Reach) -> Self {
        let made = self.factory;
        let factory = move |wiring: &Wiring<'_>| Ok(made(wiring)?.with(Arc::clone(&value)));
        Self { factory: Box::new(factory), ..self }.provides::<I>(reach)
    }

    /// Declares an interface it provides, and whom it reaches.
    pub fn provides<I: ?Sized + 'static>(mut self, reach: Reach) -> Self {
        self.provides.push(Provision { interface: Interface::of::<I>(), reach });
        self
    }

    /// Declares an interface of another service it uses.
    pub fn uses<I: ?Sized + 'static>(mut self) -> Self {
        self.uses.push(Interface::of::<I>());
        self
    }

    /// Declares an extension point it collects: the interface `I` of every service providing it,
    /// handed to it alone (`Wiring::collected`), which only the services trusted as one of `from`
    /// may provide.
    pub fn collects<I: ?Sized + 'static>(mut self, from: &'static [Trust]) -> Self {
        self.collects.push(Collection { interface: Interface::of::<I>(), from });
        self
    }

    /// Declares an interface of another service it binds: handed to it once its provider is made
    /// (`Wiring::binding`), whether before or after it, so that the two may each use what the other
    /// provides.
    pub fn binds<I: ?Sized + 'static>(mut self) -> Self {
        self.binds.push(Interface::of::<I>());
        self
    }
}

/// What a plugin registers its services with, and claims its section of the configuration from.
pub struct PluginBuilder<'b> {
    plugin: &'static str,
    client: Client,
    services: &'b mut Vec<Service>,
    claims: &'b mut Claims,
}

impl PluginBuilder<'_> {
    /// Registers a service.
    ///
    /// # Errors
    /// `RegisteredTwice` if a service of the name is registered already, by whichever plugin;
    /// `ReachesBeyond` if a service of the agent side provides to a client of another trust.
    pub fn service(&mut self, service: ServiceDecl) -> Result<(), WiringError> {
        let ServiceDecl { name, provides, uses, collects, binds, factory } = service;
        let name = format!("the service {name}");
        if let Some(first) = self.services.iter().find(|registered| registered.name == name) {
            return Err(WiringError::RegisteredTwice {
                what: name,
                first: named(first.plugin),
                again: named(self.plugin),
            });
        }
        let (plugin, client) = (self.plugin, self.client);
        let service = Service { name, plugin, client, provides, uses, collects, binds, factory };
        service.require_reach_within_its_side()?;
        self.services.push(service);
        Ok(())
    }

    /// Claims the plugin's section of the configuration, of its name among those of its trust, for
    /// what it registers, and reads it as `C`; left out, it is `C::default()`.
    ///
    /// # Errors
    /// `RegisteredTwice` naming both plugins if it was claimed before, by a plugin of the same name
    /// or by this one; `SectionUnreadable` if it is not a `C`.
    pub fn section<C: DeserializeOwned + Default>(&mut self) -> Result<C, WiringError> {
        self.claims.claim(self.client.trust, self.plugin, named(self.plugin))
    }

    /// The error of the plugin it serves, which cannot register for a reason of its own.
    pub fn failed(&self, source: impl Into<Box<dyn Error + Send + Sync>>) -> WiringError {
        WiringError::Failed { client: named(self.plugin), source: source.into() }
    }
}

/// The plugin of the name `plugin`, as messages name it.
fn named(plugin: &str) -> String {
    format!("the plugin {plugin}")
}

/// Adds what `plugin` registers to `services`, each a `client`, and the claim of its section to
/// `claims`, if it makes one.
///
/// # Errors
/// What the plugin answers.
pub(crate) fn register(
    plugin: &dyn Plugin,
    client: Client,
    services: &mut Vec<Service>,
    claims: &mut Claims,
) -> Result<(), WiringError> {
    plugin.register(&mut PluginBuilder { plugin: plugin.name(), client, services, claims })
}
