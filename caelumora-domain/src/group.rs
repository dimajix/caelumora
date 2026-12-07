//! A group (issues 286, 304): a list of actors that an access list names as
//! one subject (`Subject::Group`), so that what is shared with a team, or
//! with whoever takes part in a session or a channel, follows who belongs to
//! it without a copy of its members in every list.
//!
//! There are three kinds, told apart by where a group lies:
//!
//! - a **team**, which a user makes and keeps: users only, in the global
//!   scope or its owner's;
//! - the **participants** of a session or a channel: users and agents, kept
//!   by that session or channel alone (`SessionController`,
//!   `ChannelController`), lying in its scope and gone with it;
//! - the **members** of a project (issue 467): users, kept by the project
//!   alone, lying in its scope and gone with it.
//!
//! A group that is no team has the id of what it belongs to
//! (`GroupId::of_session`, `GroupId::of_channel`, `GroupId::of_project`) - a
//! one-to-one relation by a shared key -, so that whoever names it needs
//! nothing but the id of the session, channel or project.
//!
//! A group is read by its owner and by its members: its own access list
//! names the group itself (`Group::new`). Groups hold no groups.
//!
//! What has members named by hand and replaced as a whole - a team, the members of a project - is
//! `Membered`, which the kernel sets alike for both (`Writing::set_members`, issue 677).

use crate::actor::ActorId;
use crate::channel::{Channel, ChannelId, Participant};
use crate::event::GlobalEvent;
use crate::project::{Project, ProjectId};
use crate::query::{Field, FieldValue, Filter};
use crate::scope::{Scope, Scoped, ScopedField};
use crate::security::{Grant, Secured, SecuredMut, SecurityAttributes, Subject};
use crate::session::{Session, SessionId};
use crate::store::{EntityKind, NoEntity, StoreRecord, Stored};
use crate::user::UserId;
use crate::value::name::{Name, Named, ScopedName};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

define_id!(GroupId);

impl GroupId {
    /// The group of the participants of session `session`: the session's
    /// own id.
    pub fn of_session(session: SessionId) -> Self {
        Self(session.0)
    }

    /// The group of the participants of channel `channel`: the channel's
    /// own id.
    pub fn of_channel(channel: ChannelId) -> Self {
        Self(channel.0)
    }

    /// The group of the members of project `project`: the project's own id.
    pub fn of_project(project: ProjectId) -> Self {
        Self(project.0)
    }
}

/// What a query of groups may name (issue 308). `Member` is an element of
/// `Members`, the whole of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupField {
    /// Where it lies: a `Scope`.
    Scope,
    /// Who owns it: an `ActorId`.
    Owner,
    /// Who belongs to it.
    Members,
    /// A member, within `Members`: an `ActorId`.
    Member,
}

impl ScopedField for GroupField {
    const SCOPE: Self = GroupField::Scope;
}

impl Field for GroupField {
    fn path(self) -> &'static [&'static str] {
        match self {
            GroupField::Scope => &["scope"],
            GroupField::Owner => &["security_attributes", "owner_id"],
            GroupField::Members => &["members"],
            GroupField::Member => &[],
        }
    }
}

/// The conditions a list of groups is asked by.
impl Filter<GroupField> {
    /// The teams (issue 317): the groups that lie where a team lies - the
    /// global scope or a user's -, not the participants of a session or
    /// channel, nor the members of a project (`Group::is_team`).
    pub fn teams() -> Self {
        Filter::is_in(
            GroupField::Scope,
            [FieldValue::variant("GlobalScope"), FieldValue::variant("UserScope")],
        )
    }

    /// The groups `actor` belongs to (`Group::has_member`).
    pub fn with_member(actor: ActorId) -> Self {
        Filter::any(GroupField::Members, Filter::eq(GroupField::Member, actor))
    }

