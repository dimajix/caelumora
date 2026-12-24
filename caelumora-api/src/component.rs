//! What a library declares and is given of components (`ComponentKind`), as the factory defines
//! it: a kind with its factory, what a component is built with and held as, and its errors.
//!
//! The registry and the graph are not offered here: the kernel registers the kinds and builds the
//! graphs (`caelumora_kernel::component`).

pub use caelumora_factory::component::{
    async_factory, factory, BuiltComponent, ComponentContainer, ComponentContext, ComponentError,
    ComponentFacets, ComponentFactory, ComponentGraph, ComponentImpl, ComponentKind,
    ComponentKinds, ComponentResult, Face, LibraryComponents, Services,
};
pub use caelumora_factory::{service_of, FactoryError, FactoryResult, NoParams, Params};
