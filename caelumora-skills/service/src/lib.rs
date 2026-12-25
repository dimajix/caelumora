//! Skills: instructions written down for agents to follow, as the service of the platform that
//! keeps them.
//!
//! The one maker of skills (`manager`), the writer of each (`controller`), how a viewer and an
//! agent's work reach them (`view`), the verb of using one (`access`) and the plugin of the
//! platform that joins all of it to the program (`plugin`). What every trust names of skills is
//! `caelumora-skills-domain`'s.

pub(crate) mod access;
pub mod controller;
pub mod manager;
pub mod plugin;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod view;
