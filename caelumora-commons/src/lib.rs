//! Small generic functions that know no subject of Caelumora, each used by several crates.
//!
//! The crate links no crate of Caelumora (`scripts/check-library-deps.sh`), so that nothing of a
//! subject can be put here, and takes a function only once two crates use it. Each module holds one
//! concept: `error` describes an error with its causes, `file` writes files on Caelumora's host
//! whole or not at all, and `sync` takes locks also when a panic poisoned them.

pub mod error;
pub mod file;
pub mod sync;
