//! The kind of agent that runs elsewhere (`ExternalAgentActor`): its actor (`actor`), the facet it
//! reaches its remote agent through (`external`) and its context (`prompt::external_context`). It
//! is built on what every agent shares (`caelumora-agent-body`); its plugin of the agent side is
//! `plugin::ExternalAgentPlugin`.

mod actor;
#[cfg(test)]
mod channel_tests;
pub mod external;
pub mod plugin;
mod prompt;
