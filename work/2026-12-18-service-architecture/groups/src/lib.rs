//! The groups service: groups of users, kept by their one owner and read in someone's name.
//!
//! Its view of a group reaches across to the identity service: the names of the members are read
//! through `identity::api::Users`, in the caller's name.

pub mod api;
mod groups;

pub use groups::GroupsPlugin;
