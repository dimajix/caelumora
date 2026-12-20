//! The procedures over several subjects: creating a session from a template, putting a session into
//! a project, and attaching a workspace to one.
//!
//! They call the subjects, and no subject calls them. A procedure about one subject's own object
//! lies with that subject, whatever goes along with the object (`session::procedure`,
//! `project::procedure`).

pub mod project;
pub mod template;
pub mod workspace;
