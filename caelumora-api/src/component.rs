//! What a plugin of the agent side declares and is given of components (`ComponentKind`), as the
//! factory defines it: a kind with its factory, what a component is built with and held as, and its
//! errors.
//!
//! The registry and the graph are not offered here: the kernel registers the kinds
//! (`caelumora_kernel::component`), and the service `components` builds the graphs
//! (`caelumora_components`).

pub use caelumora_factory::component::{
    async_factory, factory, BuiltComponent, ComponentContainer, ComponentContext, ComponentError,
    ComponentFacets, ComponentFactories, ComponentFactory, ComponentGraph, ComponentImpl,
    ComponentKind, ComponentKinds, ComponentRegistration, ComponentResult, Face, Services,
};
pub use caelumora_factory::{service_of, FactoryError, FactoryResult, NoParams, Params};
