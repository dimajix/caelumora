//! What makes a backend or a component of its configuration, generic in what it makes: the
//! parameters it takes, read and checked (`Params`), the services it is made with, found by their
//! type (`TypeMap`, `service_of`), and the configuration of a backend (`BackendConfig`). Beside
//! them lie the errors of making, registering and finding one (`FactoryError`, `RegisteredTwice`,
//! `StorageGone`).
//!
//! It depends on no crate of the workspace, so that the services of the platform and the libraries
//! of the agent side lie above it alike. The domain and the API re-export what of it they offer.

mod backend;
mod error;
mod params;
mod service;
pub mod type_map;

pub use backend::BackendConfig;
pub use error::{FactoryError, FactoryResult, RegisteredTwice, StorageGone};
pub use params::{NoParams, Params};
pub use service::service_of;
