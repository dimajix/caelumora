//! The services a backend or a component is made with, found by their type.

use crate::error::{FactoryError, FactoryResult};
use crate::type_map::{TypeKey, TypeMap};
use std::sync::Arc;

/// The service `T` of `services`, for what is made with them: a component, a backend.
///
/// # Errors
/// `FactoryError::NoService` if there is none.
pub fn service_of<T: ?Sized + Send + Sync + 'static>(services: &TypeMap) -> FactoryResult<&Arc<T>> {
    services.get::<T>().ok_or(FactoryError::NoService(TypeKey::of::<T>().name()))
}
