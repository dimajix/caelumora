//! What every trust names of artifacts: the artifact, what an agent's work publishes through, and
//! the wire.
//!
//! The entity (`artifact`), what an agent's work publishes through and what that fails with
//! (`extension`), which the platform serves and the agent side calls, and the wire types (`wire`),
//! which a client reads.

pub mod artifact;
pub mod extension;
pub mod wire;

/// The name of both plugins of the artifacts, and the section of the configuration.
pub const ARTIFACTS: &str = "artifacts";
