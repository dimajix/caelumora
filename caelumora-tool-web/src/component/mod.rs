//! The component kinds of the tools that reach the web (issue 544), a module each: `web_fetch`,
//! whose tool fetches a page by its URL, and `web_search`, whose tool searches the web.

mod web_fetch;
mod web_search;

use caelumora_api::component::ComponentRegistration;
use caelumora_api::error::RegisteredTwice;

/// Registers the component kinds.
///
/// # Errors
/// `RegisteredTwice` if what it registers is registered already.
pub(crate) fn register(kinds: &mut ComponentRegistration<'_>) -> Result<(), RegisteredTwice> {
    web_fetch::register(kinds)?;
    web_search::register(kinds)?;
    Ok(())
}
