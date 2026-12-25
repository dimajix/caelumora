//! What every trust names of skills: the skill, what an agent's work does with skills, and the
//! wire.
//!
//! The entity (`skill`), what an agent's work does with skills and what that fails with
//! (`extension`), which the platform serves and the agent side calls, and the wire types (`wire`),
//! which a client reads.

pub mod extension;
pub mod skill;
pub mod wire;

/// The name of both plugins of the skills, and the section of the seed files.
pub const SKILLS: &str = "skills";
