//! The security service: the access policy, which decides who may do what.
//!
//! `api` holds what clients are handed, `security` the implementation and the plugin, which only
//! the program lists.

pub mod api;
mod security;

pub use security::SecurityPlugin;
