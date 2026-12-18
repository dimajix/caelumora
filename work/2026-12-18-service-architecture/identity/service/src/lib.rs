//! The identity service: the users, kept by their one owner and read in someone's name.
//!
//! `api` holds what the platform is handed, `identity` the implementation and the plugin, which
//! only the program lists. What the agent side is shown, `Directory`, lies in
//! `identity-domain`, which the circle `Agent` may link.

pub mod api;
mod identity;

pub use identity::IdentityPlugin;
