//! What every agent shares, whatever its kind: its body and the shell its actor moves on (`actor`,
//! `AgentBody`), and its state in a channel (`agent_channel`, `AgentChannel`). With them go the
//! facets every agent serves, its prompt parts and contexts (`prompt`) and its message stages
//! (`message`), the prompt parts any agent may be given, what an agent is told of its situation
//! (`situation`), and the plugins of the agent side: what every agent is given (`plugin`) and what
//! the program running the agents tells them of itself (`program::ProgramPlugin`). A kind of agent
//! is a crate of its own built on it: `caelumora-agent-internal`, whose model runs here, and
//! `caelumora-agent-external`, which reaches an agent that runs elsewhere. They run on the kernel,
//! which knows agents only as a kind of participant, and join it through its API (`caelumora-api`).

pub mod actor;
pub mod agent_channel;
pub mod error;
pub mod message;
pub mod plugin;
pub mod program;
pub mod prompt;
pub mod situation;
pub mod staged;
pub mod telling;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

/// The namespace of the texts of the prompt parts any agent may be given in the prompt catalogue.
pub const NAMESPACE: &str = "agent_body";

/// The texts of the prompt parts any agent may be given, added to the catalogue under `NAMESPACE`.
pub const PROMPTS: &str = include_str!("prompts.yaml");
