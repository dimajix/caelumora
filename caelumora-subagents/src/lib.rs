//! Sub-agents (issue 558): an agent made for a brief, which works on it apart, in a thread of its
//! own, and gives back only what came of it - started, asked and ended by whoever gives it, a
//! person or an agent's model, as operations of the session (issue 690). A plugin whole: the
//! session's component `subagents` brings the three commands (`command`), carried out for their
//! giver of the kernel's building blocks of threads - opening one, delegating into it, closing it
//! (issue 557) - (`giver`), within the limits of the plugin's section of the configuration
//! (`plugin`); the names the sub-agents are given are `names`'.

/// The name of the plugin, and of its section of the configuration.
pub const SUBAGENTS: &str = "subagents";

/// The namespace of the texts of sub-agents in the prompt catalogue (issue 57).
pub const NAMESPACE: &str = "subagents";

/// Their texts, added to the catalogue under `NAMESPACE` by the plugin.
pub const PROMPTS: &str = include_str!("prompts.yaml");

pub mod command;
mod giver;
mod names;
pub mod plugin;
