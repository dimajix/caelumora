//! The kind of agent whose model runs here (`AgentActor`): its actor and its machine (`actor`),
//! its turn (`turn`), its tools (`tool`) and what it does of its own accord (`activity`). It is
//! built on what every agent shares (`caelumora-agent-body`), with the built-in kinds of its
//! components (`components`), the prompt parts only it is given (`prompt`), its texts
//! (`NAMESPACE`) and its library (`library::InternalAgentLibrary`). Compacting its context is the
//! library `caelumora-compaction`'s; the model's facet is the API's (`caelumora_api::model`).

pub mod activity;
mod actor;
#[cfg(test)]
mod channel_tests;
pub mod components;
pub mod library;
mod prompt;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod tool;
pub mod turn;

/// The namespace of the texts of an agent whose model runs here in the prompt catalogue.
pub const NAMESPACE: &str = "agent_internal";

/// The texts of an agent whose model runs here, added to the catalogue under `NAMESPACE`.
pub const PROMPTS: &str = include_str!("prompts.yaml");
