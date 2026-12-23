//! What the actor of every agent shares, whatever its kind: its body, intake, threads and control,
//! on the one shell each kind's machine moves by.

pub mod agent_control;
pub mod body;
pub mod intake;
pub mod shell;
mod threads;
pub mod waiting;

pub use shell::Interruption;
