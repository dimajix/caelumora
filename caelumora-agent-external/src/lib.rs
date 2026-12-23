//! The kind of agent that runs elsewhere (`ExternalAgentActor`): its actor (`actor`), the facet it
//! reaches its remote agent through (`external`) and its context (`prompt::external_context`). It
//! is built on what every agent shares (`caelumora-agent-body`); its library is
//! `library::ExternalAgentLibrary`.

mod actor;
#[cfg(test)]
mod channel_tests;
pub mod external;
pub mod library;
mod prompt;
