//! What an entity carries of who may reach it (issues 11, 23): its owner
//! and its access list, and what a policy learns besides of the groups the
//! list names.

use crate::actor::ActorId;
use crate::group::GroupId;
use crate::query::FieldValue;
use crate::role::RoleId;
use crate::user::UserId;
use serde::{Deserialize, Serialize};
use std::iter;

/// Who an entity belongs to and who else may reach it - what a policy
/// decides by (issues 11, 23).
///
/// The owner may do everything with it, implicitly and unrevocably; the
/// access list only adds - allow-only, the union of its entries, without
/// precedence. Every entity has an owner (issue 491): what a seed file
/// leaves without attributes is the system's (`systems`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecurityAttributes {
    pub owner_id: ActorId,
    /// May be left out where the attributes are written by hand - a seed
    /// file (issue 108).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub acl: Vec<AclEntry>,
}

impl SecurityAttributes {
    /// Attributes of an entity owned by `owner`, with an empty access list.
    pub const fn owned_by(owner: ActorId) -> Self {
        Self { owner_id: owner, acl: Vec::new() }
    }

    /// Attributes of what the system owns, with an empty access list: what a
    /// seed file leaves out.
    pub const fn systems() -> Self {
        Self::owned_by(ActorId::System)
    }

    /// These attributes, granting `subject` what `grant` covers besides.
    pub fn granting(mut self, subject: Subject, grant: Grant) -> Self {
        self.acl.push(AclEntry { subject, grant });
        self
    }

    /// Uses up the invitation of `actor` (issue 221): removes the entry that lets them alone join
    /// (`Join` for `Subject::Actor`), so that they cannot take themselves in again once removed;
    /// one for a role, a group or everyone is a rule, not an invitation, and stays.
    pub fn use_up_invitation(&mut self, actor: ActorId) {
        let invitation = AclEntry::invitation(actor);
        self.acl.retain(|entry| *entry != invitation);
    }

    /// Gives `subject` an entry of its own that reaches as far as `grant` (issue 638): its entries
    /// replaced by one granting that, unless one grants as much already - then `false`, and the
    /// list is unchanged. Of the list alone: whether `subject` reaches the entity otherwise - as
    /// its owner, by a role, a group or everyone - is the policy's, not asked here; the entry is
    /// `subject`'s own, so that `unshare` takes back what this gave and nothing else.
    pub fn share(&mut self, subject: Subject, grant: Grant) -> bool {
        if self.acl.iter().any(|entry| entry.subject == subject && entry.grant.covers(grant)) {
            return false;
        }
        self.acl.retain(|entry| entry.subject != subject);
        self.acl.push(AclEntry { subject, grant });
        true
    }

    /// Takes the entries of `subject` away (issue 638); `false` if there were none. Of the list
    /// alone, as `share`: whatever else lets `subject` reach the entity stays.
    pub fn unshare(&mut self, subject: Subject) -> bool {
        let before = self.acl.len();
        self.acl.retain(|entry| entry.subject != subject);
        self.acl.len() != before
    }

    /// Gives the invitation of `actor` back (issues 564, 590), where `before` - these attributes as
    /// they were before it was used up - held it and these do not: what undoing a taking-in sets
    /// back of `use_up_invitation`.
    pub fn give_back_invitation(&mut self, actor: ActorId, before: &SecurityAttributes) {
        let invitation = AclEntry::invitation(actor);
        if before.acl.contains(&invitation) && !self.acl.contains(&invitation) {
            self.acl.push(invitation);
        }
    }

    /// These attributes, letting `subjects` read besides.
    pub fn granting_read(self, subjects: impl IntoIterator<Item = Subject>) -> Self {
        subjects
            .into_iter()
            .fold(self, |attributes, subject| attributes.granting(subject, Grant::Read))
    }

    /// Nothing if the attributes may be stored as they are: the owner is someone who answers for
    /// the entity, and an entry names someone - a user, an agent or the system, never nobody, an
    /// approver or a delegate (issue 491). Whom something may belong to, and whom an entry may
    /// grant a right, is the policy's to say (`AccessPolicy::owner_of_new`, `grantable`, issue
    /// 641).
    pub fn validate(&self) -> Result<(), String> {
        if !is_someone(self.owner_id) {
            return Err(format!("an entity is owned by someone, not {}", self.owner_id));
        }
        for entry in &self.acl {
            if let Subject::Actor(actor) = entry.subject {
                if !is_someone(actor) {
                    return Err(format!("an access list names someone, not {actor}"));
                }
            }
        }
        Ok(())
    }
}

