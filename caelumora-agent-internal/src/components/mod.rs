//! The built-in components that belong to no facet's own directory, one file per component kind
//! (issue 52). Tools, commands and prompt parts have modules of their own (`tool`, `command`,
//! `prompt`), language models crates of their own; a component that offers several facets - tools
//! and a prompt part, say - stays here. The facet traits live next to the code that uses them
//! (`crate::tool`, `caelumora_agent_body::prompt`, `caelumora_agent_body::message`), or in the API
//! where a plugin of the agent side or the kernel provides them (`caelumora_api::command`,
//! `caelumora_api::model`).

pub mod channel_history;
pub mod planning;

use caelumora_api::component::ComponentRegistration;
use caelumora_api::error::RegisteredTwice;

/// Registers the component kinds of this directory with `kinds`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub fn register_all(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    channel_history::register(kinds)?;
    planning::register(kinds)?;
    Ok(())
}
