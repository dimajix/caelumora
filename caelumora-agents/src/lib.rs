//! What an agent does in a channel (issue 370): both kinds of agent - one whose mind is a model run
//! here (`actor::agent`), one whose mind runs elsewhere (`actor::external_agent`) - with what they
//! share (their body, how they take in what they hear), the turn of an agent run here (`turn`), and
//! the facets their components serve: tools (`tool`), prompt parts and contexts (`prompt`), message
//! stages (`message`), an agent that runs elsewhere (`external`) and what it does of its own accord
//! (`activity`) - compacting its context, which the library `caelumora-compaction` provides -, with
//! the built-in kinds (`components`); the model's facet is the API's (`caelumora_api::model`). It
//! runs on the kernel, which knows agents only as a kind of participant, and joins it through its
//! API (`caelumora-api`) as libraries of the agent side (`library`): what every agent is given and
//! each kind of agent. They are essential: without them, the program is a chat between users. What
//! the program running the agents tells them of itself is a library of its own
//! (`program::ProgramLibrary`), which the program builds with what only it knows.

pub mod activity;
pub(crate) mod actor;
pub mod agent_channel;
#[cfg(test)]
mod channel_tests;
pub mod components;
pub mod error;
pub mod external;
pub mod library;
pub mod message;
pub mod program;
pub mod prompt;
pub mod situation;
mod staged;
mod telling;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod tool;
pub mod turn;

/// The namespace of the texts of an agent whose model runs here in the prompt catalogue.
pub const NAMESPACE: &str = "agent_internal";

/// The texts of an agent whose model runs here, added to the catalogue under `NAMESPACE`.
pub const PROMPTS: &str = include_str!("prompts.yaml");
