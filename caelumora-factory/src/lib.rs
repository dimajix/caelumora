//! What makes a backend or a component of its configuration (`Params`, `Backends`, `component`),
//! generic in what it makes.
//!
//! A made thing takes parameters, read and checked (`Params`), and the services it is made with,
//! found by their type (`TypeMap`, `service_of`). The backends of a service are registered and
//! made (`Backends`). The components are declared, configured, registered and built as a graph
//! (`component`). What is registered is kept with who registered it (`Registrations`, `Origin`).
//! Beside them lie the errors of making, registering and finding one (`FactoryError`,
//! `BackendError`, `RegisteredTwice`, `StorageGone`).
//!
//! It depends on no crate of the workspace, so that the services of the platform and the libraries
//! of the agent side lie above it alike. The domain and the API re-export what of it they offer.

mod backend;
pub mod component;
mod error;
mod params;
mod registration;
mod service;
pub mod type_map;

pub use backend::{
    BackendConfig, BackendError, BackendFactories, Backends, NamedBackends, Unchosen,
};
pub use error::{describe_chain, FactoryError, FactoryResult, RegisteredTwice, StorageGone};
pub use params::{NoParams, Params};
pub use registration::{Origin, Registrations};
pub use service::service_of;
