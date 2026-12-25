//! What every trust names of an agent's notes: the notes, what an agent's work reaches them by, and
//! the wire.
//!
//! The notes, their changes and the document that keeps an agent's in a channel (`note`), what an
//! agent's work reaches them by (`extension`), which the platform serves and the agent side calls,
//! and the wire types (`wire`), which a client reads.

pub mod extension;
pub mod note;
pub mod wire;

/// The name of both plugins of the notes.
pub const NOTES: &str = "notes";

/// The channel's announcement that the notes of one of its agents changed, without what changed:
/// whoever shows its board reads it again.
pub const NOTES_CHANGED: &str = "notes_changed";
