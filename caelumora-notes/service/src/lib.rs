//! An agent's notes in a channel: what it publishes there and what it keeps there for itself, as
//! the service of the platform that keeps them.
//!
//! Their one keeper (`manager`), the writer of the notes of an agent in a channel (`controller`),
//! how an agent's work and the frontends reach them (`view`), the command `/channel notes`
//! (`command`) and the plugin of the platform that joins all of it to the program (`plugin`). What
//! every trust names of the notes is `caelumora-notes-domain`'s.

pub mod command;
mod controller;
mod manager;
pub mod plugin;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod view;
