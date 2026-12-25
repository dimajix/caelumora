//! What every trust names of an agent's memory: the memory and what an agent's work reaches it by.
//!
//! The memory, its changes and the document that keeps an agent's (`memory`), and what an agent's
//! work reaches it by (`extension`), which the platform serves and the agent side calls.

pub mod extension;
pub mod memory;

/// The name of both plugins of the memory.
pub const MEMORY: &str = "memory";
