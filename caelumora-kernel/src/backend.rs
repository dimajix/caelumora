//! The backends of the kernel's services, collected by the service each serves from the plugins
//! that bring them, which reach that service alone as an extension point (`BackendFactories`).

use caelumora_factory::{BackendFactories, Backends, Origin};
use caelumora_microkernel::{Wiring, WiringError};

/// The backends of `T` of the service `wiring` makes: those of the plugins, in their order, which
/// the service declared it collects.
///
/// # Errors
/// `Uncollected` if the service did not declare it collects them; `Failed` if a plugin brings a
/// type registered already.
pub(crate) fn brought<T: ?Sized + 'static>(
    wiring: &Wiring<'_>,
) -> Result<Backends<T>, WiringError> {
    let plugins = wiring.collected::<dyn BackendFactories<T>>()?;
    let plugins = plugins.into_iter().map(|each| (Origin::Plugin(each.plugin), each.value));
    let plugins: Vec<_> = plugins.collect();
    let mut backends = Backends::new();
    backends.collect(&plugins).map_err(|e| wiring.failed(e))?;
    Ok(backends)
}
