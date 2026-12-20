//! The procedures over several services: creating a session from a template, putting a session into
//! a project, and attaching a workspace to one.
//!
//! They call the services, and no service calls them. A procedure about one service's own object
//! lies with that service, whatever goes along with the object (`session::procedure`,
//! `project::procedure`).

pub mod project;
pub mod template;
pub mod workspace;
