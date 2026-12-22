//! The backends of the kernel's services, gathered by the service each serves: those the kernel
//! registers as its own, then those the plugins bring, which reach that service alone as an
//! extension point (`BackendFactories`).

pub use caelumora_factory::{BackendFactories, NamedBackends};

use crate::registration::Origin;
use caelumora_api::error::RegisteredTwice;
use caelumora_factory::Backends;
use caelumora_microkernel::{Wiring, WiringError};

/// What registers the kernel's own backends of a service, as the origin it is given.
pub(crate) type OwnBackends<T> = fn(&str, &mut Backends<T>) -> Result<(), RegisteredTwice>;

/// The backends of `T` of the service `wiring` makes: those `own` registers, as the kernel's, then
/// those of the plugins, in their order, which the service declared it needs.
///
/// # Errors
/// `Unneeded` if the service did not declare it needs them; `Failed` if a plugin brings a type
/// registered already.
pub(crate) fn gathered<T: ?Sized + 'static>(
    wiring: &Wiring<'_>,
    own: OwnBackends<T>,
) -> Result<Backends<T>, WiringError> {
    let plugins = wiring.all::<dyn BackendFactories<T>>()?;
    let mut backends = Backends::new();
    own(&Origin::Kernel.to_string(), &mut backends)
        .and_then(|()| backends.gather(&plugins))
        .map_err(|e| wiring.failed(e))?;
    Ok(backends)
}

/// The backends of `T` of the service `wiring` makes, which has none of its own: those of the
/// plugins alone, as `gathered` gathers them.
///
/// # Errors
/// As `gathered`.
pub(crate) fn brought<T: ?Sized + 'static>(
    wiring: &Wiring<'_>,
) -> Result<Backends<T>, WiringError> {
    gathered(wiring, |_, _| Ok(()))
}
