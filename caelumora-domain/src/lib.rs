//! The domain: its entities, the values and messages they hold, and the rules about them, which
//! every crate of a subject builds on (docs/ARCHITECTURE.md).

#[macro_use]
pub mod macros;
pub mod actor;
pub mod agent;
pub mod approval;
pub mod chain;
pub mod channel;
pub mod command;
pub mod component;
pub mod confidentiality;
pub mod config;
pub mod content;
pub mod context;
pub mod course;
pub mod digest;
pub mod event;
pub mod external_agent;
pub mod group;
pub mod history;
pub mod inquiry;
pub(crate) mod intern;
pub mod kept;
pub mod ledger;
pub mod lock;
pub mod mention;
pub mod message;
pub mod operation;
pub mod plan;
pub mod privacy;
pub mod project;
pub mod prompt_catalogue;
pub mod query;
pub mod question;
pub mod remote;
pub mod removal;
pub mod role;
pub mod scope;
pub mod secret;
pub mod security;
pub mod session;
pub mod snapshot;
pub mod store;
pub mod template;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod text;
pub mod tool;
pub mod transcript;
pub mod turn;
pub mod user;
pub mod value;
pub mod work;
pub mod workspace;

pub use caelumora_factory::type_map;
