//! The store service's stand-in: the stores of the documents of every kind, which a backend serves
//! in Caelumora. What a document is to be stored is the domain's (`domain::store`).
//!
//! A service of the platform, linked by the services of the kinds and by the entity machinery.
//! Each service makes the stores of its kinds itself here (`Store::new`), where in Caelumora the
//! store service hands them out: a public constructor, held by review.

pub mod api;
