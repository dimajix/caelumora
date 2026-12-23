//! The agents as libraries: what every agent is given (`body::AgentBodyLibrary`) and each kind of
//! agent (`internal::InternalAgentLibrary`, `external::ExternalAgentLibrary`). Essential ones: a
//! program without them runs no agent.

pub mod body;
pub mod external;
pub mod internal;
