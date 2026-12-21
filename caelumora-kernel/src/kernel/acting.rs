//! In whose name something acts or is built (`Acting`, issues 516, 520): what the kernel builds the
//! context of each call from, never handed in by whoever acts.

use crate::session::channel::{ChannelController, ResolvedParticipant};
use crate::user::UserManager;
use caelumora_domain::actor::ActorId;
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_entity::document::NamedUsers;
use caelumora_security::SecurityContext;
use std::sync::Arc;

/// In whose name something acts or is built: the context of each of its calls, built by the kernel
/// when the call is made - a participant's from what the controllers hold of it then, so that a
/// role taken away applies at the next call -, or one given once. Public for a plugin that acts in
/// that name later - the models' client of an agent (issue 520) -, which is given it as a service
/// of the components it builds (`BuildContext`); opaque, made by the kernel alone, and never part
/// of `caelumora-api`: a library, which does not link the kernel, cannot name it.
#[derive(Debug, Clone)]
pub struct Acting(pub(crate) ActingKind);

/// Whose an `Acting` is, and how its context is built.
#[derive(Debug, Clone)]
pub(crate) enum ActingKind {
    /// A participant of a channel, as the channel resolved it: its context as the controllers hold
    /// it now - a user's own, an agent's with its owner's rights and roles, limited by its
    /// personality, the approver's answered for by the channel's owner -, in its channel as it
    /// stands.
    Participant { participant: ResolvedParticipant, channel: Arc<ChannelController> },
    /// A context given once, whatever the initiator: a channel's or a session's owner's as it was
    /// when their components were built (`owner_context`), the system's; in a
    /// test, the one it gives (`ParticipantRuntime::acting_as`).
    Given(SecurityContext),
    /// In a test, an actor that takes part in nothing: in its own name, without roles.
    #[cfg(any(test, feature = "test-support"))]
    Itself { actor: ActorId },
}

impl Acting {
    /// The context it acts in now in its own name: of what it does of its own accord, and what it
    /// is built in.
    pub fn context(&self) -> SecurityContext {
        match &self.0 {
            ActingKind::Participant { participant, .. } => self.context_for(participant.actor_id()),
            ActingKind::Given(context) => context.clone(),
            #[cfg(any(test, feature = "test-support"))]
            ActingKind::Itself { actor } => self.context_for(*actor),
        }
    }

    /// The context it acts in now for `initiator` - who began the chain it answers, for the record,
    /// never for rights.
    pub fn context_for(&self, initiator: ActorId) -> SecurityContext {
        match &self.0 {
            ActingKind::Participant { participant, channel } => {
                participant.context_in(&channel.load(), initiator)
            }
            ActingKind::Given(context) => context.clone(),
            #[cfg(any(test, feature = "test-support"))]
            ActingKind::Itself { actor } => {
                SecurityContext { initiator_id: initiator, ..SecurityContext::new(*actor) }
            }
        }
    }
}

/// The context in which what `owner` owns is built: a channel's components, a session's commands
/// (issue 321) - what an `Acting` is given once (`ActingKind::Given`). A user's as their controller
/// gives it, with their roles as they are now; a user who no longer exists, or an owner that is no
/// user, with none - as an agent whose owner is gone. Read in the kernel's name. Whether the user
/// exists is asked of the store, not of the controllers, which keep a user's controller while a
/// channel holds it, also once the user was deleted.
///
/// # Errors
/// Whatever the store reports, other than that the user is gone.
pub(crate) async fn owner_context(
    users: &UserManager,
    owner: ActorId,
) -> StoreResult<SecurityContext> {
    let user = match owner {
        ActorId::User(id) if users.exists(id).await? => {
            users.controller(&SecurityContext::system(), id).await.optional()?
        }
        _ => None,
    };
    Ok(match user {
        Some(user) => user.security_context(),
        None => SecurityContext::new(owner),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::role::RoleId;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::{User, UserId};
    use caelumora_events::bus::EventBus;
    use caelumora_security::Policies;
    use caelumora_store::{EntityStores, Persistence};

    /// What is built for a user is built with their roles as they are now; for one who is gone, or
    /// an owner that is no user, with none.
    #[tokio::test]
    async fn an_owner_builds_with_the_roles_of_now() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let events = Arc::new(EventBus::new(&policies));
        let users = UserManager::in_stores(&stores, &events, &policies);
        let staff = RoleId::new();
        let mut alice = User { roles: vec![staff], ..make_user("alice") };
        stores.users.create(&SecurityContext::system(), &mut alice).await.unwrap();

        let hers = owner_context(&users, ActorId::User(alice.id)).await.unwrap();
        assert_eq!(hers.principal_id, ActorId::User(alice.id));
        assert_eq!(hers.roles, [staff], "her roles");
        let gone = owner_context(&users, ActorId::User(UserId::new())).await.unwrap();
        assert!(gone.roles.is_empty(), "a user who is gone has none");
        let system = owner_context(&users, ActorId::System).await.unwrap();
        assert_eq!(system.principal_id, ActorId::System);
    }

    /// A deleted owner builds with no roles, though this instance still holds their controller.
    #[tokio::test]
    async fn a_deleted_owner_builds_with_no_roles_while_their_controller_lives() {
        let policies = Policies::permitting_all();
        let stores = EntityStores::open(&Persistence::in_memory(), &policies).unwrap();
        let events = Arc::new(EventBus::new(&policies));
        let users = UserManager::in_stores(&stores, &events, &policies);
        let system = SecurityContext::system();
        let staff = RoleId::new();
        let mut alice = User { roles: vec![staff], ..make_user("alice") };
        stores.users.create(&system, &mut alice).await.unwrap();
        let held = users.controller(&system, alice.id).await.unwrap();

        stores.users.delete(&system, alice.id, &Removal::now(ActorId::System)).await.unwrap();

        let hers = owner_context(&users, ActorId::User(alice.id)).await.unwrap();
        assert!(hers.roles.is_empty(), "deleted, she has none: {:?}", hers.roles);
        drop(held);
    }
}
