//! A channel of a session (`Channel`): its name, language and classification, who takes part in it
//! and what of its history they read, how it is stored and asked for (`ChannelField`), and the
//! events of its changes (`ChannelUpdateEvent`). How much of its history a participant is given is
//! `history_access`'s, who takes part `participant`'s, what it holds while it runs `state`'s, and
//! the conversations within it `thread`'s.

mod history_access;
mod participant;
mod state;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
mod thread;

pub use history_access::{HistoryAccess, HistoryStart};
pub use participant::{FormerParticipant, InternalActor, Participant};
pub use state::{ChannelState, ChannelStateChange};
pub use thread::{
    Brief, BriefStage, BriefedInTurn, Circle, Delegated, Delegation, GivenBack, NotWhereOpened,
    Opening, Outcome, ThreadId, ThreadOrigin, ThreadState, Word,
};

use crate::actor::ActorId;
use crate::agent::AgentId;
use crate::approval::{ApprovalRule, ApprovalStrategy};
use crate::component::{ComponentConfig, ComponentDescriptor};
use crate::confidentiality::Classification;
use crate::group::GroupId;
use crate::message::Message;
use crate::query::{Field, Filter};
use crate::removal::Removal;
use crate::scope::{Holder, Holding, Scope, Scoped};
use crate::security::{Grant, Secured, SecuredMut, SecurityAttributes, Subject};
use crate::session::{Session, SessionId};
use crate::store::{EntityKind, StoreRecord, Stored, Updatable};
use crate::value::language::Language;
use crate::value::name::{Name, Named, ScopedName};
use crate::value::text::{Briefing, Summary};
use crate::value::ValueError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChannelUpdateEvent {
    /// Reclassified (issue 133).
    ClassificationChanged(Classification),
    /// Its conversation is to be held in another language, or with `None`
    /// in its session's (issues 56, 425).
    LanguageChanged(Option<String>),
    /// Its rules on tool calls changed (issue 13), as they now stand.
    ApprovalRulesChanged(Vec<ApprovalRule>),
    /// What it is for changed (issue 245), as it now stands.
    PurposeChanged { summary: Option<String>, briefing: Option<String> },
    /// Whether it uses the workspace of its session (issue 251).
    UsesWorkspaceChanged(bool),
}

define_id!(ChannelId);

/// A channel was started: its actors run (`EntityChange::Custom`, issue
/// 335).
pub const STARTED: &str = "started";

/// A running channel was stopped - its session stopped, or it was deleted -: its actors ended
/// (issue 593).
pub const STOPPED: &str = "stopped";

/// Someone joined the channel - an agent or a user, as the `ActorId` in
/// the change's data says (issue 46).
pub const JOINED: &str = "joined";

/// Someone left the channel, as the `ActorId` in the change's data says.
pub const LEFT: &str = "left";

/// Something new was said in the channel (issue 404): a message that others
/// hear (`Message::is_heard`), said in its line or mentioning a user in
/// another thread (issue 557) - what a frontend shows of the channel to whom
/// it mentions -, in the change's data as `Said`. Published with the
/// channel's attributes and classification, so that it reaches who may read
/// the channel and is cleared for it - who would read the message in its
/// history -, once the message is stored.
pub const SAID: &str = "said";

/// What waits for a user in the channel changed (issue 594): an approval or questions requested,
/// ended or answered - the user's `ActorId` in the change's data, nothing of what waits: each
/// reader reads their own (`Detail::WAITING`). Published with the channel's attributes once the
/// user's actor took in or sent what changed it.
pub const WAITING_CHANGED: &str = "waiting_changed";

/// A delegation was let go (issue 598): its giver's word on what came of its last brief was none,
/// or the giver left - the thread in the change's data, to be closed with the agent it owns.
/// Published as the channel recorded it, and again as the channel starts while the thread is not
/// closed yet.
pub const DELEGATION_LET_GO: &str = "delegation_let_go";

/// What `SAID` announces (issues 404, 557): the message as it was said, and the thread it was said
/// in - by which a frontend tells one of the line from one of another thread that mentions another
/// user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Said {
    pub message: Message,
    pub thread: ThreadId,
}

/// Whether a channel uses its session's workspace unless it says
/// otherwise: it does (issue 251, decision 11).
pub fn uses_workspace_by_default() -> bool {
    true
}

