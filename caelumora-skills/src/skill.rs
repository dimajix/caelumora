//! A skill (issue 22): a named, self-contained piece of procedural
//! knowledge - "how we write a release note" - that exists apart from any
//! personality and is loaded into a turn when it is needed. Instructions
//! only: a skill tells the model how to do something with the tools it has,
//! and brings none of its own. One classification holds for the whole of it.

use caelumora_domain::actor::ActorId;
use caelumora_domain::channel::ChannelId;
use caelumora_domain::confidentiality::Classification;
use caelumora_domain::context::{KnowledgeRef, KnowledgeSource};
use caelumora_domain::define_id;
use caelumora_domain::digest::{Digest, Encoder};
use caelumora_domain::scope::{Scope, ScopeField, Scoped};
use caelumora_domain::security::{Secured, SecuredMut, SecurityAttributes};
use caelumora_domain::session::SessionId;
use caelumora_domain::snapshot::ScopeSnapshot;
use caelumora_domain::store::{EntityKind, NoEntity, StoreRecord, Stored, Updatable};
use caelumora_domain::value::name::{Name, Named, ScopedName};
use caelumora_domain::value::text::{Described, Description, Text, TextRule};
use caelumora_domain::value::ValueError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

define_id!(SkillId);

/// A change of a skill, as it was asked: what it says is made into the
/// skill's values as it is applied (issue 248).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SkillUpdateEvent {
    /// What it tells the model, as it now stands.
    BodyChanged(String),
    /// Reclassified as a whole: lowering releases it, raising retracts
    /// nothing already loaded.
    ClassificationChanged(Classification),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skill {
    pub id: SkillId,
    /// What it is found by and where it lies: the global scope, a user's -
    /// its owner's - or a session's, made there and gone with it; its name
    /// unique there (issue 250). No channel's: a skill serves a session's
    /// channels alike.
    #[serde(flatten)]
    pub name: ScopedName,
    /// What it is for, in a line: what the catalogue shows the model, which
    /// decides by it whether to load the skill.
    pub description: Description,
    /// What it tells the model, given to it only when it is loaded.
    pub body: SkillBody,
    /// How the whole of it is classified: where it may be loaded, and what
    /// a turn that loaded it has seen.
    pub classification: Classification,
    /// Its owner - a user, or the system for a skill of the seed - and an
    /// access list of those it is shared with, who read and use it. Left out in a
    /// seed, whose skills are the system's (issue 491).
    #[serde(default = "SecurityAttributes::systems")]
    pub security_attributes: SecurityAttributes,
    /// When it was made and last changed; left out in a seed, written by
    /// hand, when it is read.
    #[serde(default = "Utc::now")]
    pub created_at: DateTime<Utc>,
    #[serde(default = "Utc::now")]
    pub updated_at: DateTime<Utc>,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

impl Skill {
    /// A new skill of `owner`, of `name` where it lies, for what
    /// `description` says, telling `body`, classified `classification`,
    /// shared with nobody.
    pub fn new(
        name: ScopedName,
        description: Description,
        body: SkillBody,
        classification: Classification,
        owner: ActorId,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: SkillId::new(),
            name,
            description,
            body,
            classification,
            security_attributes: SecurityAttributes::owned_by(owner),
            created_at: now,
            updated_at: now,
            record: StoreRecord::default(),
        }
    }

    /// That it was loaded in `channel` of `session`, as it is now: knowledge
    /// of the turn it was loaded into (`KnowledgeSource::Entity`).
    pub fn knowledge(&self, channel: ChannelId, session: SessionId) -> KnowledgeRef {
        KnowledgeRef {
            channel,
            session,
            source: KnowledgeSource::entity::<Self>(self.id, Some(digest(self.body.as_str()))),
            classification: Some(self.classification.clone()),
            private: false,
        }
    }
}

impl Stored for Skill {
    const KIND: EntityKind = EntityKind::configuration("skill");
    type Id = SkillId;
    type Within = NoEntity;
    type Field = ScopeField;

    fn id(&self) -> SkillId {
        self.id
    }

