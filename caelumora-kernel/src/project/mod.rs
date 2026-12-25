//! The procedures of projects, which hold a shared one with the sessions in it (`procedure`).
//!
//! What a project is, and its manager and controllers, are the service `projects`'
//! (`caelumora_projects`). A session's own project goes with the session, by the lifecycle of
//! projects; a session is put into a project or taken out into its own by
//! `caelumora_procedures::project::Move`.

pub mod procedure;
