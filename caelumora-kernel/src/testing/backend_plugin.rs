//! A plugin of the microkernel of the kernel's tests, that brings the backends of one service.

use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{Plugin, PluginBuilder, Reach, ServiceDecl, WiringError};
use std::sync::Arc;

/// How a `BackendPlugin` registers its backends of `T`, as the registrar it is given.
type Registration<T> = dyn Fn(&str, &mut Backends<T>) -> Result<(), RegisteredTwice> + Send + Sync;

/// Brings the backends of `T` that `register` registers, by one service of its `name`.
pub(crate) struct BackendPlugin<T: ?Sized + 'static> {
    name: &'static str,
    register: Arc<Registration<T>>,
}

impl<T: ?Sized + 'static> BackendPlugin<T> {
    /// The plugin `name`, that brings the backends `register` registers.
    pub fn new(
        name: &'static str,
        register: impl Fn(&str, &mut Backends<T>) -> Result<(), RegisteredTwice> + Send + Sync + 'static,
    ) -> Self {
        Self { name, register: Arc::new(register) }
    }
}

impl<T: ?Sized + 'static> Plugin for BackendPlugin<T> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn register(&self, builder: &mut PluginBuilder<'_>) -> Result<(), WiringError> {
        let brought = Arc::new(Self { name: self.name, register: Arc::clone(&self.register) });
        let service = ServiceDecl::given(self.name);
        builder.service(service.offers::<dyn BackendFactories<T>>(brought, Reach::SERVICES))
    }
}

impl<T: ?Sized + 'static> BackendFactories<T> for BackendPlugin<T> {
    fn register(&self, registrar: &str, backends: &mut Backends<T>) -> Result<(), RegisteredTwice> {
        (self.register)(registrar, backends)
    }
}