    fn address(&self) -> SkillId {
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

    /// A user's skill lies in the global scope, a session's or their own; one of no user - the
    /// system's, the seed's - in the global scope alone, where everybody finds it. Whose it is,
    /// is the policy's to say (`AccessPolicy::owner_of_new`, issue 641).
    fn validate(&self) -> Result<(), String> {
        match (self.security_attributes.owner_id, &self.name.scope) {
            (ActorId::User(_), Scope::GlobalScope | Scope::SessionScope { .. }) => Ok(()),
            (ActorId::User(owner), Scope::UserScope { user_id }) if *user_id == owner => Ok(()),
            (ActorId::User(_), Scope::UserScope { .. }) => {
                Err("a skill lies in no other user's scope than its owner's".to_string())
            }
            (
                ActorId::User(_),
                Scope::ChannelScope { .. } | Scope::GroupScope { .. } | Scope::ProjectScope { .. },
            ) => Err("a skill lies in the global scope, a session's or its owner's".to_string()),
            (_, Scope::GlobalScope) => Ok(()),
            _ => Err("a skill of no user lies in the global scope".to_string()),
        }
    }

    fn classification(&self) -> Option<&Classification> {
        Some(&self.classification)
    }
}

impl Secured for Skill {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl SecuredMut for Skill {
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes {
        &mut self.security_attributes
    }
}

impl Named for Skill {
    fn rename(&mut self, name: Name) {
        self.name.name = name;
    }
}

/// A skill cannot be without a description: it is found by what it is for (issue 22).
impl Described for Skill {
    fn describe(&mut self, description: Option<Description>) -> Result<(), ValueError> {
        self.description = description.ok_or(ValueError::Empty { field: Description::FIELD })?;
        Ok(())
    }
}

/// What a change of the skill says is made into its values here. A new classification is validated
/// and its flow asked by the `SkillController` before (issue 677).
impl Updatable for Skill {
    type Update = SkillUpdateEvent;

    fn apply(&mut self, event: &SkillUpdateEvent) -> Result<(), ValueError> {
        match event {
            SkillUpdateEvent::BodyChanged(body) => self.body = SkillBody::new(body)?,
            SkillUpdateEvent::ClassificationChanged(classification) => {
                self.classification = classification.clone()
            }
        }
        Ok(())
    }
}

impl Scoped for Skill {
    fn scoped_name(&self) -> ScopedName {
        self.name.clone()
    }
}

/// What a skill tells the model to do (issue 22): instructions in Markdown,
/// loaded into a turn when the skill is used - twice a briefing, enough for
/// a way of working, not for a manual.
pub enum SkillBodyRule {}

impl TextRule for SkillBodyRule {
    const FIELD: &'static str = "body";
    const MAX_CHARS: usize = 32_000;
    const ONE_LINE: bool = false;
}

pub type SkillBody = Text<SkillBodyRule>;

/// The digest of a skill's body as it was loaded (issue 22).
pub fn digest(body: &str) -> Digest {
    let mut e = Encoder::new("caelumora.skill.v1");
    e.str(body);
    e.finish()
}

/// A skill as the viewer sees it (issue 22), without its body, which is
/// read on its own.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillSnapshot {
    pub id: SkillId,
    pub name: String,
    /// Where it lies: the global scope, its owner's or a session's.
    pub scope: ScopeSnapshot,
    pub description: Description,
    pub classification: Classification,
    /// Whose it is.
    pub owner: ActorId,
    /// Whether the viewer may change it - rename, describe, rewrite,
    /// reclassify - and delete it (`UpdateSkill`).
    pub can_change: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use caelumora_domain::channel::ChannelId;
    use caelumora_domain::session::SessionId;
    use caelumora_domain::user::UserId;

    fn skill(scope: Scope, owner: ActorId) -> Skill {
        Skill::new(
            ScopedName::new("release-notes", scope).unwrap(),
            Description::new("How we write a release note").unwrap(),
            SkillBody::new("1. Collect the merged changes.\n2. Group them by area.").unwrap(),
            Classification::CHANNEL_DEFAULT,
            owner,
        )
    }

    #[test]
    fn a_users_skill_lies_in_the_global_scope_a_sessions_or_their_own() {
        let alice = UserId::new();
        let session_id = SessionId::new();
        for scope in [
            Scope::GlobalScope,
            Scope::SessionScope { session_id },
            Scope::UserScope { user_id: alice },
        ] {
            assert!(skill(scope.clone(), ActorId::User(alice)).validate().is_ok(), "{scope:?}");
        }
        for scope in [
            Scope::UserScope { user_id: UserId::new() },
            Scope::ChannelScope { session_id, channel_id: ChannelId::new() },
        ] {
            assert!(skill(scope.clone(), ActorId::User(alice)).validate().is_err(), "{scope:?}");
        }
    }

    /// A skill of no user - the system's - lies in the global scope alone; whose it may be is the
    /// policy's to say (issue 641), and that it is somebody's the attributes'.
    #[test]
    fn a_skill_of_no_user_lies_in_the_global_scope() {
        assert!(skill(Scope::GlobalScope, ActorId::System).validate().is_ok());
        assert!(skill(Scope::SessionScope { session_id: SessionId::new() }, ActorId::System)
            .validate()
            .is_err());
        let nobodys = skill(Scope::GlobalScope, ActorId::None);
        assert!(nobodys.security_attributes.validate().is_err(), "nobody's");
    }
}