    /// The teams of `actor`: those it owns or belongs to (`Filter::teams`,
    /// `Group::has_member`).
    pub fn teams_of(actor: ActorId) -> Self {
        Filter::all_of([
            Filter::teams(),
            Filter::Or(vec![Filter::eq(GroupField::Owner, actor), Filter::with_member(actor)]),
        ])
    }
}

/// A change of a group, as it was asked (issue 248).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GroupUpdateEvent {
    /// Someone joined or left it; who belongs to it is told only to who may
    /// read it.
    MembersChanged,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    /// What it is found by and where it lies (issue 250): a team in the
    /// global scope or its owner's, the participants of a session or a
    /// channel in that session's or channel's scope, the members of a
    /// project in the project's.
    #[serde(flatten)]
    pub name: ScopedName,
    /// Who belongs to it: users, and for the participants of a session or
    /// channel its agents too.
    pub members: Vec<ActorId>,
    /// Its owner - the user who made a team, the owner of the session,
    /// channel or project it belongs to - and an access list that names the
    /// group itself, so that its members read it.
    pub security_attributes: SecurityAttributes,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

impl Group {
    /// The name of every group of participants, in its session's or
    /// channel's scope.
    pub const PARTICIPANTS: &'static str = "participants";

    /// The name of every group of a project's members, in its scope.
    pub const MEMBERS: &'static str = "members";

    /// A new team of `owner`, of `name` where it lies, with nobody in it
    /// yet; read by its owner and its members.
    pub fn team(name: ScopedName, owner: ActorId) -> Self {
        Self::new(GroupId::new(), name, owner, Vec::new())
    }

    /// The group of the participants of `session`, as they are now: its
    /// users and agents, owned by the session's owner.
    pub fn of_session(session: &Session) -> Self {
        let name = ScopedName {
            name: Self::participants_name(),
            scope: Scope::SessionScope { session_id: session.id },
        };
        Self::new(
            GroupId::of_session(session.id),
            name,
            session.security_attributes.owner_id,
            Self::members_among(&session.participants),
        )
    }

    /// The group of the participants of `channel`, as they are now: its
    /// users and agents - not its approver -, owned by the channel's owner.
    pub fn of_channel(channel: &Channel) -> Self {
        let name = ScopedName {
            name: Self::participants_name(),
            scope: Scope::ChannelScope { session_id: channel.session_id, channel_id: channel.id },
        };
        Self::new(
            GroupId::of_channel(channel.id),
            name,
            channel.security_attributes.owner_id,
            Self::members_among(&channel.participants),
        )
    }

    /// The group of the members of `project`, as they are now: its users,
    /// owned by the project's owner.
    pub fn of_project(project: &Project) -> Self {
        let name = ScopedName {
            name: Name::fixed(Self::MEMBERS),
            scope: Scope::ProjectScope { project_id: project.id },
        };
        Self::new(
            GroupId::of_project(project.id),
            name,
            project.security_attributes.owner_id,
            project.members.iter().map(|member| ActorId::User(*member)).collect(),
        )
    }

    fn new(id: GroupId, name: ScopedName, owner: ActorId, members: Vec<ActorId>) -> Self {
        let now = Utc::now();
        Self {
            id,
            name,
            members,
            security_attributes: SecurityAttributes::owned_by(owner)
                .granting(Subject::Group(id), Grant::Read),
            created_at: now,
            updated_at: now,
            record: StoreRecord::default(),
        }
    }

    fn participants_name() -> Name {
        Name::fixed(Self::PARTICIPANTS)
    }

    /// The members that `participants` make: each of them.
    fn members_among(participants: &[Participant]) -> Vec<ActorId> {
        participants.iter().map(Participant::actor_id).collect()
    }

    /// Whether it is a team, which its owner changes by hand - not the
    /// participants of a session or a channel, nor the members of a
    /// project, kept by what they belong to alone (`Filter::teams`).
    pub fn is_team(&self) -> bool {
        matches!(self.name.scope, Scope::GlobalScope | Scope::UserScope { .. })
    }