/// One entry of an access list (issue 23): whom it grants what.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AclEntry {
    pub subject: Subject,
    pub grant: Grant,
}

impl AclEntry {
    /// The invitation of `actor` (issue 221): the entry that lets them alone join.
    pub const fn invitation(actor: ActorId) -> Self {
        Self { subject: Subject::Actor(actor), grant: Grant::Join }
    }
}

/// Whom an entry of an access list grants something (issue 23). Matched
/// against the context's principal - an agent's owner -, and for what is
/// read also against its caller, an agent for what it takes part in itself
/// (issue 264).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// An actor the policy lets be granted a right (`AccessPolicy::grantable`, issue 641) - by
    /// default a user.
    Actor(ActorId),
    /// Whoever holds the role - an agent by its owner's roles, its personality's limiting roles
    /// asked beside them (issue 605).
    Role(RoleId),
    /// The members of a group (issues 286, 304) - a team, or the current
    /// participants of a session or a channel -, as the policy learns from
    /// its `Memberships`, while the group is there; once it is deleted, for
    /// being told of a deletion alone (`Verb::HearDeleted`).
    Group(GroupId),
    /// Everyone who may be granted a right (`AccessPolicy::grantable`, issues 221, 641) - by
    /// default every user, an agent by its owner -, as for a session or channel anybody may join.
    Everyone,
}

/// A subject as a query compares it, after serde's tags:
/// `{"actor": {"User": "…"}}`, `{"role": "…"}`.
impl From<Subject> for FieldValue {
    fn from(subject: Subject) -> Self {
        match subject {
            Subject::Actor(actor) => FieldValue::tagged("actor", actor),
            Subject::Role(role) => FieldValue::tagged("role", role),
            Subject::Group(group) => FieldValue::tagged("group", group),
            Subject::Everyone => FieldValue::Text("everyone".to_string()),
        }
    }
}

/// What an entry of an access list grants (issue 23). What is none of
/// them - changing the attributes, deleting, reclassifying - is the
/// owner's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grant {
    /// Getting, listing, downloading, using.
    Read,
    /// Changing the content, besides reading it: a workspace's files, an
    /// artifact's versions.
    Write,
    /// Taking oneself into a session or channel (issue 221, `JOIN`) - and
    /// nothing else: who may join reads nothing of it before they did, and
    /// who reads it may not join by that. A personal entry is an invitation,
    /// used up as it is taken.
    Join,
}

impl Grant {
    /// Every grant there is.
    pub const ALL: [Grant; 3] = [Grant::Read, Grant::Write, Grant::Join];

    /// Whether this grant covers what `needed` asks for: each itself, and
    /// writing reading.
    pub fn covers(self, needed: Grant) -> bool {
        self == needed || (self == Grant::Write && needed == Grant::Read)
    }

    /// The grants that cover `needed` (`covers`): what an entry must grant,
    /// as a database that keeps the entries asks for them (issue 332).
    pub fn covering(needed: Grant) -> impl Iterator<Item = Grant> {
        Grant::ALL.into_iter().filter(move |grant| grant.covers(needed))
    }
}

/// Whether `actor` is someone who may answer for something or be named by an access list: a user,
/// an agent or the system, not nobody, an approver or a delegate (issue 491).
fn is_someone(actor: ActorId) -> bool {
    matches!(actor, ActorId::User(_) | ActorId::Agent(_) | ActorId::System)
}

/// An entity that carries `SecurityAttributes`.
pub trait Secured {
    fn security_attributes(&self) -> &SecurityAttributes;

    /// Every access list it keeps - its own, and those of its parts that keep one (an artifact's
    /// versions) -, as the store asks whom each entry may grant a right (issue 641).
    fn access_lists(&self) -> impl Iterator<Item = &[AclEntry]> {
        iter::once(self.security_attributes().acl.as_slice())
    }

    /// The user it belongs to; `None` if its owner is no user - for a kind that must be a user's,
    /// only a document that could not be stored (`Stored::validate`).
    fn owner(&self) -> Option<UserId> {
        self.security_attributes().owner_id.as_user_id()
    }
}

/// An entity whose `SecurityAttributes` can be lent to be changed - which the user's, fixed
/// (`SYSTEM_OWNED`), cannot.
pub trait SecuredMut: Secured {
    /// Its security attributes, to change.
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes;