/// The components of a channel whose moderator and the policy for the
/// moderator's slot are named by their kinds, as a request names them
/// (issue 174). Each one left out is its default.
pub fn moderation_components(
    moderator: Option<&str>,
    responder_policy: Option<&str>,
) -> ComponentConfig {
    let component_nodes = [("moderator", moderator), ("responder_policy", responder_policy)]
        .into_iter()
        .filter_map(|(id, kind)| kind.map(|kind| ComponentDescriptor::new(id, kind)))
        .collect();
    ComponentConfig { component_nodes }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: ChannelId,
    pub session_id: SessionId,
    /// What it is found by in its session (issue 177).
    pub name: Name,
    /// What it is for, in a line (issue 245); `None` if nobody said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    /// What an agent should know before it works here (issue 245), given to
    /// the agents whose personality wires in the
    /// component `channel_briefing`; `None` if nobody wrote one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub briefing: Option<Briefing>,
    /// The channel's components (issue 174): its moderator and the policy
    /// that fills the moderator's slot. A facet nobody here provides is
    /// built from its default.
    #[serde(default)]
    pub components: ComponentConfig,
    pub participants: Vec<Participant>,
    /// The actors that belong to the channel itself (issue 420): its
    /// approver, if it is given one.
    pub internal_actors: Vec<InternalActor>,
    pub security_attributes: SecurityAttributes,
    /// The classification of the channel's contents (issue 133): what may
    /// flow into it, and who may read it. Set by its owner when creating it.
    pub classification: Classification,
    /// The language its conversation is held in (issue 56): its agents are
    /// told to write in it. `None` if it holds none of its own: then it is
    /// held in its session's, if that has one (issue 425,
    /// `effective_language`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// Who took part and left (issue 164): removed participants, with who
    /// removed them and when. Not among `participants`, which is who takes
    /// part now; one added again is taken out of here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former: Vec<FormerParticipant>,
    /// What the channel restricts of the tool calls made in it (issue 13):
    /// rules that ask or deny, set by whoever may change the channel.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approval_rules: Vec<ApprovalRule>,
    /// Whether its participants work on the workspace of its session here (issue
    /// 251, decision 11): what it is for, set by whoever may change it. It
    /// permits nothing the classifications refuse - the workspace is used
    /// here only where it and the channel flow both ways.
    #[serde(default = "uses_workspace_by_default")]
    pub uses_workspace: bool,
    /// What the store keeps of it beside its content.
    #[serde(flatten)]
    pub record: StoreRecord,
}

impl Stored for Channel {
    const KIND: EntityKind = EntityKind::new("channel");
    type Id = ChannelId;
    type Parent = Session;
    type Field = ChannelField;

    fn id(&self) -> ChannelId {
        self.id
    }

    fn address(&self) -> (SessionId, ChannelId) {
        (self.session_id, self.id)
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

    fn classification(&self) -> Option<&Classification> {
        Some(&self.classification)
    }
}

impl Named for Channel {
    fn rename(&mut self, name: Name) {
        self.name = name;
    }
}

/// What a change of the channel says is made into its values here (issue
/// 248).
impl Updatable for Channel {
    type Update = ChannelUpdateEvent;

    fn apply(&mut self, event: &ChannelUpdateEvent) -> Result<(), ValueError> {
        match event {
            ChannelUpdateEvent::ClassificationChanged(classification) => {
                self.classification = classification.clone()
            }
            ChannelUpdateEvent::LanguageChanged(language) => {
                self.language = Language::optional(language.as_deref())?
            }
            ChannelUpdateEvent::ApprovalRulesChanged(rules) => self.approval_rules = rules.clone(),
            ChannelUpdateEvent::PurposeChanged { summary, briefing } => {
                self.set_purpose(summary.as_deref(), briefing.as_deref())?
            }
            ChannelUpdateEvent::UsesWorkspaceChanged(uses) => self.uses_workspace = *uses,
        }
        Ok(())
    }
}

/// What lies in its scope goes with the channel: its agents and the group of its participants.
impl Holder for Channel {
    fn holds(&self) -> Scope {
        Scope::ChannelScope { session_id: self.session_id, channel_id: self.id }
    }

    fn holder_id(scope: &Scope) -> Option<ChannelId> {
        match scope {
            Scope::ChannelScope { channel_id, .. } => Some(*channel_id),
            Scope::GlobalScope
            | Scope::UserScope { .. }
            | Scope::GroupScope { .. }
            | Scope::ProjectScope { .. }
            | Scope::SessionScope { .. } => None,
        }
    }
}

/// A channel lies in its session, its parent (`Parent = Session`), found by the session it names.
impl Holding<Session> for Channel {
    fn lying_in(session: &Session) -> Filter<ChannelField> {
        Filter::in_session(session.id)
    }
}

/// A channel's name is unique in its session (issue 250).
impl Scoped for Channel {
    fn scoped_name(&self) -> ScopedName {
        ScopedName {
            name: self.name.clone(),
            scope: Scope::SessionScope { session_id: self.session_id },
        }
    }
}

/// What a query of channels may name (issue 293).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelField {
    /// The session it belongs to.
    Session,
}

