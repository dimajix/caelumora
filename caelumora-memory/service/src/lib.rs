//! An agent's memory: what an agent remembers across its channels and sessions, as the service of
//! the platform that keeps it.
//!
//! Its one keeper (`manager`), the writer of each memory (`controller`), how an agent's work
//! reaches it and what may be recalled where (`view`), and the plugin of the platform that joins
//! all of it to the program (`plugin`); an entry is reclassified by the kernel's verb
//! (`RECLASSIFY`). What every trust names of the memory is `caelumora-memory-domain`'s.

mod controller;
mod manager;
pub mod plugin;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
mod view;
