//! The live documents of a running session and their one writer each (issue 86): a controller holds
//! the current `Session`, `Channel`, `Agent`, `User` or `Workspace`, stores a change first - which
//! is where the permission is checked - and only then takes it over and announces it on the event
//! bus. The documents themselves are the domain's; keeping them live, writing them and announcing
//! is the kernel's.
//!
//! Every controller holds its document as a `LiveDocument` (issue 358), which keeps it live, holds
//! a lock while it is changed, stores it - with when it was changed (`Updatable::touch`) -,
//! announces it, and notes each change in the log. The controllers the `ControllerManager` keeps
//! read their document anew on every change made elsewhere (`SharedController`); a session's and a
//! channel's are the one writer of their document where the session runs, and follow none (issue
//! 590). What a controller does besides, it does between the steps of a `Writing`. The user's
//! writes the user's profile; the user record itself belongs to the system and is not changed
//! through it.
//!
//! A session and its channels run in one instance, and so do their controllers. Agents and users
//! do not belong to a session: one of them takes part in several, perhaps in several instances. Nor
//! do workspaces: one may be attached to several sessions, and is used directly too (issue 344),
//! nor projects, which several sessions lie in (issue 467). The `ControllerManager` keeps one
//! controller per agent, per user, per workspace and per project of its instance, shared by all
//! that use it (`LiveRegistry`), and takes the changes announced about them into those controllers
//! (issue 121).
//!
//! A personality is kept the same way, though it has no controller, since it has no writer:
//! personalities are changed in the store, and its `LivePersonality` holds the one copy what runs
//! answers from, taken in anew whenever it is asked for (issue 406).

mod agent;
mod channel;
mod document;
mod follower;
mod manager;
mod personality;
mod project;
mod registry;
mod session;
mod user;
mod workspace;

pub use agent::AgentController;
pub use channel::ChannelController;
pub use manager::ControllerManager;
pub use personality::LivePersonality;
pub use project::ProjectController;
pub use session::SessionController;
pub use user::UserController;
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
