//! How the kernel builds the components of a configuration (`ComponentBuilder`): its `ref`s
//! resolved and its credentials checked in someone's name, then built as a graph.
//!
//! Components are wired the way Spring Boot wires beans: a component kind declares, when it is
//! registered, which facets it provides; what a component needs, its factory asks its context for
//! by type while it is built - `context.all::<dyn PromptProvider>()` - which builds the components
//! that provide it on demand. Nothing is wired by hand, so nothing can be forgotten.
//!
//! Of most facets there may be any number. Of some there is exactly one per
//! container (`ComponentRegistry::single`, e.g. what assembles the model's
//! context): two components providing one are an error, and if none does,
//! a default is built when it is first asked for - the configuration's
//! (`AppConfig::component_defaults`), or else the kind registered in code.
//!
//! The parts: the `ComponentBuilder` (`builder`) plans the components of a configuration with the
//! kinds of the `ComponentRegistry`, in a `BuildContext` - its owner's name and the kernel's
//! services (`context`). The registry, the graph its owner holds as a `ComponentContainer`, and
//! what a library declares and is given are the factory's (`caelumora_factory::component`); the
//! API offers libraries the declarations (`caelumora_api::component`).

mod builder;
mod context;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use builder::ComponentBuilder;
pub use caelumora_factory::component::{
    ComponentRegistry, BUNDLE_REF_KIND, COMPONENT_DEFAULT_KIND,
};
pub use context::BuildContext;
