//! The lock service: what holds an object against other changes while a change of several steps
//! is under way, and the proof that it is held (`Locked`), which a service's steps ask for.
//!
//! `api` holds what clients are handed - the one `LockTable` of the process and its proof -,
//! `locks` the plugin, which only the program lists.

pub mod api;
mod locks;

pub use locks::LocksPlugin;
