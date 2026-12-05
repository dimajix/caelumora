//! A prototype of a kind's complete lifecycle and the cascade of a holder (issue 639), apart from
//! the code base: the bounds of the guard, the companions and `LiesIn`, with the channel as
//! holder, and the cascade written once.

pub mod cascade;
pub mod companions;
pub mod domain;
pub mod holders;
pub mod lifecycle;
pub mod store;
