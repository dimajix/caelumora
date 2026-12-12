//! What an operation is, whoever invokes it and wherever it runs (issues 583, 645): what it says
//! of itself (`Operation`). A model invokes one as a tool, the agents' `Tool`; a person as a
//! command, of the kind of its host - a session's the kernel's `ChannelCommand`, an agent's the
//! agents' `AgentCommand`, the terminal's its `TerminalCommand` -, found in a `CommandSet`
//! (`crate::command`).

use caelumora_domain::operation::OperationDescription;
use std::fmt::Debug;

/// An operation that can be carried out (issues 583, 645), of whichever kind: what every operation
/// says of itself, by which it is found - a tool by the name a call gives, a command by the line
/// it begins. How it is carried out is its kind's - `Tool`, `ChannelCommand`, `AgentCommand`,
/// `TerminalCommand` -, since what it is given to run with differs.
pub trait Operation: Send + Sync + Debug {
    /// The operation as it is offered - its names, its texts, what it takes, how its calls are
    /// approved and shown -, held by it.
    fn description(&self) -> &OperationDescription;
}