    /// Whether `actor` belongs to it.
    pub fn has_member(&self, actor: ActorId) -> bool {
        self.members.contains(&actor)
    }
}

impl Stored for Group {
    const KIND: EntityKind = EntityKind::new("group");
    type Id = GroupId;
    type Within = NoEntity;
    type Field = GroupField;

    fn id(&self) -> GroupId {
        self.id
    }

    fn address(&self) -> GroupId {
        self.id()
    }

    fn unique_name(&self) -> Option<ScopedName> {
        Some(self.scoped_name())
    }

    fn record(&self) -> &StoreRecord {
        &self.record
    }

    fn record_mut(&mut self) -> &mut StoreRecord {
        &mut self.record
    }

    fn touch(&mut self, at: DateTime<Utc>) {
        self.updated_at = at;
    }

    /// The participants of a session or channel lie in its scope, with its
    /// id, and hold users and agents; the members of a project lie in its
    /// scope, with its id, and hold users alone; a team lies in the global scope or its owner's,
    /// and holds users alone (issue 255: an agent is reached through its owner) - whose it is, is
    /// the policy's to say (`AccessPolicy::owner_of_new`, issue 641). No group holds the system or
    /// nobody.
    fn validate(&self) -> Result<(), String> {
        if self.members.iter().any(|m| !matches!(m, ActorId::User(_) | ActorId::Agent(_))) {
            return Err("a group holds users and agents alone".to_string());
        }
        let owner = self.security_attributes.owner_id;
        match &self.name.scope {
            Scope::SessionScope { session_id } if self.id == GroupId::of_session(*session_id) => {
                Ok(())
            }
            Scope::ChannelScope { channel_id, .. }
                if self.id == GroupId::of_channel(*channel_id) =>
            {
                Ok(())
            }
            Scope::SessionScope { .. } | Scope::ChannelScope { .. } => {
                Err("a group in a session's or channel's scope is its participants, with its id"
                    .to_string())
            }
            Scope::ProjectScope { project_id } if self.id != GroupId::of_project(*project_id) => {
                Err("a group in a project's scope is its members, with its id".to_string())
            }
            Scope::ProjectScope { .. }
                if self.members.iter().any(|m| matches!(m, ActorId::Agent(_))) =>
            {
                Err("a project's members are users".to_string())
            }
            Scope::ProjectScope { .. } => Ok(()),
            _ if self.members.iter().any(|m| matches!(m, ActorId::Agent(_))) => {
                Err("a team holds users alone".to_string())
            }
            Scope::GlobalScope => Ok(()),
            Scope::UserScope { user_id } if ActorId::User(*user_id) == owner => Ok(()),
            Scope::UserScope { .. } => {
                Err("a team lies in no other user's scope than its owner's".to_string())
            }
            Scope::GroupScope { .. } => {
                Err("a team lies in the global scope or its owner's".to_string())
            }
        }
    }
}

impl Secured for Group {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl SecuredMut for Group {
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes {
        &mut self.security_attributes
    }
}

impl Named for Group {
    fn rename(&mut self, name: Name) {
        self.name.name = name;
    }
}

/// A document whose members are users named by hand and replaced as a whole - a team, the members
/// of a project (issues 286, 467) -, as `Writing::set_members` replaces them alike for both.
pub trait Membered: Stored {
    /// Its members, as the subjects an event reaches: who leaves is told besides.
    fn member_subjects(&self) -> Vec<Subject>;

    /// Makes `members` its members.
    fn set_members(&mut self, members: Vec<UserId>);

    /// The change announced once its members were set - with them where its kind's event says
    /// them (`ProjectUpdateEvent::MembersChanged`), without where it does not
    /// (`GroupUpdateEvent::MembersChanged`).
    fn members_changed(&self) -> GlobalEvent;
}

/// A team's members are users, named by hand (issue 286); who belongs to the group of the
/// participants of a session or a channel, or of a project's members, follows what it belongs to.
impl Membered for Group {
    fn member_subjects(&self) -> Vec<Subject> {
        self.members.iter().copied().map(Subject::Actor).collect()
    }

