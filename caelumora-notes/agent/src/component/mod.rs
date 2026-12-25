//! The components of an agent's notes: `notes`, by which it notes what it publishes in a channel
//! and is given what every agent there noted, and `private_notes`, for what it keeps for itself.
//!
//! Both reach the notes through the `NotesReader` and the `NotesWriter` the platform binds, and
//! change them by the logic of a turn (`turn`).

pub mod notes;
pub mod private_notes;
mod turn;

use caelumora_api::component::ComponentRegistration;
use caelumora_api::error::RegisteredTwice;

/// Registers the component kinds of the notes with `kinds`.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    notes::register(kinds)?;
    private_notes::register(kinds)?;
    Ok(())
}
