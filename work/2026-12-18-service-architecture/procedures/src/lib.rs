//! The orchestrator: the procedures that change the objects of several services, as a saga. Each
//! locks what it changes in the process's lock table, asks ahead in the caller's name, takes the
//! services' steps, each of which asks for the proof of the lock and returns how it is taken back,
//! and undoes what it did where a later step fails.
//!
//! It is handed the interfaces it declared - never a microkernel -, and is the platform's general
//! client of the role `Procedure`, which the services' steps reach; a subject whose own acts cross
//! services is listed with that role too. A change of one service alone is that
//! service's own act, which takes the lock for its own step itself.

pub mod api;
mod procedures;

pub use procedures::ProceduresPlugin;
