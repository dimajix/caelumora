//! The `user_driven_policy` component: asks every agent to respond to what a
//! user wrote, and nobody to what an agent wrote (issue 175).

use crate::component::ComponentRegistry;
use crate::session::moderator::{ResponderPolicy, Undecided};
use async_trait::async_trait;
use caelumora_api::component::{ComponentFacets, ComponentKind};
use caelumora_api::error::RegisteredTwice;
use caelumora_domain::actor::{ActorDescription, ActorId, Envelope};
use caelumora_domain::message::Message;
use caelumora_security::SecurityContext;
use std::sync::Arc;

pub const USER_DRIVEN_POLICY_KIND: &str = "user_driven_policy";

/// Asks every agent to respond to a user's message, and nobody to an agent's:
/// the agents answer when a person writes, and are quiet in between. An
/// agent's message is still delivered to the others, it only starts no turn
/// (issue 175).
#[derive(Debug, Default)]
pub struct UserDrivenPolicy;

#[async_trait]
impl ResponderPolicy for UserDrivenPolicy {
    async fn choose(
        &self,
        event: &Envelope,
        _context: &SecurityContext,
        _messages: &[Message],
        candidates: Vec<ActorDescription>,
    ) -> Result<Vec<ActorId>, Undecided> {
        // By the sender's kind, not whether what it said is of a turn: an external agent's task
        // nobody asked for ends with a message of no turn, which every agent would answer. Keyed
        // by whether the sender has turns of its own once `choose` is told it (issue 660).
        Ok(match event.context.sender_id {
            ActorId::User(_) => candidates.into_iter().map(|candidate| candidate.id).collect(),
            _ => Vec::new(),
        })
    }
}

pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegisteredTwice> {
    registry.register(
        ComponentKind::new(USER_DRIVEN_POLICY_KIND).provides::<dyn ResponderPolicy>(),
        |_descriptor, _context| {
            let mut facets = ComponentFacets::empty();
            facets.insert::<dyn ResponderPolicy>(Arc::new(UserDrivenPolicy));
            Ok(facets)
        },
    )
}
