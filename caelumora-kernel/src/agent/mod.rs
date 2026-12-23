//! An agent as the kernel works with it, apart from the actor that runs it in a channel, which the
//! `AgentBuilder` builds by its kind (`crate::session::actor::AgentBuilder`).
//!
//! The `AgentManager` owns the agents' lifecycle, making one as its `AgentSpec` asks, and hands out
//! what this instance holds of each: its `AgentController`, the one writer of its document, and the
//! `LivePersonality` its actors answer by. The `AgentView` is an agent as a viewer reached it. How
//! what is asked of the manager fails is an `AgentError`.

mod controller;
mod manager;
mod personality;
mod spec;
mod view;

pub use controller::AgentController;
pub use manager::AgentManager;
pub use personality::LivePersonality;
pub use spec::AgentSpec;
pub use view::AgentView;

use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::store::StoreError;
use caelumora_domain::value::name::Name;
use caelumora_domain::value::ValueError;

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// No such agent, or not one the caller may read - one case, so that
    /// nothing can be probed.
    #[error("there is no agent {0}")]
    NotFound(AgentId),
    /// The personality of an agent lies in a session's or a channel's scope
    /// the agent would not lie in (issue 178).
    #[error(
        "the personality '{0}' cannot make an agent outside the session or channel it lies in"
    )]
    PersonalityOutOfScope(Name),
    /// The agent of a name asked for lies where it is asked for, but with another personality than
    /// the one asked for (issue 178): neither reused nor replaced.
    #[error("the agent '{0}' already exists where it is asked for, with another personality")]
    OfAnotherPersonality(Name),
    /// What a value was given as does not fit it: the name of an agent to
    /// make.
    #[error(transparent)]
    Invalid(#[from] ValueError),
    #[error(transparent)]
    Store(StoreError),
}

/// What the store reports, as the agent's error: that it is not there - or not the caller's to
/// see - is its `NotFound`, what was asked for and not found (issue 323); any other error stays
/// the store's.
impl From<StoreError> for AgentError {
    fn from(error: StoreError) -> Self {
        match error.not_found::<Agent>() {
            Some(id) => Self::NotFound(id),
            None => Self::Store(error),
        }
    }
}

pub type AgentResult<T> = Result<T, AgentError>;