    /// Every access list it keeps, to be changed alike - its own, and those of its parts that keep
    /// one (an artifact's versions) - as entries naming a group that is gone are dropped (issue
    /// 347).
    fn access_lists_mut(&mut self) -> impl Iterator<Item = &mut Vec<AclEntry>> {
        iter::once(&mut self.security_attributes_mut().acl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentId;
    use crate::approval::ApproverId;
    use crate::query::testing::meets_exactly_its_equals;
    use crate::security::testing::{shared, user};
    use uuid::Uuid;

    /// Issue 638: sharing widens what an entry grants, never narrows it, and says whether it
    /// changed anything; unsharing takes the subject's entries away.
    #[test]
    fn sharing_widens_an_entry_and_unsharing_takes_it_away() {
        let group = Subject::Group(GroupId::new());
        let mut attributes = SecurityAttributes::owned_by(user());
        assert!(attributes.share(group, Grant::Read), "a new entry");
        assert!(!attributes.share(group, Grant::Read), "granted already");
        assert!(attributes.share(group, Grant::Write), "widened");
        assert!(!attributes.share(group, Grant::Read), "Write covers Read: not narrowed");
        assert_eq!(attributes.acl, [AclEntry { subject: group, grant: Grant::Write }]);
        assert!(attributes.unshare(group));
        assert!(!attributes.unshare(group), "none left");
        assert!(attributes.acl.is_empty());
    }

    /// An entry names someone; whom it may grant a right is the policy's to say (issue 641).
    #[test]
    fn an_access_list_names_someone_roles_and_groups() {
        let alice = user();
        let agent = ActorId::Agent(AgentId::new());
        assert_eq!(shared(alice, &[user()]).validate(), Ok(()));
        let place = Subject::Group(GroupId::new());
        assert_eq!(
            SecurityAttributes::owned_by(alice)
                .granting(Subject::Role(RoleId::new()), Grant::Read)
                .granting(place, Grant::Write)
                .validate(),
            Ok(())
        );
        for someone in [agent, ActorId::System] {
            let theirs =
                SecurityAttributes::owned_by(alice).granting(Subject::Actor(someone), Grant::Read);
            assert_eq!(theirs.validate(), Ok(()), "{someone}: the policy's to refuse");
        }
        let nobodys = SecurityAttributes::owned_by(alice)
            .granting(Subject::Actor(ActorId::None), Grant::Read);
        assert!(nobodys.validate().is_err(), "not nobody");
        let written: SecurityAttributes =
            serde_json::from_value(serde_json::json!({"owner_id": alice})).unwrap();
        assert!(written.acl.is_empty(), "the list may be left out where it is written by hand");
    }

    /// Issue 491: everything has an owner, who answers for it.
    #[test]
    fn an_entity_is_owned_by_a_user_an_agent_or_the_system() {
        let agent = ActorId::Agent(AgentId::new());
        for owner in [user(), agent, ActorId::System] {
            assert_eq!(SecurityAttributes::owned_by(owner).validate(), Ok(()), "{owner}");
        }
        for nobody in [ActorId::None, ActorId::Approver(ApproverId::new())] {
            assert!(SecurityAttributes::owned_by(nobody).validate().is_err(), "not {nobody}");
        }
    }

    #[test]
    fn the_grants_covering_one_are_those_that_cover_it() {
        // Every grant is in `ALL`: a new one does not compile here until it is.
        let place = |grant: Grant| match grant {
            Grant::Read => 0,
            Grant::Write => 1,
            Grant::Join => 2,
        };
        for grant in Grant::ALL {
            assert_eq!(Grant::ALL[place(grant)], grant);
        }
        for needed in Grant::ALL {
            let covering: Vec<Grant> = Grant::covering(needed).collect();
            assert_eq!(
                covering,
                Grant::ALL.into_iter().filter(|grant| grant.covers(needed)).collect::<Vec<_>>(),
                "for {needed:?}"
            );
        }
        assert_eq!(
            Grant::covering(Grant::Read).collect::<Vec<_>>(),
            [Grant::Read, Grant::Write],
            "reading by a grant to read or to write"
        );
    }

    /// A subject as a query compares it (issue 293).
    #[test]
    fn a_subject_meets_exactly_the_subjects_equal_to_it() {
        let id = Uuid::new_v4();
        meets_exactly_its_equals(&[
            Subject::Actor(ActorId::User(UserId(id))),
            Subject::Actor(ActorId::Agent(AgentId(id))),
            Subject::Actor(ActorId::System),
            Subject::Role(RoleId(id)),
            Subject::Role(RoleId::new()),
            Subject::Group(GroupId(id)),
            Subject::Group(GroupId::new()),
            Subject::Everyone,
        ]);
    }
}
