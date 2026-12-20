//! The procedures over several services: creating a session from a template, putting a session into
//! a project, and attaching a workspace to one.
//!
//! They call the services, and no service calls them: what one service alone changes is a procedure
//! of its own (`session::procedure`, `project::procedure`).

pub mod project;
pub mod template;
pub mod workspace;
