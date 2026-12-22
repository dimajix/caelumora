//! A plugin of the microkernel of the kernel's tests, that brings the backends of one service.

use caelumora_api::error::RegisteredTwice;
use caelumora_factory::{BackendFactories, Backends};
use caelumora_microkernel::{
    Circle, Plugin, PluginBuilder, Provided, Reach, Role, ServiceDecl, WiringError,
};
use std::sync::Arc;

/// How a `BackendPlugin` registers its backends of `T`, under the origin it is given.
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
        builder.service(
            ServiceDecl::new(self.name, move |_| {
                let brought = Arc::clone(&brought);
                Ok(Provided::new().with::<dyn BackendFactories<T>>(brought))
            })
            .provides::<dyn BackendFactories<T>>(Reach::of(Circle::Platform, &[Role::Service])),
        )
    }
}

impl<T: ?Sized + 'static> BackendFactories<T> for BackendPlugin<T> {
    fn register(&self, origin: &str, backends: &mut Backends<T>) -> Result<(), RegisteredTwice> {
        (self.register)(origin, backends)
    }
}
