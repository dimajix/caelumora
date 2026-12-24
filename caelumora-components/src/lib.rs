//! The builder of the components of a configuration (`ComponentBuilder`), and the service
//! `components` that makes it with the lifecycle of the component bundles (`plugin`).
//!
//! The registry, the plan and the graph its owner holds as a `ComponentContainer` are the
//! factory's (`caelumora_factory::component`); the builder adds what needs the domain: the bundles
//! of the store a `ref` names, and the secrets the credentials of a component are checked by.

mod builder;
pub mod plugin;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use builder::{component_unavailable, BuildContext, ComponentBuilder};
