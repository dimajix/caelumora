//! What the views read of actors, groups and scopes in the kernel's name (issues 120, 314, 475,
//! 590): what each is called, as a node shows it - an entry of an access list too -, an agent's
//! document and who deleted it; since what a name makes known is decided by where it stands, not
//! by whether its record may be read.

use super::Views;
use caelumora_domain::actor::ActorId;
use caelumora_domain::agent::{Agent, AgentId};
use caelumora_domain::group::Group;
use caelumora_domain::removal::Removal;
use caelumora_domain::scope::Scope;
use caelumora_domain::security::{AclEntry, Subject};
use caelumora_domain::snapshot::{AccessSnapshot, ScopeSnapshot};
use caelumora_domain::store::StoreResultExt;
use caelumora_domain::value::name::Name;
use caelumora_security::SecurityContext;

impl Views {
    /// The entries `acl` with whom each names called by name (issue 23), read in the kernel's name:
    /// shown to whoever may change what they are of, who may name an actor they cannot read
    /// themselves. An actor is called as `name_of` calls it, a group as `group_name` calls it, with
    /// where it lies.
    pub async fn access_snapshots(&self, acl: &[AclEntry]) -> Vec<AccessSnapshot> {
        let system = SecurityContext::system();
        let mut access = Vec::with_capacity(acl.len());
        for entry in acl {
            let (name, scope) = match entry.subject {
                Subject::Actor(actor) => (self.name_of(actor).await, None),
                Subject::Everyone => (None, None),
                Subject::Role(role) => (
                    self.policies
                        .confidentiality()
                        .roles()
                        .and_then(|roles| roles.name_of(role))
                        .map(str::to_string),
                    None,
                ),
                Subject::Group(group) => {
                    match self.stores.groups.get(&system, group).await.optional().ok().flatten() {
                        Some(group) => (self.group_name(&group).await, Some(group.name.scope)),
                        None => (None, None),
                    }
                }
            };
            access.push(AccessSnapshot { subject: entry.subject, grant: entry.grant, name, scope });
        }
        access
    }

    /// How `group` is called: a team by its name, the participants of a session or a channel by the
    /// session's or channel's, the members of a project by the project's - of a session's own by
    /// the session's, since every own is called alike (issue 467) -, read in the kernel's name.
    async fn group_name(&self, group: &Group) -> Option<String> {
        let system = SecurityContext::system();
        let session_name = async |id| {
            self.stores
                .sessions
                .get(&system, id)
                .await
                .optional()
                .ok()
                .flatten()
                .map(|s| s.name.to_string())
        };
        match group.name.scope {
            Scope::SessionScope { session_id } => session_name(session_id).await,
            Scope::ChannelScope { channel_id, .. } => self
                .stores
                .channels
                .get(&system, channel_id)
                .await
                .optional()
                .ok()
                .flatten()
                .map(|c| c.name.to_string()),
            Scope::ProjectScope { project_id } => {
                let project = self
                    .stores
                    .projects
                    .get(&system, project_id)
                    .await
                    .optional()
                    .ok()
                    .flatten()?;
                match project.name.scope {
                    Scope::SessionScope { session_id } => session_name(session_id).await,
                    _ => Some(project.name.to_string()),
                }
            }
            _ => Some(group.name.to_string()),
        }
    }

    /// Where `scope` is, as the viewer is shown it (issue 475): with the name of its user if it is
    /// a user's - whose it is, read as `name_of` reads it.
    pub async fn scope_snapshot(&self, scope: &Scope) -> ScopeSnapshot {
        let user_name = match scope {
            Scope::UserScope { user_id } => self.name_of(ActorId::User(*user_id)).await,
            _ => None,
        };
        ScopeSnapshot { scope: scope.clone(), user_name }
    }

    /// The name of `actor`; `None` for a user or agent that no longer exists. Read in the kernel's
    /// name: taking part in a session makes a name known to everybody in it - it stands at every
    /// message - even where the record itself is not theirs to read (issue 120); so does owning an
    /// agent there, which acts with its owner's authority (issue 244), reading something of a
    /// user's scope, which is theirs (issue 475), and reading a note released to the reader, which
    /// names its author as a released message names its sender (issue 655).
    pub async fn name_of(&self, actor: ActorId) -> Option<String> {
        self.name_and_owner_of(actor).await.0
    }

    /// The name of `actor`, as `name_of` reads it, and whom it answers to (issue 590): a user
    /// themselves, an agent that exists its owner, from one read of its document; no owner for one
    /// that no longer exists, nor for any other actor.
    pub(super) async fn name_and_owner_of(
        &self,
        actor: ActorId,
    ) -> (Option<String>, Option<ActorId>) {
        match actor {
            ActorId::User(id) => {
                let user = self.stores.users.get(&SecurityContext::system(), id).await.ok();
                (user.map(|user| user.username.to_string()), Some(actor))
            }
            ActorId::Agent(id) => match self.agent_of(id).await {
                Some(agent) => {
                    (Some(agent.name.to_string()), Some(agent.security_attributes.owner_id))
                }
                None => (self.deleted_agent_name(id).await.map(|name| name.to_string()), None),
            },
            other => (other.fixed_name().map(str::to_string), None),
        }
    }

    /// The name of agent `id` if it was deleted and not purged (issue 164): what it said keeps its
    /// sender. Read in the kernel's name, like its name while it exists.
    pub(super) async fn deleted_agent_name(&self, id: AgentId) -> Option<Name> {
        self.stores
            .agents
            .get_deleted(&SecurityContext::system(), id)
            .await
            .ok()
            .map(|agent| agent.entity.name.name)
    }

    /// Who deleted agent `id` and when, if it was deleted and not purged (issue 314): when it left
    /// the channels it rests in. Read in the kernel's name, like its name.
    pub(super) async fn agent_removal(&self, id: AgentId) -> Option<Removal> {
        self.stores
            .agents
            .get_deleted(&SecurityContext::system(), id)
            .await
            .ok()
            .map(|agent| agent.removal)
    }

    /// The document of agent `id` - its name, its attributes, its personality - or `None` if it no
    /// longer exists. Read in the kernel's name, like its name.
    pub(super) async fn agent_of(&self, id: AgentId) -> Option<Agent> {
        self.stores.agents.get(&SecurityContext::system(), id).await.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::testing::*;
    use crate::session::view::testing::*;
    use caelumora_domain::security::Grant;
    use caelumora_domain::user::testing::make_user;
    use caelumora_store::testing::record_users;

    /// The entries of an access list are called as the views call every actor: a user's and an
    /// agent's alike.
    #[tokio::test]
    async fn an_access_list_calls_its_users_and_agents_by_their_names() {
        let kernel = owned_kernel(Default::default());
        let stores = kernel.entity_stores();
        let alice = make_user("alice");
        record_users(stores, &[&alice]).await;
        let helper = an_agent_of(stores, ActorId::User(alice.id)).await;
        let acl = [ActorId::User(alice.id), ActorId::Agent(helper.id)]
            .map(|actor| AclEntry { subject: Subject::Actor(actor), grant: Grant::Read });

        let access = kernel.views(as_user(alice.id)).access_snapshots(&acl).await;
        assert_eq!(
            access.into_iter().map(|entry| entry.name).collect::<Vec<_>>(),
            [Some("alice".to_string()), Some("Helper".to_string())],
            "both by their names"
        );
    }
}