    fn set_members(&mut self, members: Vec<UserId>) {
        self.members = members.into_iter().map(ActorId::User).collect();
    }

    fn members_changed(&self) -> GlobalEvent {
        GlobalEvent::updated::<Group>(&self.id, &GroupUpdateEvent::MembersChanged)
    }
}

impl Scoped for Group {
    fn scoped_name(&self) -> ScopedName {
        self.name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentId;
    use crate::approval::{ApprovalStrategy, Approver};
    use crate::channel::InternalActor;
    use crate::user::UserId;

    fn team(scope: Scope, owner: UserId) -> Group {
        Group::team(ScopedName::new("project", scope).unwrap(), ActorId::User(owner))
    }

    #[test]
    fn a_team_lies_in_the_global_scope_or_its_owners_and_holds_users() {
        let alice = UserId::new();
        for scope in [Scope::GlobalScope, Scope::UserScope { user_id: alice }] {
            assert!(team(scope.clone(), alice).validate().is_ok(), "{scope:?}");
        }
        assert!(
            team(Scope::UserScope { user_id: UserId::new() }, alice).validate().is_err(),
            "another's scope"
        );
        assert!(
            team(Scope::SessionScope { session_id: SessionId::new() }, alice).validate().is_err(),
            "a session's scope is its participants'"
        );
        let mut with_agent = team(Scope::GlobalScope, alice);
        with_agent.members.push(ActorId::Agent(AgentId::new()));
        assert!(with_agent.validate().is_err(), "an agent is reached through its owner");
        let mut with_system = team(Scope::GlobalScope, alice);
        with_system.members.push(ActorId::System);
        assert!(with_system.validate().is_err());
    }

    /// The condition of the teams (issue 317) meets exactly the groups that
    /// are teams: not the participants of a session or channel, nor the
    /// members of a project.
    #[test]
    fn the_teams_are_what_is_no_group_of_participants_or_members() {
        let alice = UserId::new();
        let session = SessionId::new();
        let mut channel = Channel::build(
            ChannelId::new(),
            session,
            ActorId::User(alice),
            Name::new("main").unwrap(),
            Default::default(),
            Default::default(),
            None,
        );
        channel.participants = vec![Participant::User(alice)];
        let session_group = Group {
            id: GroupId::of_session(session),
            name: ScopedName {
                name: Group::participants_name(),
                scope: Scope::SessionScope { session_id: session },
            },
            ..team(Scope::GlobalScope, alice)
        };
        let members = Group::of_project(&Project::new(
            ScopedName::new("report", Scope::GlobalScope).unwrap(),
            ActorId::User(alice),
        ));
        for group in [
            team(Scope::GlobalScope, alice),
            team(Scope::UserScope { user_id: alice }, alice),
            Group::of_channel(&channel),
            session_group,
            members,
        ] {
            let document = serde_json::to_value(&group).unwrap();
            assert_eq!(
                Filter::teams().matches(&document),
                group.is_team(),
                "{:?}",
                group.name.scope
            );
        }
    }

    /// The condition of the groups of an actor meets exactly those it is a
    /// member of - not one it owns alone.
    #[test]
    fn the_groups_with_a_member_are_those_it_belongs_to() {
        let alice = UserId::new();
        let bob = ActorId::User(UserId::new());
        let carol = ActorId::User(UserId::new());
        let group = Group { members: vec![bob], ..team(Scope::GlobalScope, alice) };
        let document = serde_json::to_value(&group).unwrap();
        for actor in [bob, ActorId::User(alice), carol] {
            assert_eq!(
                Filter::with_member(actor).matches(&document),
                group.has_member(actor),
                "{actor}"
            );
        }
    }

    /// The condition of an actor's teams meets exactly the teams it owns or
    /// belongs to.
    #[test]
    fn the_teams_of_an_actor_are_those_it_owns_or_belongs_to() {
        let (alice, bob, carol) = (UserId::new(), UserId::new(), ActorId::User(UserId::new()));
        let his = ActorId::User(bob);
        let session = SessionId::new();
        let participants = Group {
            members: vec![his],
            id: GroupId::of_session(session),
            name: ScopedName {
                name: Group::participants_name(),
                scope: Scope::SessionScope { session_id: session },
            },
            ..team(Scope::GlobalScope, alice)
        };
        let groups = [
            Group { members: vec![his], ..team(Scope::GlobalScope, alice) },
            team(Scope::UserScope { user_id: bob }, bob),
            team(Scope::GlobalScope, alice),
            participants,
        ];
        for group in groups {
            let document = serde_json::to_value(&group).unwrap();
            for actor in [his, ActorId::User(alice), carol] {
                let theirs = group.is_team()
                    && (group.security_attributes.owner_id == actor || group.has_member(actor));
                assert_eq!(
                    Filter::teams_of(actor).matches(&document),
                    theirs,
                    "{actor} of {:?}",
                    group.name
                );
            }
        }
    }

    #[test]
    fn the_names_of_participants_and_members_are_names() {
        assert!(Name::new(Group::PARTICIPANTS).is_ok());
        assert!(Name::new(Group::MEMBERS).is_ok());
    }

    #[test]
    fn a_team_is_read_by_its_members() {
        let group = team(Scope::GlobalScope, UserId::new());
        assert!(group
            .security_attributes
            .acl
            .iter()
            .any(|entry| entry.subject == Subject::Group(group.id) && entry.grant == Grant::Read));
    }

    #[test]
    fn the_participants_of_a_channel_have_its_id_and_hold_its_users_and_agents() {
        let (alice, agent) = (UserId::new(), AgentId::new());
        let mut channel = Channel::build(
            ChannelId::new(),
            SessionId::new(),
            ActorId::User(alice),
            Name::new("main").unwrap(),
            Default::default(),
            Default::default(),
            None,
        );
        channel.participants = vec![Participant::User(alice), Participant::Agent(agent)];
        channel.internal_actors =
            vec![InternalActor::Approver(Approver::new(ApprovalStrategy::Any))];
        let group = Group::of_channel(&channel);
        assert_eq!(group.id, GroupId::of_channel(channel.id));
        assert_eq!(
            group.members,
            [ActorId::User(alice), ActorId::Agent(agent)],
            "its users and agents, no approver (issue 420)"
        );
        assert!(!group.is_team());
        assert!(group.validate().is_ok());
        let stray = Group { id: GroupId::new(), ..group };
        assert!(stray.validate().is_err(), "only with the channel's id");
    }

    /// The members of a project (issue 467) lie in its scope with its id,
    /// owned by its owner, and are its users alone.
    #[test]
    fn the_members_of_a_project_have_its_id_and_hold_its_users() {
        let (alice, bob) = (UserId::new(), UserId::new());
        let project = Project {
            members: vec![bob],
            ..Project::new(
                ScopedName::new("report", Scope::GlobalScope).unwrap(),
                ActorId::User(alice),
            )
        };
        let group = Group::of_project(&project);
        assert_eq!(
            (group.id, &group.name.scope),
            (GroupId::of_project(project.id), &Scope::ProjectScope { project_id: project.id })
        );
        assert_eq!(
            (group.members.as_slice(), group.security_attributes.owner_id),
            ([ActorId::User(bob)].as_slice(), ActorId::User(alice))
        );
        assert!(!group.is_team() && group.validate().is_ok());
        let stray = Group { id: GroupId::new(), ..group.clone() };
        assert!(stray.validate().is_err(), "only with the project's id");
        let with_an_agent = Group { members: vec![ActorId::Agent(AgentId::new())], ..group };
        assert!(with_an_agent.validate().is_err(), "users alone");
    }
}
