//! The one writer of each document and state, held live or as stored.
//!
//! A controller of a document holds the current `Session`, `Channel`, `Agent`, `User`, `Workspace`
//! or `Project`, or writes a document nobody holds live as it is stored. It stores a change first,
//! which is where the permission is checked, and only then takes it over and announces it on the
//! event bus. A controller of a state holds the state of a channel or of a user in one, as below.
//! The documents and states themselves are the domain's.
//!
//! Every controller of a document holds it as a `LiveDocument` or, of a kind nobody holds live, as
//! a `StoredDocument`:
//!
//! - a `LiveDocument` keeps it live and holds a lock while it is changed;
//! - a `StoredDocument` begins each change from the document as stored;
//! - a change of either is a `Writing`, which stores it (the store notes when it was changed),
//!   announces it and notes it in the log.
//!
//! The controllers of agents, users, workspaces and projects read their document again on every
//! change made elsewhere (`SharedController`). A session's and a channel's are the one writer of
//! their document where the session runs, and follow none. What a controller does besides, it does
//! between the steps of a `Writing`. The user's writes the user's profile; the user record itself
//! belongs to the system and is not changed through it. The documents, their writing, the registry
//! and the shared controllers of a kind are the entity machinery's (`caelumora_entity::document`,
//! `registry`, `controller`); what lies here is the kernel's kinds' own.
//!
//! A session and its channels run in one instance, and so do their controllers. Agents and users do
//! not belong to a session: one of them takes part in several, perhaps in several instances. Nor do
//! workspaces, one of which may be attached to several sessions and used directly too, nor
//! projects, which several sessions lie in. The `ControllerManager` keeps one controller per
//! session, per channel, per agent, per user, per workspace and per project of its instance, shared
//! by all that use it (`LiveRegistry`). Those of agents, users, workspaces and projects are kept by
//! their kind's `SharedControllers`, which makes them by the kind's loader (`ControllerLoader`),
//! hands them out to whom may read them, and takes the changes announced about them into them. A
//! session's and a channel's take their document over as it is given them, as the session or the
//! channel starts.
//!
//! A channel's state and a user's in a channel have controllers of their own, which hold it as a
//! `LiveState`. That is what a `LiveDocument` is for a document, but for the order: loaded once,
//! changed in memory under its lock, then stored with what changed of it, which the store asks no
//! permission for. The `ControllerManager` keeps them in a `LiveRegistry` too, by the channel, or
//! the user and the channel. Written by nobody else in the instance, they follow no change
//! announced.
//!
//! A personality is kept the same way, though it has no controller, since it has no writer:
//! personalities are changed in the store, and its `LivePersonality` holds the one copy what runs
//! answers from, taken in whenever it is asked for.

mod agent;
mod channel;
mod channel_state;
mod manager;
mod personality;
mod project;
mod session;
mod state;
mod team;
mod user;
mod user_channel_state;
mod workspace;

pub use agent::AgentController;
pub use channel::ChannelController;
pub(crate) use channel_state::{Announcements, ChannelStateController};
pub use manager::ControllerManager;
pub use personality::LivePersonality;
pub use project::ProjectController;
pub use session::SessionController;
pub use team::TeamController;
pub use user::UserController;
pub use user_channel_state::UserChannelStateController;
pub use workspace::WorkspaceController;

use caelumora_domain::approval::ApprovalRule;
use caelumora_domain::store::{StoreError, StoreResult};

/// Nothing if a place may keep every one of `rules` (issue 13): a
/// session's or a channel's rules only ask or deny, everywhere within it.
///
/// # Errors
/// `StoreError::Validation` naming the first rule that does not, and why.
fn check_restricting(rules: &[ApprovalRule]) -> StoreResult<()> {
    for rule in rules {
        rule.check_restricting().map_err(|e| {
            StoreError::Validation(format!("the rule for `{}`: {e}", rule.matcher.tool))
        })?;
    }
    Ok(())
}
