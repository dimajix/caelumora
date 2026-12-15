//! An agent: what it is made of, and what it keeps as it runs.
//!
//! - An `Agent` is a stored entity of its owner, acting in their name (issue
//!   341), made of a `Personality` (`personality`): its components, its kind
//!   and how it hears during a turn, read through the agent so that a change
//!   of the personality reaches it (issue 176).
//! - An `AgentChannelState` (`channel_state`) is the agent in one channel:
//!   its record (`AgentChannelRecord`, `record`, issue 653) - its transcript,
//!   what its contexts name by digest, the numbers its transcript gives
//!   attachments (`AttachmentIndex`, issue 282) -, and its part of each
//!   thread, the turn under way there (`AgentThreadState`, issue 602). What it
//!   remembers across its channels is the memory plugin's (issue 518).
//! - A `Batch` (`batch`) is what it was asked there and is yet to answer,
//!   held where a person's request ended what it took in (issues 269, 645).
//! - A `Branch` (`branch`) is a branch of its transcript as a piece of its work
//!   reads it, what an activity works on, and a `BranchReplacement` what
//!   replaces its start when it is compacted (issue 667).
//! - `Known` (`known`) is what it knows on a branch, read from the transcript
//!   once: what it was given and what it last knew of a place (issues 538,
//!   541), for a step of a turn that reads no transcript (issue 667).

mod attachments;
mod batch;
mod branch;
mod channel_state;
mod known;
mod personality;
mod record;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
mod thread_state;

pub use attachments::AttachmentIndex;
pub use batch::{Batch, BatchTaken, Taking, ToAnswer};
pub use branch::{Branch, BranchReplacement};
pub use channel_state::{AgentChannelState, AgentChannelStateChange, RetryRefused};
pub use known::Known;
pub use personality::{HearsDuringTurn, HearsFrom, OthersWords, Personality, PersonalityKind};
pub use record::AgentChannelRecord;
pub use thread_state::AgentThreadState;

use crate::actor::ActorId;
use crate::scope::{Scope, ScopeField, Scoped};
use crate::security::{Secured, SecuredMut, SecurityAttributes};
use crate::store::{EntityKind, NoEntity, StoreRecord, Stored};
use crate::value::name::{Name, Named, ScopedName};
use serde::{Deserialize, Serialize};

define_id!(PersonalityId);

define_id!(AgentId);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    /// What it is found by (issue 177): its name, as every channel it takes
    /// part in knows it, and where it lies. A template finds an existing
    /// agent there, so the scope decides whether the agent is reused - one
    /// per user, with its memory - or made anew for every session.
    #[serde(flatten)]
    pub name: ScopedName,
    pub personality_id: PersonalityId,
    pub security_attributes: SecurityAttributes,
    /// In whose name the agent acts - whose rights it exercises (issue
    /// 341). Its owner when it is made, and its owner alone for now: whom
    /// else an agent may act for is issue 340.
    pub principal_id: ActorId,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

impl Agent {
    /// A new agent of the personality `personality_id`, owned by `owner` -
    /// whoever creates it - and acting in their name (issue 341). Nothing of
    /// the personality is copied into it: what the agent is - its
    /// components, its introduction - is read through `personality_id`, so
    /// that a change of the personality reaches it (issue 176).
    pub fn new(name: ScopedName, personality_id: PersonalityId, owner: ActorId) -> Self {
        let agent_id = AgentId::new();
        // Read by its owner, whose rights it acts with (issue 255): it reads
        // its own definition as its owner.
        let security_attributes = SecurityAttributes::owned_by(owner);
        Agent {
            id: agent_id,
            personality_id,
            name,
            security_attributes,
            principal_id: owner,
            record: StoreRecord::default(),
        }
    }
}

impl Stored for Agent {
    const KIND: EntityKind = EntityKind::new("agent");
    type Id = AgentId;
    type Within = NoEntity;
    type Field = ScopeField;

    fn id(&self) -> AgentId {
        self.id
    }

    fn address(&self) -> AgentId {
        self.id()
    }

    fn record(&self) -> &StoreRecord {
        &self.record
    }

    fn record_mut(&mut self) -> &mut StoreRecord {
        &mut self.record
    }

    fn unique_name(&self) -> Option<ScopedName> {
        Some(self.scoped_name())
    }

    /// An agent acts in its owner's name (issue 341): whoever may change it
    /// cannot lend it another's rights by naming them as its principal. Nor
    /// is the system its owner: only the system itself acts in the system's
    /// name (issue 477). It lies in no project's scope, which nothing is used
    /// from yet (`Scope::admits`, issue 467): it would take part nowhere.
    fn validate(&self) -> Result<(), String> {
        if self.principal_id != self.security_attributes.owner_id {
            return Err("an agent acts in its owner's name".to_string());
        }
        if self.security_attributes.owner_id == ActorId::System {
            return Err("the system owns no agent".to_string());
        }
        if matches!(self.name.scope, Scope::ProjectScope { .. }) {
            return Err("an agent lies in no project's scope yet".to_string());
        }
        Ok(())
    }
}

impl Named for Agent {
    fn rename(&mut self, name: Name) {
        self.name.name = name;
    }
}

impl Secured for Agent {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl SecuredMut for Agent {
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes {
        &mut self.security_attributes
    }
}

impl Scoped for Agent {
    fn scoped_name(&self) -> ScopedName {
        self.name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::ProjectId;
    use crate::user::UserId;

    /// Issue 341: an agent is made acting in its owner's name, and cannot
    /// be stored acting in anybody else's - whom else it may act for is
    /// issue 340.
    #[test]
    fn an_agent_acts_in_its_owners_name() {
        let owner = ActorId::User(UserId::new());
        let mut agent = Agent::new(
            ScopedName::new("helper", Default::default()).unwrap(),
            PersonalityId::new(),
            owner,
        );
        assert_eq!(agent.principal_id, owner, "its owner's when made");
        assert!(agent.validate().is_ok());
        agent.principal_id = ActorId::User(UserId::new());
        assert!(agent.validate().is_err(), "not lent another's rights");
    }

    /// Issue 477: no agent acts with the system's rights.
    #[test]
    fn an_agent_is_not_the_systems() {
        let name = ScopedName::new("helper", Default::default()).unwrap();
        let systems = Agent::new(name, PersonalityId::new(), ActorId::System);
        assert!(systems.validate().is_err(), "made in the system's name, owned by it");
    }

    /// Issue 467: what lies in a project's scope is used nowhere yet, so an
    /// agent, which would take part nowhere, does not lie there.
    #[test]
    fn an_agent_lies_in_no_project_s_scope() {
        let project = Scope::ProjectScope { project_id: ProjectId::new() };
        let agent = Agent::new(
            ScopedName::new("helper", project).unwrap(),
            PersonalityId::new(),
            ActorId::User(UserId::new()),
        );
        assert!(agent.validate().is_err());
    }
}
