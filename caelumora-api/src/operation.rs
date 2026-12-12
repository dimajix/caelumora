//! What an operation is, whoever invokes it and wherever it runs (issues 583, 645): what it says
//! of itself (`Operation`). A person invokes one as a command, of the kind of its host - a
//! session's the kernel's `ChannelCommand`, an agent's the agents' `AgentCommand`, the terminal's
//! its `TerminalCommand` -, found in a `CommandSet` (`crate::command`).

use caelumora_domain::command::CommandDescription;
use std::fmt::Debug;

/// An operation that can be carried out (issues 583, 645), of whichever kind: what every operation
/// says of itself, by which its set finds it. How it is carried out is its kind's -
/// `ChannelCommand`, `AgentCommand`, `TerminalCommand` -, since what it is given to run with
/// differs.
pub trait Operation: Send + Sync + Debug {
    /// The operation as users see it: its names, what it does, what it takes - held by it.
    fn description(&self) -> &CommandDescription;
}
