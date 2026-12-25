//! The kernel's API: the interface of the agent side, what a plugin of the agent side is given and
//! brings, and nothing that decides. It depends on the domain and the factory alone; the kernel
//! implements its traits, and a plugin of the agent side links it, the domain and the microkernel,
//! never the kernel.

pub mod actor;
pub mod cache;
pub mod command;
pub mod component;
pub mod content;
pub mod decision;
pub mod directories;
pub mod end_on_drop;
pub mod error;
pub mod function;
pub mod image;
pub mod logging;
pub mod model;
pub mod operation;
pub mod reader;
pub mod runtime;
pub mod session_operations;
pub mod staging;
pub mod transport;
pub mod workspace;
