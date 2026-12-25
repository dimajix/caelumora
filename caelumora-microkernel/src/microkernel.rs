//! The start of a program: its plugins listed, their services made, then opened, and its frontends
//! built.

use crate::error::{OpenError, WiringError};
use crate::opening::Opens;
use crate::plugin::{register, Plugin};
use crate::reach::Client;
use crate::section::{Claims, Sections};
use crate::wiring::{Interface, Made, Providers, Wiring};
use std::sync::Arc;

/// The composition of a program: the sections of its configuration, and its plugins, each with the
/// trust and role the program gives it, which claim them.
pub struct MicrokernelBuilder {
    sections: Sections,
    plugins: Vec<(Arc<dyn Plugin>, Client)>,
}

impl MicrokernelBuilder {
    /// A composition of no plugin yet, of the sections `sections` of the configuration: each plugin
    /// claims its own as it registers (`PluginBuilder::section`), and `build` refuses one none
    /// claimed.
    pub fn new(sections: Sections) -> Self {
        Self { sections, plugins: Vec::new() }
    }

    /// Lists `plugins` as plugins of the platform, after those listed before, in their order: what
    /// each registers is a `Service` of the platform.
    #[must_use]
    pub fn with_platform(mut self, plugins: impl IntoIterator<Item = Arc<dyn Plugin>>) -> Self {
        self.plugins.extend(plugins.into_iter().map(|plugin| (plugin, Client::SERVICE)));
        self
    }

    /// Lists `plugins` as plugins of the agent side, after those listed before, in their order:
    /// what each registers is a `Service` of the agent side.
    #[must_use]
    pub fn with_agent_side(mut self, plugins: impl IntoIterator<Item = Arc<dyn Plugin>>) -> Self {
        self.plugins.extend(plugins.into_iter().map(|plugin| (plugin, Client::AGENT_SIDE_SERVICE)));
        self
    }

    /// Checks what the plugins declare, then makes every service after those it uses.
    ///
    /// No factory runs unless every declaration holds. Nothing is opened.
    ///
    /// # Errors
    /// What a plugin registers is refused, or a service cannot be made:
    ///
    /// - what a plugin's `register` answers, such as `RegisteredTwice` for a service registered
    ///   twice or a section claimed twice, or `SectionUnreadable` for its section;
    /// - `SectionUnclaimed` for a section that no plugin claimed, once every plugin registered;
    /// - `RegisteredTwice` for an interface two services provide that no service collects;
    /// - `NotTheCollector` for an extension point a second service collects, another binds, or any
    ///   service uses;
    /// - `ReachesBeyond` for a service of the agent side that provides to a client of another
    ///   trust;
    /// - `Missing` or `Unreachable` for an interface used or bound that no service provides, or
    ///   whose reach does not admit the service;
    /// - `NotAdmitted` for a provider of an extension point of a trust its collector does not
    ///   admit;
    /// - `Cycle` for services each made of the other, such as a provider that uses its collector;
    /// - `NotProvided` for an interface declared and not made, or what the factory answers.
    pub fn build(self) -> Result<WiredMicrokernel, WiringError> {
        let Self { sections, plugins } = self;
        let mut claims = Claims::of(sections);
        let mut services = Vec::new();
        for (plugin, client) in plugins {
            register(plugin.as_ref(), client, &mut services, &mut claims)?;
        }
        claims.require_all_claimed()?;
        let providers = Providers::of(&services)?;
        let mut made = Made::of(&services);
        let mut openings = Vec::new();
        for index in providers.order(&services)? {
            let service = &services[index];
            for opening in made.make(index, service)? {
                openings.push((service.name.clone(), opening));
            }
        }
        Ok(WiredMicrokernel { microkernel: Microkernel { providers, made }, openings })
    }
}

/// The services made, nothing of them opened.
pub struct WiredMicrokernel {
    microkernel: Microkernel,
    /// What the services open, each with the name of its service, in the order they were made.
    openings: Vec<(String, Arc<dyn Opens>)>,
}

impl WiredMicrokernel {
    /// Opens what the services open, one after the other, in the order the services were made.
    ///
    /// # Errors
    /// The first that fails, naming its service; nothing after it is opened.
    pub async fn open(self) -> Result<Microkernel, OpenError> {
        for (service, opening) in self.openings {
            opening.open().await.map_err(|source| OpenError { service, source })?;
        }
        Ok(self.microkernel)
    }
}

/// The running microkernel: its services made and opened.
pub struct Microkernel {
    providers: Providers,
    made: Made,
}

impl Microkernel {
    /// Builds a frontend of the interfaces it declared it uses.
    ///
    /// # Errors
    /// `NotTheCollector`, `Missing` or `Unreachable` for one of them, before the factory runs; what
    /// the factory answers.
    pub fn frontend<F>(&self, decl: FrontendDecl<F>) -> Result<F, WiringError> {
        let FrontendDecl { name, uses, factory } = decl;
        let name = format!("the frontend {name}");
        for interface in &uses {
            self.providers.admit(*interface, &name, Client::FRONTEND)?;
        }
        factory(&self.made.wiring(&name, &uses, &[], &[]))
    }
}

/// How a frontend is built, of the interfaces it declared it uses.
type FrontendFactory<F> = dyn FnOnce(&Wiring<'_>) -> Result<F, WiringError>;

/// A frontend as it is declared: its name, the interfaces it uses, and its factory.
///
/// It is a `Frontend` of the platform.
pub struct FrontendDecl<F> {
    name: &'static str,
    uses: Vec<Interface>,
    factory: Box<FrontendFactory<F>>,
}

impl<F> FrontendDecl<F> {
    /// A frontend of the name, built once by `factory` of the interfaces it declares it uses.
    pub fn new(
        name: &'static str,
        factory: impl FnOnce(&Wiring<'_>) -> Result<F, WiringError> + 'static,
    ) -> Self {
        Self { name, uses: Vec::new(), factory: Box::new(factory) }
    }

    /// Declares an interface of a service it uses.
    pub fn uses<I: ?Sized + 'static>(mut self) -> Self {
        self.uses.push(Interface::of::<I>());
        self
    }
}
