//! `ActorDirectory`: the users and agents the sessions name, resolved to what they are in this
//! instance.

use super::resolved::{ResolvedKind, ResolvedParticipant};
use crate::agent::AgentManager;
use crate::session::actor::ChannelAnswering;
use crate::user::UserManager;
use anyhow::Result;
use caelumora_api::actor::Answering;
use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::{Channel, ChannelId, Participant, ThreadId};
use caelumora_domain::session::SessionId;
use caelumora_domain::store::{StoreResult, StoreResultExt};
use caelumora_security::SecurityContext;
use std::sync::Arc;
use tracing::warn;

/// The users and agents the sessions name, resolved to what they are in this instance: the
/// participant an actor is built from, and the name it is shown with.
///
/// It asks in the kernel's name.
#[derive(Debug, Clone)]
pub(crate) struct ActorDirectory {
    users: Arc<UserManager>,
    agents: Arc<AgentManager>,
}

impl ActorDirectory {
    /// The directory of the users and agents `users` and `agents` hand out the controllers of.
    pub fn new(users: &Arc<UserManager>, agents: &Arc<AgentManager>) -> Self {
        Self { users: Arc::clone(users), agents: Arc::clone(agents) }
    }

    /// `participant` of channel `channel` of `session`, or of the session alone without one, with
    /// its controller, an agent also with its personality.
    ///
    /// `None` if its user or agent does not exist, deleted ones included. Whether it may run is
    /// not asked (`Participation::require_runnable`).
    ///
    /// # Errors
    /// Whatever else the store reports, also that an agent's personality is gone.
    pub async fn resolve(
        &self,
        participant: &Participant,
        session: SessionId,
        channel: Option<ChannelId>,
    ) -> Result<Option<ResolvedParticipant>> {
        let system = SecurityContext::system();
        let kind = match participant {
            Participant::User(id) => {
                self.users.controller(&system, *id).await.optional()?.map(ResolvedKind::User)
            }
            // Asked of the store: of a deletion another process sharing the store made, the
            // controller that lives here hears from nobody.
            Participant::Agent(id) if !self.agents.exists(*id).await? => None,
            Participant::Agent(id) => {
                match self.agents.controller(&system, *id).await.optional()? {
                    Some(agent) => {
                        let personality = self.agents.live_personality(agent.personality_id());
                        Some(ResolvedKind::Agent(agent, personality.await?))
                    }
                    None => None,
                }
            }
        };
        Ok(kind.map(|kind| ResolvedParticipant::new(kind, session, channel)))
    }

    /// Those of `participants`, of `channel`, that exist, resolved (`resolve`).
    ///
    /// # Errors
    /// As `resolve`.
    pub async fn resolve_existing(
        &self,
        participants: &[Participant],
        channel: &Channel,
    ) -> Result<Vec<ResolvedParticipant>> {
        let mut resolved = Vec::with_capacity(participants.len());
        for participant in participants {
            let found = self.resolve(participant, channel.session_id, Some(channel.id));
            resolved.extend(found.await?);
        }
        Ok(resolved)
    }

    /// What `actor` is called: its user's or agent's current name, or its fixed one
    /// (`ActorId::fixed_name`). One that cannot be named, a deleted user among them, is called by
    /// its id, which is logged, as the views call one they find no more.
    pub async fn named(&self, actor: ActorId) -> String {
        self.name_of(actor).await.unwrap_or_else(|e| {
            warn!("Cannot name {}: {}", actor, e);
            actor.to_string()
        })
    }

    /// How `channel` speaks in the name of `context`'s caller, in `thread`: the context of its
    /// announcements (`ChannelAnswering::in_channel`), the caller called as `named` calls them.
    pub async fn answering(
        &self,
        channel: &Channel,
        context: &SecurityContext,
        thread: ThreadId,
    ) -> Answering {
        let name = self.named(context.caller_id).await;
        Answering::in_channel(channel.session_id, channel.id, name, context).in_thread(thread)
    }

    /// The name `actor` is shown with.
    ///
    /// # Errors
    /// `StoreError::NotFound` if the user or agent does not exist; whatever else the store reports.
    async fn name_of(&self, actor: ActorId) -> StoreResult<String> {
        let system = SecurityContext::system();
        match actor {
            ActorId::User(id) => Ok(self.users.controller(&system, id).await?.username()),
            ActorId::Agent(id) => Ok(self.agents.controller(&system, id).await?.name()),
            other => Ok(other.fixed_name().unwrap_or_default().to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestKernel;
    use caelumora_domain::agent::testing::make_personality;
    use caelumora_domain::approval::ApproverId;
    use caelumora_domain::removal::Removal;
    use caelumora_domain::user::testing::make_user;
    use caelumora_domain::user::UserId;
    use caelumora_store::testing::stored_agent;

    #[tokio::test]
    async fn an_actor_is_named_by_its_entity_or_by_what_it_is() {
        let kernel = TestKernel::default().build();
        let stores = kernel.entity_stores();
        let mut user = make_user("alice");
        stores.users.create(&SecurityContext::system(), &mut user).await.unwrap();
        let owner = ActorId::User(user.id);
        let agent = stored_agent(stores, "helper", make_personality("plain"), owner).await;
        let directory = ActorDirectory::new(kernel.user_manager(), kernel.agent_manager());

        let approver = ActorId::Approver(ApproverId::new());
        let mut names = Vec::new();
        for actor in [owner, ActorId::Agent(agent.id), approver, ActorId::System] {
            names.push(directory.named(actor).await);
        }
        assert_eq!(names, ["alice", "helper", "Approver", "system"]);
        let nobody = ActorId::User(UserId::new());
        assert_eq!(directory.named(nobody).await, nobody.to_string(), "by its id");
    }

    /// A deleted user is resolved no longer, though this instance still holds their controller.
    #[tokio::test]
    async fn a_deleted_user_is_not_resolved_while_their_controller_lives() {
        let kernel = TestKernel::default().build();
        let system = SecurityContext::system();
        let stores = kernel.entity_stores();
        let mut user = make_user("alice");
        stores.users.create(&system, &mut user).await.unwrap();
        let held = kernel.user_manager().controller(&system, user.id).await.unwrap();
        let directory = ActorDirectory::new(kernel.user_manager(), kernel.agent_manager());
        let alice = Participant::User(user.id);
        let session = SessionId::new();
        let found = directory.resolve(&alice, session, None).await.unwrap();
        assert!(found.is_some(), "resolved while she exists");

        stores.users.delete(&system, user.id, &Removal::now(ActorId::System)).await.unwrap();

        let found = directory.resolve(&alice, session, None).await.unwrap();
        assert!(found.is_none(), "not resolved once deleted");
        drop(held);
    }
}