impl Field for ChannelField {
    fn path(self) -> &'static [&'static str] {
        match self {
            ChannelField::Session => &["session_id"],
        }
    }
}

/// The conditions a list of channels is asked by.
impl Filter<ChannelField> {
    /// The channels of `session` (issue 70): those that lie in it.
    pub fn in_session(session: SessionId) -> Self {
        Filter::eq(ChannelField::Session, session)
    }
}

impl Secured for Channel {
    fn security_attributes(&self) -> &SecurityAttributes {
        &self.security_attributes
    }
}

impl SecuredMut for Channel {
    fn security_attributes_mut(&mut self) -> &mut SecurityAttributes {
        &mut self.security_attributes
    }
}

impl Channel {
    /// The attributes of a new channel `id` of `owner`: read by its participants, whoever they are
    /// at the time (issue 23) - the group of its participants, stored with it
    /// (`Group::of_channel`).
    pub fn attributes_of(id: ChannelId, owner: ActorId) -> SecurityAttributes {
        SecurityAttributes::owned_by(owner)
            .granting(Subject::Group(GroupId::of_channel(id)), Grant::Read)
    }

    /// Whether `actor` is among the channel's participants - resting in it included.
    pub fn lists(&self, actor: ActorId) -> bool {
        self.participants.iter().any(|p| p.actor_id() == actor)
    }

