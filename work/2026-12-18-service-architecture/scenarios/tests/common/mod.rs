//! What the scenarios share to reach what they set up.

use microkernel::{FrontendDecl, Microkernel, WiringError};
use std::sync::Arc;

/// The interface, as a frontend that declares it alone is handed it: how a scenario reaches what
/// it sets up.
pub(crate) fn frontend_of<I: ?Sized + Send + Sync + 'static>(
    microkernel: &Microkernel,
) -> Result<Arc<I>, WiringError> {
    microkernel.frontend(FrontendDecl::new("scenario", |wiring| wiring.get::<I>()).uses::<I>())
}
