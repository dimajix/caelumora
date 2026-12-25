//! What a plugin names of components through the kernel (`ComponentRegistry`): the registry it
//! registers its kinds with, and the kinds of a `ref` and of a default.
//!
//! The registry is the factory's (`caelumora_factory::component`), the builder the service
//! `components` makes (`caelumora_components`); a plugin, which does not link the factory, names
//! the registry here, a plugin of the microkernel what it brings its kinds as
//! (`ComponentFactories`), and tests a kind it registers through a kernel (`testing`).

#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use caelumora_factory::component::{
    ComponentFactories, ComponentRegistry, BUNDLE_REF_KIND, COMPONENT_DEFAULT_KIND,
};
