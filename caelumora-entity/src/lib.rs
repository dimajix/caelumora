//! The machinery every kind of entity is built on: its lifecycle, the writing of its document, the
//! registry of its live objects and the shared controllers of a kind.
//!
//! It knows no kind. What it needs to know of a kind it asks through a trait of its own, which the
//! kind or its owner answers (`DependentPart`, `Dependent`, `HeldKind`, `ScopeHolders`,
//! `NamedGroups`, `NamedUsers`, `ControllerLoader`).
//!
//! It lies beneath the kernel and above the domain, the stores and the policies, which it links.
//! The kernel and the plugins build their kinds on it alike.

pub mod compensation;
pub mod controller;
pub mod dependent;
pub mod document;
pub mod lifecycle;
pub mod registry;
pub mod scoped;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
