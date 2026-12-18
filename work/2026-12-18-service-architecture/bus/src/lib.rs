//! The event bus: what changed is announced to whoever follows.
//!
//! `api` holds what clients are handed - `Events` to read, `Publisher` to announce -, `bus` the
//! one bus behind both and the plugin, which only the program lists.

pub mod api;
mod bus;

pub use bus::BusPlugin;
