//! The actors of agents (issue 667): an agent run here and an external agent, each moving by a
//! machine of its own on one shell, and what both share - their body, intake, threads and control.

pub(crate) mod agent;
mod agent_control;
mod body;
mod doing;
pub(crate) mod external_agent;
mod intake;
mod machine;
mod model_call;
mod shell;
mod threads;
mod waiting;

pub(crate) use shell::Interruption;
