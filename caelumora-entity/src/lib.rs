//! The machinery every kind of entity is built on - its lifecycle, the writing of its document,
//! the registry of its live objects and the shared controllers, which follow what is changed
//! elsewhere -, generic, knowing no kind (issue 694): what it needs to know of a kind it asks
//! through a trait of its own, which the kind or its owner answers (`Companion`, `KeptBehind`,
//! `ScopedKind`, `HolderKind`, `NamedGroups`, `NamedUsers`, `ControllerLoader`).
//!
//! It lies beneath the kernel and above the domain, the stores and the policies, which it links:
//! the kernel and the plugins build their kinds on it alike.

pub mod behind;
pub mod compensation;
pub mod controller;
pub mod document;
pub mod lifecycle;
pub mod registry;
pub mod scoped;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