    /// Every agent that takes part in the channel or took part and left - resting in it included:
    /// those whose messages its history may hold (issue 630).
    pub fn agents(&self) -> impl Iterator<Item = AgentId> + '_ {
        let listed = self.participants.iter();
        let former = self.former.iter().map(|left| &left.participant);
        listed.chain(former).filter_map(|participant| match participant {
            Participant::Agent(agent) => Some(*agent),
            Participant::User(_) => None,
        })
    }

    /// A new channel `id`, owned by `owner`, as every channel is built - from a template or on
    /// request (issue 09) -, read by its participants (issue 23): every user and agent in it,
    /// whoever they are at the time - the group of its participants (issue 304), which whoever
    /// stores the channel stores with it (`Group::of_channel`). Held in `language`, if any. Built
    /// empty (issue 420): its founders join by the one way in, as anyone does, once it is stored;
    /// and it has no internal actors - whoever builds it gives it those that are configured, and no
    /// others, so that without an approver nothing in it is approved but the call of a person who
    /// answers for the agent, agreed to by invoking it (issue 645): a call put to a person there is
    /// denied at once (`CallPermit::Unapprovable`, issue 610). Its `id` is chosen by whoever
    /// builds it, so that a procedure can hold the channel before it exists
    /// (`procedure::channel::Create`, issue 593).
    pub fn build(
        id: ChannelId,
        session_id: SessionId,
        owner: ActorId,
        name: Name,
        components: ComponentConfig,
        classification: Classification,
        language: Option<Language>,
    ) -> Self {
        let security_attributes = Self::attributes_of(id, owner);
        Self {
            id,
            session_id,
            name,
            summary: None,
            briefing: None,
            components,
            participants: Vec::new(),
            internal_actors: Vec::new(),
            security_attributes,
            classification,
            language,
            former: Vec::new(),
            approval_rules: Vec::new(),
            uses_workspace: uses_workspace_by_default(),
            record: StoreRecord::default(),
        }
    }

    /// The language the channel's conversation is held in (issue 425): its
    /// own, else that of `session`, the session it belongs to - which
    /// follows the session's as it changes. `None` if neither has one.
    pub fn effective_language<'a>(&'a self, session: &'a Session) -> Option<&'a Language> {
        self.language.as_ref().or(session.language.as_ref())
    }

    /// Whether `actor` is one of the channel's internal actors (issue 420),
    /// which take no part in it: one it lists, or a delegate of one of its threads, which no
    /// channel lists (issue 557).
    pub fn is_internal(&self, actor: ActorId) -> bool {
        matches!(actor, ActorId::Delegate(_))
            || self.internal_actors.iter().any(|internal| internal.actor_id() == actor)
    }

    /// How the channel's approver decides by the answers of those who may approve (issue 13),
    /// `None` where the channel has none.
    pub fn approval_strategy(&self) -> Option<ApprovalStrategy> {
        self.internal_actors
            .iter()
            .map(|internal| match internal {
                InternalActor::Approver(approver) => approver.strategy,
            })
            .next()
    }

    /// Takes `participant` in, unless it is listed already, as `Session::take_in` takes one into
    /// the session: no longer one of its former participants (issue 164), and their invitation
    /// used up (`SecurityAttributes::use_up_invitation`, issue 563) - on every way in, joining,
    /// being added or founding. Whether they may is asked before. Answers whether they were listed
    /// anew: only then is a join announced (issue 564).
    pub fn take_in(&mut self, participant: Participant) -> bool {
        let actor = participant.actor_id();
        self.security_attributes.use_up_invitation(actor);
        self.former.retain(|former| former.participant.actor_id() != actor);
        let anew = !self.lists(actor);
        if anew {
            self.participants.push(participant);
        }
        anew
    }

    /// Lets `actor` go, removed by `removal`: out of its participants, and kept as a former
    /// participant (issue 164), as they left the last time. `None` if they are not listed.
    pub fn let_go(&mut self, actor: ActorId, removal: Removal) -> Option<Participant> {
        let index = self.participants.iter().position(|p| p.actor_id() == actor)?;
        let participant = self.participants.remove(index);
        self.former.retain(|former| former.participant.actor_id() != actor);
        self.former.push(FormerParticipant { participant: participant.clone(), left: removal });
        Some(participant)
    }

    /// Undoes taking `actor` in (`take_in`), as `before` - the channel as it was before - had
    /// them: out of its participants unless listed before, a former participant again if they
    /// were one, and their invitation given back if it was there. Nothing if they were let go
    /// meanwhile (`let_go`): who removed them decided, and what that left stands. Nothing else of
    /// the channel is set back, so that what changed meanwhile stays. Answers whether they were
    /// taken out of its participants: only then is a leave announced (issue 564).
    pub fn undo_take_in(&mut self, actor: ActorId, before: &Channel) -> bool {
        if !self.lists(actor) {
            return false;
        }
        let unlisted = !before.lists(actor);
        if unlisted {
            self.participants.retain(|p| p.actor_id() != actor);
        }
        self.former.retain(|former| former.participant.actor_id() != actor);
        let was_former = before.former.iter().filter(|f| f.participant.actor_id() == actor);
        self.former.extend(was_former.cloned());
        self.security_attributes.give_back_invitation(actor, &before.security_attributes);
        unlisted
    }

    /// Says what the channel is for (issue 245): `summary` and `briefing`
    /// replace what it said - a missing or empty one removes it.
    ///
    /// # Errors
    /// `ValueError` for the first that does not fit; the channel is then
    /// unchanged.
    pub fn set_purpose(
        &mut self,
        summary: Option<&str>,
        briefing: Option<&str>,
    ) -> Result<(), ValueError> {
        (self.summary, self.briefing) =
            (Summary::optional(summary)?, Briefing::optional(briefing)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentId;
    use crate::channel::testing::make_channel;
    use crate::security::AclEntry;
    use crate::session::testing::make_session;
    use crate::user::UserId;

    #[test]
    fn a_change_is_made_into_the_channel_s_values_or_leaves_it_as_it_was() {
        let mut channel = make_channel(SessionId::new(), "main");
        channel.rename(Name::new("planning").unwrap());
        channel.apply(&ChannelUpdateEvent::LanguageChanged(Some("de".to_string()))).unwrap();
        channel.apply(&ChannelUpdateEvent::UsesWorkspaceChanged(false)).unwrap();
        assert_eq!(
            (
                channel.name.as_str(),
                channel.language.as_ref().map(|l| l.as_str()),
                channel.uses_workspace
            ),
            ("planning", Some("de"), false)
        );

        assert!(
            channel
                .apply(&ChannelUpdateEvent::LanguageChanged(Some("no language".to_string())))
                .is_err(),
            "no language tag"
        );
        assert_eq!(channel.language.as_ref().map(|l| l.as_str()), Some("de"), "unchanged");
    }

    #[test]
    fn a_channel_without_a_language_of_its_own_is_held_in_its_sessions() {
        let owner = UserId::new();
        let mut session = make_session("s", owner);
        let tag = |tag: &str| Some(Language::new(tag).unwrap());
        let mut channel = make_channel(session.id, "main");
        assert_eq!(channel.effective_language(&session), None, "neither has one");
        session.language = tag("de");
        assert_eq!(channel.effective_language(&session), tag("de").as_ref(), "the session's");
        channel.language = tag("fr");
        assert_eq!(
            channel.effective_language(&session),
            tag("fr").as_ref(),
            "its own before the session's"
        );
    }

    /// Taking someone into a channel uses up their invitation as the session does (issue 563),
    /// and no rule; whoever left it before is no longer a former participant.
    #[test]
    fn taking_a_user_in_uses_up_their_invitation_and_no_rule() {
        let (alice, bob, carol) = (UserId::new(), UserId::new(), UserId::new());
        let made = make_channel(SessionId::new(), "main");
        let mut channel = Channel {
            security_attributes: Channel::attributes_of(made.id, ActorId::User(alice))
                .granting(Subject::Actor(ActorId::User(bob)), Grant::Join)
                .granting(Subject::Actor(ActorId::User(carol)), Grant::Join)
                .granting(Subject::Everyone, Grant::Join),
            former: vec![FormerParticipant {
                participant: Participant::User(bob),
                left: Removal::now(ActorId::User(alice)),
            }],
            ..made
        };
        assert!(channel.take_in(Participant::User(bob)), "listed anew");
        assert!(!channel.take_in(Participant::User(bob)), "listed already");
        assert!(channel.take_in(Participant::Agent(AgentId::new())), "another listed anew");
        assert_eq!(channel.participants.len(), 2, "each once");
        assert!(channel.former.is_empty(), "bob is back, no longer a former participant");
        let joins: Vec<Subject> = channel
            .security_attributes
            .acl
            .iter()
            .filter(|e| e.grant == Grant::Join)
            .map(|e| e.subject)
            .collect();
        assert_eq!(
            joins,
            [Subject::Actor(ActorId::User(carol)), Subject::Everyone],
            "bob's invitation is used up, carol's and the rule stay"
        );
        assert!(
            channel.security_attributes.acl.contains(&AclEntry {
                subject: Subject::Group(GroupId::of_channel(channel.id)),
                grant: Grant::Read,
            }),
            "what is not a join stays"
        );
    }

    /// Letting someone go keeps them as a former participant, as they left the last time; undoing
    /// their coming in sets back what it changed - out again, a former participant again, their
    /// invitation given back - and nothing else, and nothing once they were let go meanwhile.
    #[test]
    fn undoing_taking_in_sets_back_what_it_changed_and_nothing_else() {
        let (alice, bob, carol) = (UserId::new(), UserId::new(), UserId::new());
        let (alice_id, bob_id) = (ActorId::User(alice), ActorId::User(bob));
        let made = make_channel(SessionId::new(), "main");
        let mut channel = Channel {
            security_attributes: Channel::attributes_of(made.id, alice_id)
                .granting(Subject::Actor(bob_id), Grant::Join),
            participants: vec![Participant::User(alice), Participant::User(bob)],
            ..made
        };
        assert!(channel.let_go(ActorId::User(carol), Removal::now(alice_id)).is_none());
        channel.let_go(bob_id, Removal::now(alice_id)).expect("listed");
        channel.let_go(alice_id, Removal::now(alice_id)).expect("listed");
        channel.take_in(Participant::User(alice));
        assert_eq!(channel.former.len(), 1, "alice back, bob a former participant");

        let before = channel.clone();
        channel.take_in(Participant::User(bob));
        channel.take_in(Participant::User(carol));
        assert!(channel.undo_take_in(bob_id, &before), "taken out");
        assert!(!channel.lists(bob_id), "out again");
        assert!(channel.lists(ActorId::User(carol)), "what came meanwhile stays");
        assert!(
            channel.former.iter().any(|f| f.participant.actor_id() == bob_id),
            "a former participant again"
        );
        assert!(
            channel.security_attributes.acl.contains(&AclEntry::invitation(bob_id)),
            "his invitation given back"
        );
        assert!(!channel.undo_take_in(alice_id, &before), "not taken out");
        assert!(channel.lists(alice_id), "listed before, she stays");

        // Let go between coming in and the undoing: who removed him decided.
        let before = channel.clone();
        channel.take_in(Participant::User(bob));
        let removal = Removal::now(alice_id);
        channel.let_go(bob_id, removal.clone()).expect("listed");
        assert!(!channel.undo_take_in(bob_id, &before), "let go already");
        let left: Vec<&Removal> = channel
            .former
            .iter()
            .filter(|f| f.participant.actor_id() == bob_id)
            .map(|f| &f.left)
            .collect();
        assert_eq!(left, [&removal], "as he was let go");
        assert!(
            !channel.security_attributes.acl.contains(&AclEntry::invitation(bob_id)),
            "his invitation stays used up"
        );
    }
}
